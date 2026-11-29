"""Disagreement audit: where does the trained network confidently disagree with the linter?

Trains the best configuration from ladder.json (3-seed ensemble), scores held-out test jobs
and lists the most confident disagreements in both directions:

  model_yes_linter_silent : the network is sure a rule applies, PipeChecker said nothing
  linter_flags_model_no   : PipeChecker flagged the job, the network is sure it should not

Each candidate is written with its job YAML so it can be read and judged by hand.

    python3 ml/audit.py ml/data/v2.jsonl      ->  ml/results/audit_candidates.json
"""
import json
import pathlib
import sys

import numpy as np
import yaml

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import dataset
import ladder

PER_RULE_CAP = 5
TOP = 30


def main():
    res = json.load(open(pathlib.Path(__file__).parent / "results" / "ladder.json"))
    cfg = res["R5 tuned architecture"]["config"]
    ladder.MIN_REPOS = res["chosen_min_repos"]
    graphs = dataset.load(sys.argv[1])
    splits = dict(zip(("train", "val", "test"), dataset.split_by_repo(graphs)))
    rules = res["rules"]
    nv = ladder.build_vocab(splits["train"], ladder.LEGACY + ladder.NEW, "node")
    gv = ladder.build_vocab(splits["train"], ladder.LEGACY, "graph")
    X = {k: ladder.build_matrix(v, nv, True, gv) for k, v in splits.items()}
    Y = {k: ladder.labels(v, rules) for k, v in splits.items()}
    M = {k: ladder.neighbour_matrix(v) for k, v in splits.items()}
    data = {k: (X[k], M[k], Y[k]) for k in splits}

    pv, pt = [], []
    for seed in range(3):
        out, _ = ladder.train_eval(data, cfg["hidden"], cfg["dropout"], cfg["hops"], cfg["wd"], seed)
        pv.append(out["val"]); pt.append(out["test"])
    pv, pt = np.mean(pv, 0), np.mean(pt, 0)
    th = ladder.thresholds(pv, Y["val"])
    print("ensemble test F1 per rule:",
          {r: round(v["f1"], 2) for r, v in ladder.score(pv, Y["val"], pt, Y["test"], rules).items()})

    nodes = [(g["file"], n["id"]) for g in splits["test"] for n in g["nodes"]]
    yes, no = [], []
    for i, (f, job) in enumerate(nodes):
        for r, code in enumerate(rules):
            p, y = float(pt[i, r]), int(Y["test"][i, r])
            if y == 0 and p >= max(th[r], 0.5):
                yes.append((p, code, f, job, p))
            if y == 1 and p <= min(th[r], 0.5):
                no.append((1 - p, code, f, job, p))

    def pick(rows):
        rows.sort(reverse=True)
        used, out = {}, []
        for conf, code, f, job, p in rows:
            if used.get(code, 0) >= PER_RULE_CAP:
                continue
            used[code] = used.get(code, 0) + 1
            try:
                snippet = yaml.safe_dump({job: yaml.safe_load(open(f))["jobs"][job]}, sort_keys=False)[:1500]
            except Exception:
                snippet = ""
            out.append(dict(rule=code, file=f.split("/")[-1], job=job, model_prob=round(p, 3), job_yaml=snippet))
            if len(out) == TOP:
                break
        return out

    result = dict(model_yes_linter_silent=pick(yes), linter_flags_model_no=pick(no),
                  counts=dict(model_yes_linter_silent=len(yes), linter_flags_model_no=len(no),
                              test_jobs=len(nodes)))
    p = pathlib.Path(__file__).parent / "results" / "audit_candidates.json"
    p.write_text(json.dumps(result, indent=1))
    print("candidates:", result["counts"], "->", p)


if __name__ == "__main__":
    main()
