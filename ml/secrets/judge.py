"""One yardstick for the 0.6.8 bars: the metrics of any final score on the same data.

    cargo build --release --example secret_eval
    python3 ml/secrets/judge.py            -> ml/results/attack_defend_baseline.json

`load()` scores every row once with the shipped Rust code (`rust` = the two-voter score, plus the old name rule and the
exact-rule verdict). A candidate model is judged by giving `metrics` a different score per row. The policy and its
0.2 / 0.5 thresholds never change. Rows come from dataset.jsonl (splits train / val / test / test_unseen) and from
real.jsonl (values of public workflows; only repositories in the validation and test splits count).
"""
import json
import pathlib
import sys
import zlib

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).parent))
from evaluate import DATA, f1_of, policy, run_rust, split_of

REPO = pathlib.Path(__file__).resolve().parents[2]
CONFIRM, SURE = 0.2, 0.5


def load():
    rows = [json.loads(l) for l in open(DATA / "dataset.jsonl")]
    real = [json.loads(l) for l in open(DATA / "real.jsonl")]
    real = [r for r in real if split_of(r["repo"]) in ("val", "test")]
    for group in (rows, real):
        for r, s in zip(group, run_rust(group)):
            r["heuristic"], r["exact_skip"], r["rust"] = s["heuristic"], s["exact_skip"], s["ml"]
    return rows, real


def calibration_half(row):
    """Half of the validation split: never used to stop training, kept for conformal calibration."""
    return zlib.crc32(row["value"].encode()) % 2 == 1


def logit(p):
    p = np.clip(np.asarray(p, dtype=np.float64), 1e-7, 1 - 1e-7)
    return np.log(p / (1 - p))


def sigmoid(z):
    return 1 / (1 + np.exp(-z))


def flags(rows, scores):
    return np.array([policy(r, s, CONFIRM, SURE) for r, s in zip(rows, scores)])


def metrics(rows, scores, real, real_scores):
    by = {s: [i for i, r in enumerate(rows) if r["split"] == s] for s in ("test", "test_unseen")}
    f = flags(rows, scores)
    f1, precision, recall = f1_of(f[by["test"]], [rows[i]["label"] for i in by["test"]])
    return dict(f1=f1, precision=precision, recall=recall,
                unseen_provider_recall=float(f[by["test_unseen"]].mean()),
                real_held_out_values=len(real), real_held_out_flags=int(flags(real, real_scores).sum()))


def main():
    rows, real = load()
    out = metrics(rows, [r["rust"] for r in rows], real, [r["rust"] for r in real])
    (REPO / "ml" / "results" / "attack_defend_baseline.json").write_text(json.dumps(out, indent=1) + "\n")
    print(json.dumps(out, indent=1))


if __name__ == "__main__":
    main()
