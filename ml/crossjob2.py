"""Cross-job rule with the improved features: does global workflow context replace graph structure?

Label (from the raw YAML, not from PipeChecker): a job uses actions/download-artifact and no job in its
transitive `needs` ancestry uses actions/upload-artifact. 5-fold cross-validation by repository; every
out-of-fold job is scored once. Compared: MLP (job tokens + workflow context) against GraphSAGE 1- and
2-hop on the same features, all with two hidden layers so only the neighbour aggregation differs.

    python3 ml/crossjob2.py ml/data/v2.jsonl   ->  ml/results/crossjob2.json
"""
import hashlib
import json
import pathlib
import sys

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import dataset
import ladder
from crossjob import label_graph

ROOT = pathlib.Path(__file__).parent


def main():
    res = json.load(open(ROOT / "results" / "ladder.json"))
    ladder.MIN_REPOS = res["chosen_min_repos"]
    graphs = [g for g in dataset.load(sys.argv[1]) if label_graph(g)]
    k = 5
    folds = [[] for _ in range(k)]
    for g in graphs:
        folds[int(hashlib.md5(g["repo"].encode()).hexdigest(), 16) % k].append(g)
    rules = ["XJ"]
    out = {}
    for name, hops in (("MLP + workflow context", 0), ("SAGE 1-hop + context", 1), ("SAGE 2-hop + context", 2)):
        tot = np.zeros((3, 3))  # rows: all / graphs with edges / edgeless; cols: tp, predicted, positives
        for f in range(k):
            parts = {"test": folds[f], "val": folds[(f + 1) % k],
                     "train": [g for i, fo in enumerate(folds) if i not in (f, (f + 1) % k) for g in fo]}
            nv = ladder.build_vocab(parts["train"], ladder.LEGACY + ladder.NEW, "node")
            gv = ladder.build_vocab(parts["train"], ladder.LEGACY, "graph")
            data = {s: (ladder.build_matrix(v, nv, True, gv), ladder.neighbour_matrix(v), ladder.labels(v, rules))
                    for s, v in parts.items()}
            p, _ = ladder.train_eval(data, [256, 256], 0.5, hops, 1e-4, seed=f)
            th = ladder.thresholds(p["val"], data["val"][2])[0]
            pred = p["test"][:, 0] >= th
            y = data["test"][2][:, 0] == 1
            has_edges = np.array([bool(g["edges"]) for g in parts["test"] for _ in g["nodes"]])
            for i, m in enumerate((np.ones_like(y), has_edges, ~has_edges)):
                tot[i] += [(pred & y & m).sum(), (pred & m).sum(), (y & m).sum()]
        prec = tot[:, 0] / np.maximum(tot[:, 1], 1)
        rec = tot[:, 0] / np.maximum(tot[:, 2], 1)
        f1 = 2 * prec * rec / np.maximum(prec + rec, 1e-9)
        out[name] = dict(f1=f1.tolist(), precision=prec.tolist(), recall=rec.tolist(), positives=tot[:, 2].tolist())
        print(f"{name:26} F1 all/edges/edgeless = " + " / ".join(f"{v:.3f}" for v in f1)
              + f"  (precision {prec[0]:.2f} recall {rec[0]:.2f}; positives {tot[:, 2].astype(int).tolist()})", flush=True)
    (ROOT / "results" / "crossjob2.json").write_text(json.dumps(out, indent=1))


if __name__ == "__main__":
    main()
