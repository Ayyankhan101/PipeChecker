"""Where graph structure should matter: a cross-job rule PipeChecker does not have.

Label (computed here from the raw YAML, not by PipeChecker): a job that uses
`actions/download-artifact` while no job in its transitive `needs` ancestry uses
`actions/upload-artifact`. Whether a job is positive depends on other jobs' content, so a
model without edges cannot decide it. Run from the repo root:

    python3 ml/crossjob.py ml/data/all.jsonl
"""
import collections
import json
import pathlib
import sys

import numpy as np
import yaml

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import dataset
from gcn_numpy import neighbor_mean
from train import run

RULE = "XJ"


def label_graph(g):
    """Overwrite node labels with the cross-job label. Returns False if the YAML is unusable."""
    try:
        jobs = yaml.safe_load(open(g["file"]))["jobs"]
    except Exception:
        return False
    ids = [n["id"] for n in g["nodes"]]

    def uses(j):
        job = jobs.get(j) if isinstance(jobs.get(j), dict) else {}
        return [str(s.get("uses", "")) for s in (job.get("steps") or []) if isinstance(s, dict)]

    up = {j: any("upload-artifact" in u for u in uses(j)) for j in ids}
    down = {j: any("download-artifact" in u for u in uses(j)) for j in ids}
    parents = collections.defaultdict(list)
    for a, b in g["edges"]:
        parents[ids[b]].append(ids[a])

    def ancestors(j, seen):
        for p in parents[j]:
            if p not in seen:
                seen.add(p)
                ancestors(p, seen)
        return seen

    for n in g["nodes"]:
        j = n["id"]
        pos = down[j] and not any(up[a] for a in ancestors(j, set()))
        n["labels"] = [RULE] if pos else []
    return True


def folds(graphs, k=5):
    import hashlib
    out = [[] for _ in range(k)]
    for g in graphs:
        out[int(hashlib.md5(g["repo"].encode()).hexdigest(), 16) % k].append(g)
    return out


def main():
    graphs = [g for g in dataset.load(sys.argv[1]) if label_graph(g)]
    rules = [RULE]
    fs = folds(graphs)
    print("positives per fold:", [sum(bool(n["labels"]) for g in f for n in g["nodes"]) for f in fs])
    configs = [("MLP (no edges)", (False, False), False, "gcn"),
               ("GCN 2-hop", (True, True), True, "gcn"),
               ("SAGE 1-hop", (True, False), True, "sage"),
               ("SAGE 2-hop", (True, True), True, "sage")]
    out = {}
    for name, prop, use_edges, kind in configs:
        tot = np.zeros((3, 3))  # rows: all / edge / edgeless; cols: tp, predicted, support
        for k in range(len(fs)):
            te, va = fs[k], fs[(k + 1) % len(fs)]
            tr = [g for i, f in enumerate(fs) if i not in (k, (k + 1) % len(fs)) for g in f]
            data = []
            for g in (tr, va, te):
                X, A, Y, _ = dataset.batch(g, rules, use_edges)
                data.append((X, neighbor_mean(A) if kind == "sage" else A, Y))
            pos = data[0][2].sum(0)
            pos_w = np.clip(np.sqrt((len(data[0][2]) - pos) / np.maximum(pos, 1)), 1, 10).astype(np.float32)
            mask = np.array([bool(g["edges"]) for g in te for _ in g["nodes"]])
            res = run(prop, data, rules, pos_w, 300, k, verbose=False, kind=kind, masks={"edge": mask})[0]
            for i in range(3):
                tot[i] += [res[i][0]["tp"], res[i][0]["pred"], res[i][0]["support"]]
        prec = tot[:, 0] / np.maximum(tot[:, 1], 1)
        rec = tot[:, 0] / np.maximum(tot[:, 2], 1)
        f1 = 2 * prec * rec / np.maximum(prec + rec, 1e-9)
        out[name] = {"f1": f1.tolist(), "precision": prec.tolist(), "recall": rec.tolist(),
                     "positives": tot[:, 2].tolist()}
        print(f"{name:16} F1 all/edge/edgeless = " + " / ".join(f"{v:.3f}" for v in f1)
              + f"  (precision {prec[0]:.3f} recall {rec[0]:.3f}; positives {tot[:, 2].astype(int).tolist()})")
    res_dir = pathlib.Path(__file__).parent / "results"
    res_dir.mkdir(exist_ok=True)
    (res_dir / "crossjob.json").write_text(json.dumps(out, indent=1))


if __name__ == "__main__":
    main()
