"""Train the forest half of the ensemble (seed 0, the recipe ensemble.py evaluated) and export it for Rust.

    python3 ml/secrets/export_forest.py     -> src/ml/secret_trees.json

The policy thresholds written here are placeholders (0.2 / 0.5); evaluate_ensemble.py chooses them on the validation
split and rewrites them. Thresholds and leaf values are rounded to keep the file small; the script then scores
the validation split with the rounded forest and prints how far it moved from the unrounded one.
"""
import json
import pathlib
import sys

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).parent))
from ensemble import fit_forest  # imports torch before lightgbm, which matters on macOS
from train import matrix
import features as F
from forest import Forest, PATH

REPO = pathlib.Path(__file__).resolve().parents[2]


def flatten(tree):
    """Breadth-first flat arrays for one LightGBM tree dump."""
    f, t, l, r, v = [], [], [], [], []
    queue = [tree]
    while len(f) < len(queue):
        node = queue[len(f)]
        if "leaf_value" in node:
            f.append(-1); t.append(0.0); l.append(-1); r.append(-1); v.append(round(node["leaf_value"], 5))
        else:
            assert node["decision_type"] == "<=" and node["missing_type"] == "None"
            f.append(node["split_feature"]); t.append(float(f"{node['threshold']:.6g}"))
            l.append(len(queue)); queue.append(node["left_child"])
            r.append(len(queue)); queue.append(node["right_child"])
            v.append(round(node["internal_value"], 5))
    return dict(f=f, t=t, l=l, r=r, v=v)


def main():
    rows = [json.loads(line) for line in open(REPO / "ml" / "data" / "secrets" / "dataset.jsonl")]
    by = {s: [r for r in rows if r["split"] == s] for s in ("train", "val")}
    y = {s: np.array([r["label"] for r in by[s]]) for s in by}
    X = {s: matrix(by[s]) for s in by}
    w = np.array([3.0 if r["src"] == "real" else 1.0 for r in by["train"]], dtype=np.float32)
    model = fit_forest(X, y, w, seed=0)
    dump = model.booster_.dump_model()
    assert dump["objective"].startswith("binary") and dump["num_class"] == 1
    out = dict(version=1, n_features=F.N_INPUT, feature_version=1, threshold=0.5, confirm_threshold=0.2, sure_threshold=0.5,
               trees=[flatten(t["tree_structure"]) for t in dump["tree_info"]])
    # the unsure band belongs to the scores, so it is stale now: keep the old one so the crate still compiles, then
    # rebuild and run ml/secrets/conformal.py to measure it again
    old = json.loads(PATH.read_text())
    out.update({k: old[k] for k in ("unsure_low", "unsure_high")})
    PATH.write_text(json.dumps(out, separators=(",", ":")))
    print("now rebuild and run ml/secrets/conformal.py")
    forest = Forest()
    xv = X["val"].toarray().astype(np.float32)
    ref = model.predict(xv, raw_score=True)
    got = np.array([forest.z(lambda i, row=row: float(row[i])) for row in xv[:2000]])
    print(f"exported {len(out['trees'])} trees, {PATH.stat().st_size // 1024} KB; "
          f"max |raw score| difference to the unrounded forest over 2000 validation rows: {np.abs(got - ref[:2000]).max():.5f}")


if __name__ == "__main__":
    main()
