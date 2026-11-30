"""Compare secret-detection policies and the shipped model against the new one, on identical data.

h = original name-based heuristic and skip = exact "cannot be a secret" pre-filter (both from the real Rust code,
examples/secret_eval.rs); the network scores come from the exported weights, scored in Python with the same feature
code that tests/data/secret_golden.json pins to the Rust implementation.

Policies
  P0  original heuristic                              h
  P1  heuristic + exact rules                         h and not skip
  P3  pre-filter, then heuristic confirmed or network sure
                                                       not skip and ((h and s >= confirm) or s >= sure)
The two thresholds of a model are chosen on the validation split only (<= 3 false alarms per 1,000 real validation
values) and written into src/ml/secret_model.json; the previous model keeps its thresholds 0.2 / 0.5.

Test sets are the same for both models: the synthetic test split, positives of 31 providers held out of the new
training data, and real values split by repository (train / val / test repositories reported separately).

    cargo build --release --example secret_eval && python3 ml/secrets/evaluate.py
"""
import hashlib
import itertools
import json
import pathlib
import random
import re
import subprocess
import sys

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import features as F

REPO = pathlib.Path(__file__).resolve().parents[2]
DATA = REPO / "ml" / "data" / "secrets"
BIN = REPO / "target" / "release" / "examples" / "secret_eval"
NEW_MODEL = REPO / "src" / "ml" / "secret_model.json"
OLD_MODEL = DATA / "old_model.json"


def run_rust(records):
    inp = "\n".join(json.dumps(dict(key=r["key"], value=r["value"], where=r["where"])) for r in records) + "\n"
    out = subprocess.run([str(BIN)], input=inp, capture_output=True, text=True, check=True).stdout.splitlines()
    return [json.loads(l) for l in out]


class Model:
    def __init__(self, path):
        d = json.load(open(path))
        self.h = d["hidden"]
        self.w1 = np.array(d["w1"], dtype=np.float32).reshape(F.N_INPUT, self.h)
        self.b1, self.w2, self.b2 = np.array(d["b1"], dtype=np.float32), np.array(d["w2"], dtype=np.float32), np.float32(d["b2"])
        self.confirm, self.sure = d.get("confirm_threshold", 0.2), d.get("sure_threshold", 0.5)

    def score_features(self, sparse, dense):
        h = self.b1.copy()
        for i, w in sparse:
            h += np.float32(w) * self.w1[i]
        h += np.array(dense, dtype=np.float32) @ self.w1[F.N_SPARSE:]
        return float(1 / (1 + np.exp(-(np.maximum(h, 0) @ self.w2 + self.b2))))


def policy(r, score, confirm, sure):
    return (not r["exact_skip"]) and ((r["heuristic"] and score >= confirm) or score >= sure)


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


def split_of(repo):
    h = int(hashlib.md5(f"secrets:{repo}".encode()).hexdigest(), 16) % 100
    return "train" if h < 70 else ("val" if h < 85 else "test")


def main():
    old, new = Model(OLD_MODEL), Model(NEW_MODEL)
    ds = [json.loads(l) for l in open(DATA / "dataset.jsonl")]
    real_all = [json.loads(l) for l in open(DATA / "real.jsonl")]
    for rows in (ds, real_all):
        for r, s in zip(rows, run_rust(rows)):
            r["heuristic"], r["exact_skip"], r["rust_ml"] = s["heuristic"], s["exact_skip"], s["ml"]
            sparse, dense = F.featurize(r["key"], r["value"], r["where"])
            r["old"], r["new"] = old.score_features(sparse, dense), new.score_features(sparse, dense)
    # the Rust example embeds whichever model was compiled in; it must be the new one for this check
    drift = max(abs(r["new"] - r["rust_ml"]) for r in ds[:2000])
    print(f"python vs rust score, max difference over 2000 values: {drift:.5f}")
    assert drift < 2e-3, "Rust and Python disagree: rebuild the example (cargo build --release --example secret_eval)"

    by = {s: [r for r in ds if r["split"] == s] for s in ("val", "test", "test_unseen")}
    val, labels = by["val"], [r["label"] for r in by["val"]]
    real_val = [r for r in val if r["src"] == "real"]

    grid = []
    for lo, hi in itertools.product((0.02, 0.05, 0.1, 0.2, 0.3), (0.3, 0.5, 0.7, 0.9)):
        f1, _, _ = f1_of([policy(r, r["new"], lo, hi) for r in val], labels)
        fa = 1000 * np.mean([policy(r, r["new"], lo, hi) for r in real_val])
        if fa <= 3:
            grid.append((f1, fa, lo, hi))
    top = max(g[0] for g in grid)
    # within 0.003 of the best validation F1, take the fewest real false alarms; ties go to the lower confirm threshold
    f1, fa, lo, hi = sorted((g for g in grid if g[0] >= top - 0.003), key=lambda g: (g[1], g[2]))[0]
    best = (f1, (lo, hi))
    new.confirm, new.sure = best[1]
    print("new model thresholds chosen on validation:", best[1], f"(val F1 {best[0]:.3f})")
    d = json.load(open(NEW_MODEL))
    d["confirm_threshold"], d["sure_threshold"] = new.confirm, new.sure
    NEW_MODEL.write_text(json.dumps(d, separators=(",", ":")))

    models = {"shipped model": ("old", old.confirm, old.sure), "new model": ("new", new.confirm, new.sure)}
    results = {"thresholds": {"shipped": [old.confirm, old.sure], "new": [new.confirm, new.sure]}, "synthetic": {}, "real": {}}
    test = by["test"]
    tl = [r["label"] for r in test]
    real_t = [r for r in test if r["src"] == "real"]
    hard_t = [r for r in test if r["src"] == "hardneg"]
    unseen = by["test_unseen"]

    def row(flagger):
        f1, p, rc = f1_of([flagger(r) for r in test], tl)
        by_kind = {}
        for r in unseen:
            by_kind.setdefault(r["kind"], []).append(flagger(r))
        return dict(f1=f1, precision=p, recall=rc, unseen_provider_recall=float(np.mean([flagger(r) for r in unseen])),
                    unseen_recall_structured=float(np.mean(by_kind["structured"])), unseen_recall_keyword=float(np.mean(by_kind["keyword"])),
                    false_alarms_per_1000_real=1000 * float(np.mean([flagger(r) for r in real_t])),
                    false_alarms_per_1000_hard=1000 * float(np.mean([flagger(r) for r in hard_t])))

    results["synthetic"]["original heuristic"] = row(lambda r: r["heuristic"])
    results["synthetic"]["heuristic + exact rules"] = row(lambda r: r["heuristic"] and not r["exact_skip"])
    for name, (col, lo, hi) in models.items():
        results["synthetic"][name] = row(lambda r, col=col, lo=lo, hi=hi: policy(r, r[col], lo, hi))
    for n, v in results["synthetic"].items():
        print(f"{n:26}", {k: round(x, 3) for k, x in v.items()})

    # Real values by repository split (the same split the training used).
    for r in real_all:
        r["split"] = split_of(r["repo"])
    for split in ("train", "val", "test", "all"):
        rows = real_all if split == "all" else [r for r in real_all if r["split"] == split]
        results["real"][split] = dict(
            values=len(rows), original=sum(r["heuristic"] for r in rows),
            exact_rules=sum(r["heuristic"] and not r["exact_skip"] for r in rows),
            **{n: sum(policy(r, r[col], lo, hi) for r in rows) for n, (col, lo, hi) in models.items()})
        print("real", split, results["real"][split])

    # Named regression case: a real token format the first model missed.
    cases = [r for r in real_all if r["key"] == "projectToken" and r["value"].startswith("chpt_")]
    if cases:
        c = cases[0]
        results["chpt_case"] = dict(split=c["split"], heuristic=c["heuristic"], shipped=round(c["old"], 3), new=round(c["new"], 3))
        print("chpt_ regression case:", results["chpt_case"])

    # Masked sample for hand labelling, held-out (test) repositories only.
    rng = random.Random(21)
    test_real = [r for r in real_all if r["split"] == "test"]
    secretish = re.compile(r"token|secret|password|passwd|api[_-]?key|private[_-]?key|credential|auth", re.I)
    cl, cs = new.confirm, new.sure
    strata = {
        "flagged_by_new_model": [r for r in test_real if policy(r, r["new"], cl, cs)],
        "old_heuristic_flag_dropped": [r for r in test_real if r["heuristic"] and not policy(r, r["new"], cl, cs) and not r["exact_skip"]],
        "secretish_key_unflagged": [r for r in test_real if secretish.search(r["key"]) and not policy(r, r["new"], cl, cs) and not r["exact_skip"]],
    }
    sample = []
    for name, rows in strata.items():
        for r in rng.sample(rows, min(200 if name == "flagged_by_new_model" else 40, len(rows))):
            sample.append(dict(stratum=name, key=r["key"], where=r["where"], shape=shape(r["value"]), preview=mask(r["value"]),
                               length=len(r["value"]), heuristic=r["heuristic"], new=round(r["new"], 3), old=round(r["old"], 3)))
    results["sample_sizes"] = {k: len(v) for k, v in strata.items()}
    with open(DATA / "to_label.jsonl", "w") as f:
        for s in sample:
            f.write(json.dumps(s) + "\n")
    (REPO / "ml" / "results" / "secret_policies.json").write_text(json.dumps(results, indent=1))
    print("strata", results["sample_sizes"])


if __name__ == "__main__":
    main()
