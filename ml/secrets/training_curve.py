"""Record the training curve of the shipped secret detector.

Re-runs the two training stages of train.py (first pass, then hard-negative mining with the negatives the first pass
scored >= 0.1 counting six times) with the same seeds, logs training loss and validation average precision after every
epoch, and compares the resulting weights with the shipped src/ml/secret_model.json. If they match, the curve is the
shipped model's own training history. Nothing is exported; the shipped weights are not touched.

    python3 ml/secrets/training_curve.py   ->  ml/results/secret_training_curve.json
"""
import json
import pathlib
import sys

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import train as T  # noqa: E402

REPO = T.REPO


def main():
    rows = [json.loads(l) for l in open(REPO / "ml" / "data" / "secrets" / "dataset.jsonl")]
    by = {s: [r for r in rows if r["split"] == s] for s in ("train", "val", "test", "test_unseen")}
    y = {s: np.array([r["label"] for r in by[s]]) for s in by}
    X = {s: T.matrix(by[s], "full") for s in by}
    w = np.array([3.0 if r["src"] == "real" else 1.0 for r in by["train"]], dtype=np.float32)

    first = []
    net = T.fit(X["train"], y["train"], X["val"], y["val"], wtr=w, log=first)
    p_train = T.predict(net, X["train"])
    hard = (y["train"] == 0) & (p_train >= 0.1)
    w2 = w.copy()
    w2[hard] *= 6.0
    second = []
    net = T.fit(X["train"], y["train"], X["val"], y["val"], seed=1, wtr=w2, log=second)

    shipped = json.load(open(REPO / "src" / "ml" / "secret_model.json"))
    w1 = net.l1.weight.detach().numpy().T.reshape(-1)
    diff = float(
        max(
            np.abs(w1 - np.array(shipped["w1"])).max(),
            np.abs(net.l2.weight.detach().numpy().reshape(-1) - np.array(shipped["w2"])).max(),
        )
    )
    out = {
        "stage1": first,
        "stage2": second,
        "mined_negatives": int(hard.sum()),
        "train_negatives": int((y["train"] == 0).sum()),
        "best_epoch_stage2": int(max(second, key=lambda r: r["val_ap"])["epoch"]),
        "max_weight_difference_vs_shipped": diff,
        "split_sizes": {s: len(by[s]) for s in by},
    }
    (REPO / "ml" / "results" / "secret_training_curve.json").write_text(json.dumps(out, indent=1))
    print("max weight difference vs shipped model:", diff, "| mined", out["mined_negatives"])


if __name__ == "__main__":
    main()
