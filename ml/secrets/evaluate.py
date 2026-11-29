"""Compare PC006 policies, scored by the real Rust code (examples/secret_eval.rs).

Policies (h = old heuristic, skip = exact "cannot be a secret" pre-filter, ml = network score)
  P0  old heuristic                                   h
  P1  heuristic + exact fixes                         h and not skip
  P2  exact pre-filter, then network only             not skip and ml >= t
  P3  pre-filter, then heuristic confirmed or network sure
                                                       not skip and ((h and ml >= lo) or ml >= hi)
(lo, hi, t) are chosen on the validation split only.

Evaluation
  * synthetic held-out test (labels by construction) incl. recall on six unseen token formats
  * real workflow values: how many each policy flags, and what the old heuristic's flags are made of
  * a masked, stratified sample of real values for hand labelling (ml/data/secrets/to_label.jsonl)

    cargo build --release --example secret_eval && python3 ml/secrets/evaluate.py
"""
import itertools
import json
import pathlib
import random
import re
import subprocess

import numpy as np

REPO = pathlib.Path(__file__).resolve().parents[2]
DATA = REPO / "ml" / "data" / "secrets"
BIN = REPO / "target" / "release" / "examples" / "secret_eval"


def run_rust(records):
    inp = "\n".join(json.dumps(dict(key=r["key"], value=r["value"], where=r["where"])) for r in records) + "\n"
    out = subprocess.run([str(BIN)], input=inp, capture_output=True, text=True, check=True).stdout.splitlines()
    return [json.loads(l) for l in out]


def policy(name, r, lo=0.1, hi=0.7, t=0.3):
    h, skip, ml = r["heuristic"], r["exact_skip"], r["ml"]
    if name == "P0":
        return h
    if name == "P1":
        return h and not skip
    if name == "P2":
        return (not skip) and ml >= t
    return (not skip) and ((h and ml >= lo) or ml >= hi)


def f1_of(flags, labels):
    flags, labels = np.array(flags), np.array(labels)
    tp = int((flags & (labels == 1)).sum())
    p = tp / max(int(flags.sum()), 1)
    rc = tp / max(int((labels == 1).sum()), 1)
    return 2 * p * rc / max(p + rc, 1e-9), p, rc


def mask(v):
    return f"{v[:4]}…(len {len(v)})" if len(v) > 8 else v


def shape(v):
    return re.sub(r"(.)\1{2,}", r"\1+", re.sub(r"[a-z]", "a", re.sub(r"[A-Z]", "A", re.sub(r"\d", "0", v))))[:40]


def main():
    ds = [json.loads(l) for l in open(DATA / "dataset.jsonl")]
    scored = run_rust(ds)
    for r, s in zip(ds, scored):
        r.update(s)
    by = {s: [r for r in ds if r["split"] == s] for s in ("val", "test", "test_unseen")}

    # choose lo, hi, t on validation: maximise F1 on synthetic val with at most 5 false alarms per 1000 real negatives
    best = {"P2": (-1, None), "P3": (-1, None)}
    val = by["val"]
    labels = [r["label"] for r in val]
    real = [r for r in val if r["src"] == "real"]
    for t in (0.2, 0.3, 0.5, 0.7):
        f1, _, _ = f1_of([policy("P2", r, t=t) for r in val], labels)
        fa = 1000 * np.mean([policy("P2", r, t=t) for r in real])
        if fa <= 5 and f1 > best["P2"][0]:
            best["P2"] = (f1, dict(t=t))
    for lo, hi in itertools.product((0.02, 0.05, 0.1, 0.2), (0.3, 0.5, 0.7, 0.9)):
        f1, _, _ = f1_of([policy("P3", r, lo=lo, hi=hi) for r in val], labels)
        fa = 1000 * np.mean([policy("P3", r, lo=lo, hi=hi) for r in real])
        if fa <= 5 and f1 > best["P3"][0]:
            best["P3"] = (f1, dict(lo=lo, hi=hi))
    params = {k: (v[1] or {}) for k, v in best.items()}
    print("chosen on validation:", params)

    results = {"chosen": params, "synthetic_test": {}}
    test = by["test"]
    tl = [r["label"] for r in test]
    real_t = [r for r in test if r["src"] == "real"]
    hard_t = [r for r in test if r["src"] == "hardneg"]
    for name in ("P0", "P1", "P2", "P3"):
        kw = params.get(name, {})
        f1, p, rc = f1_of([policy(name, r, **kw) for r in test], tl)
        results["synthetic_test"][name] = dict(
            f1=f1, precision=p, recall=rc,
            unseen_format_recall=float(np.mean([policy(name, r, **kw) for r in by["test_unseen"]])),
            false_alarms_per_1000_real=1000 * float(np.mean([policy(name, r, **kw) for r in real_t])),
            false_alarms_per_1000_hard=1000 * float(np.mean([policy(name, r, **kw) for r in hard_t])))
        print(name, {k: round(v, 3) for k, v in results["synthetic_test"][name].items()})

    # Real values: how many flags, and what the old flags are made of.
    real_all = [json.loads(l) for l in open(DATA / "real.jsonl")]
    for r, s in zip(real_all, run_rust(real_all)):
        r.update(s)
    flagged = {n: [r for r in real_all if policy(n, r, **params.get(n, {}))] for n in ("P0", "P1", "P2", "P3")}
    results["real_values"] = {"total": len(real_all), **{n: len(v) for n, v in flagged.items()}}
    old = flagged["P0"]
    results["old_heuristic_flags_that_are"] = dict(
        expression=sum("${{" in r["value"] for r in old),
        exact_skip=sum(r["exact_skip"] for r in old))
    print("real values", results["real_values"], results["old_heuristic_flags_that_are"])

    # Masked stratified sample for hand labelling.
    rng = random.Random(3)
    secretish = re.compile(r"token|secret|password|passwd|api[_-]?key|private[_-]?key|credential|auth", re.I)
    p3 = params["P3"]
    kept = {id(r) for r in flagged["P3"]}
    strata = {
        "old_flag_kept_by_P3": [r for r in flagged["P3"] if r["heuristic"]],
        "new_flag_only_P3": [r for r in flagged["P3"] if not r["heuristic"]],
        "old_flag_dropped_by_P3": [r for r in old if id(r) not in kept and not r["exact_skip"]],
        "secretish_key_unflagged": [r for r in real_all if secretish.search(r["key"]) and not policy("P3", r, **p3) and not r["exact_skip"]],
    }
    sample = []
    for name, rows in strata.items():
        for r in rng.sample(rows, min(30, len(rows))):
            sample.append(dict(stratum=name, key=r["key"], where=r["where"], shape=shape(r["value"]), preview=mask(r["value"]),
                               length=len(r["value"]), heuristic=r["heuristic"], ml=round(r["ml"], 3), _value=r["value"]))
    results["strata_sizes"] = {k: len(v) for k, v in strata.items()}
    with open(DATA / "to_label.jsonl", "w") as f:
        for s in sample:
            f.write(json.dumps(s) + "\n")
    (REPO / "ml" / "results" / "secret_policies.json").write_text(json.dumps(results, indent=1))
    print("strata", results["strata_sizes"], "->", len(sample), "to label")


if __name__ == "__main__":
    main()
