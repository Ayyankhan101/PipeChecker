"""Choose the ensemble's policy thresholds on validation data, then compare the shipped network policy with the
ensemble policy on identical held-out data. Scores of the ensemble come from the real Rust code
(examples/secret_eval.rs), so what is measured is what ships.

    cargo build --release --example secret_eval && python3 ml/secrets/evaluate_ensemble.py
      -> ml/results/secret_ensemble_policies.json, thresholds written into src/ml/secret_trees.json

Policy P3, as in evaluate.py: pre-filter, then heuristic confirmed (score >= confirm) or model sure (score >= sure).
Shipped thresholds: the network's own (0.2 / 0.5). Also reported: highest validation F1 among pairs with <= 3 false alarms per 1,000 real validation values; within 0.003
of the best F1, the fewest real false alarms. Chosen on validation only.
"""
import itertools
import json
import pathlib
import random
import re
import sys

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import features as F
from evaluate import DATA, NEW_MODEL, Model, f1_of, mask, policy, run_rust, shape, split_of
from forest import PATH, Forest, logit, sigmoid

REPO = pathlib.Path(__file__).resolve().parents[2]


def main():
    net = Model(NEW_MODEL)  # the shipped network, with its own shipped thresholds (0.2 / 0.5 unless changed)
    ds = [json.loads(l) for l in open(DATA / "dataset.jsonl")]
    real_all = [json.loads(l) for l in open(DATA / "real.jsonl")]
    for rows in (ds, real_all):
        for r, s in zip(rows, run_rust(rows)):
            r["heuristic"], r["exact_skip"], r["ens"] = s["heuristic"], s["exact_skip"], s["ml"]
            r["flagged"] = s["flagged"]  # the whole check as shipped: policy plus looking inside wrapped values
            sparse, dense = F.featurize(r["key"], r["value"], r["where"])
            r["net"] = net.score_features(sparse, dense)
    forest = Forest()
    drift = 0.0
    for r in ds[:300]:
        sparse, dense = F.featurize(r["key"], r["value"], r["where"])
        py = sigmoid((logit(net.score_features(sparse, dense)) + forest.z_features(sparse, dense, F.N_SPARSE)) / 2)
        drift = max(drift, abs(py - r["ens"]))
    print(f"python vs rust ensemble score, max difference over 300 values: {drift:.5f}")
    assert drift < 2e-3, "Rust and Python disagree: rebuild the example (cargo build --release --example secret_eval)"

    by = {s: [r for r in ds if r["split"] == s] for s in ("val", "test", "test_unseen")}
    val, labels = by["val"], [r["label"] for r in by["val"]]
    real_val = [r for r in val if r["src"] == "real"]
    grid = []
    for lo, hi in itertools.product((0.02, 0.05, 0.1, 0.2, 0.3), (0.3, 0.5, 0.7, 0.9)):
        flags = [policy(r, r["ens"], lo, hi) for r in val]
        f1, _, _ = f1_of(flags, labels)
        fa = 1000 * np.mean([policy(r, r["ens"], lo, hi) for r in real_val])
        if fa <= 3:
            grid.append((f1, fa, lo, hi))
    top = max(g[0] for g in grid)
    f1, fa, lo, hi = sorted((g for g in grid if g[0] >= top - 0.003), key=lambda g: (g[1], g[2]))[0]
    print(f"validation-chosen thresholds: confirm {lo}, sure {hi} (val F1 {f1:.3f}, {fa:.1f} real false alarms per 1,000)")
    chosen = (lo, hi)
    # What ships: the network's own policy thresholds. Same policy, so any difference is the model (the shipped row also
    # looks inside wrapped values, which barely moves these numbers). The pair above is
    # reported as a second row; it gives up recall (short random passwords under credential-named keys) for precision.
    lo, hi = net.confirm, net.sure
    # model-alone threshold: best validation F1
    thr = max(np.linspace(0.05, 0.95, 91), key=lambda t: f1_of([r["ens"] >= t for r in val], labels)[0])
    d = json.load(open(PATH))
    d["confirm_threshold"], d["sure_threshold"], d["threshold"] = lo, hi, round(float(thr), 2)
    PATH.write_text(json.dumps(d, separators=(",", ":")))

    models = {"network (shipped policy)": ("net", net.confirm, net.sure), "ensemble": ("ens", lo, hi),
              "ensemble, validation-chosen thresholds": ("ens", *chosen)}
    results = {"thresholds": {"network": [net.confirm, net.sure], "ensemble": [lo, hi], "ensemble_validation_chosen": list(chosen)},
               "synthetic": {}, "real": {}}
    test, unseen = by["test"], by["test_unseen"]
    tl = [r["label"] for r in test]
    real_t = [r for r in test if r["src"] == "real"]
    hard_t = [r for r in test if r["src"] == "hardneg"]

    def row(flagger):
        f1, p, rc = f1_of([flagger(r) for r in test], tl)
        kind = lambda k: float(np.mean([flagger(r) for r in unseen if r["kind"] == k]))
        return dict(f1=f1, precision=p, recall=rc, unseen_provider_recall=float(np.mean([flagger(r) for r in unseen])),
                    unseen_recall_structured=kind("structured"), unseen_recall_keyword=kind("keyword"),
                    false_alarms_per_1000_real=1000 * float(np.mean([flagger(r) for r in real_t])),
                    false_alarms_per_1000_hard=1000 * float(np.mean([flagger(r) for r in hard_t])))

    results["synthetic"]["original heuristic"] = row(lambda r: r["heuristic"])
    # "ensemble" is what ships, so it is measured with the whole check; the other two are the policy on one score.
    def flags(name, r):
        col, a, b = models[name]
        return r["flagged"] if name == "ensemble" else policy(r, r[col], a, b)

    exact = lambda r: r["heuristic"] and not r["exact_skip"]
    results["synthetic"]["heuristic + exact rules"] = row(exact)
    for name in models:
        results["synthetic"][name] = row(lambda r, name=name: flags(name, r))
    for n, v in results["synthetic"].items():
        print(f"{n:26}", {k: round(x, 3) for k, x in v.items()})

    for r in real_all:
        r["split"] = split_of(r["repo"])
    for split in ("train", "val", "test", "val+test", "all"):
        rows = real_all if split == "all" else [r for r in real_all if r["split"] in split.split("+")]
        results["real"][split] = dict(values=len(rows), original=sum(r["heuristic"] for r in rows),
                                      exact_rules=sum(exact(r) for r in rows),
                                      **{n: sum(flags(n, r) for r in rows) for n in models})
        print("real", split, results["real"][split])

    # every real value the ensemble flags in held-out repositories, masked, for hand review
    held = [r for r in real_all if r["split"] in ("val", "test")]
    flagged = [r for r in held if r["flagged"]]
    results["held_out_flags"] = [dict(key=r["key"], where=r["where"], shape=shape(r["value"]), preview=mask(r["value"]), length=len(r["value"]),
                                      heuristic=r["heuristic"], ensemble=round(r["ens"], 3), network=round(r["net"], 3), split=r["split"])
                                 for r in flagged]
    for f in results["held_out_flags"]:
        print("  flagged:", f)
    (REPO / "ml" / "results" / "secret_ensemble_policies.json").write_text(json.dumps(results, indent=1))


if __name__ == "__main__":
    main()
