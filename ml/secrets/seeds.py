"""Is the detector's score a lucky run? Train it again with different random seeds and measure the spread.

Same data, features, sample weights, hard-negative mining and validation-chosen threshold as train.py, and the same
test definitions as baselines.py. The first seed pair (0, 1) is the one train.py uses, so it must reproduce the
shipped model's row in ml/results/secret_model.json; the script prints the difference.

    python3 ml/secrets/seeds.py      -> ml/results/secret_seeds.json   (never touches the shipped weights)

Two kinds of spread are reported, and they are not the same thing:
  * seed spread      : the same recipe trained again (model variance), mean +- SD and the range over the runs
  * bootstrap CI     : the same test rows resampled (test-sampling variance), 95% interval of the seed average
The numbers are "model alone, at its own validation threshold". They are not the shipped policy (confirm 0.2 / sure
0.5), so they are not comparable with the policy table in the dashboard.
"""
import json
import pathlib
import sys
import time

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).parent))
from baselines import report
from train import fit, matrix, predict

REPO = pathlib.Path(__file__).resolve().parents[2]
# (first fit, second fit). (0, 1) is train.py's own pair. The rest are spaced out: fit() shuffles with
# default_rng(seed + epoch), so close seeds would reuse each other's batch orders shifted by an epoch.
SEEDS = [(0, 1), (100, 101), (200, 201), (300, 301), (400, 401)]
BOOTSTRAP = 1000
BINS = 10


def train_one(first, second, X, y, w):
    net = fit(X["train"], y["train"], X["val"], y["val"], seed=first, wtr=w)
    hard = (y["train"] == 0) & (predict(net, X["train"]) >= 0.1)
    w2 = w.copy()
    w2[hard] *= 6.0
    net = fit(X["train"], y["train"], X["val"], y["val"], seed=second, wtr=w2)
    return {s: predict(net, X[s]) for s in ("val", "test", "test_unseen")}


def f1_at(p, y, thr):
    pred = p >= thr
    tp = (pred & (y == 1)).sum()
    return 2 * tp / max(pred.sum() + (y == 1).sum(), 1)


def calibration(p, y):
    edges = np.linspace(0, 1, BINS + 1)
    idx = np.clip(np.digitize(p, edges[1:-1]), 0, BINS - 1)
    bins, ece = [], 0.0
    for b in range(BINS):
        m = idx == b
        if m.any():
            bins.append(dict(lo=round(float(edges[b]), 2), hi=round(float(edges[b + 1]), 2), n=int(m.sum()),
                             mean_score=float(p[m].mean()), fraction_secret=float(y[m].mean())))
            ece += m.mean() * abs(p[m].mean() - y[m].mean())
    return bins, float(ece)


def main():
    rows = [json.loads(line) for line in open(REPO / "ml" / "data" / "secrets" / "dataset.jsonl")]
    by = {s: [r for r in rows if r["split"] == s] for s in ("train", "val", "test", "test_unseen")}
    y = {s: np.array([r["label"] for r in by[s]]) for s in by}
    X = {s: matrix(by[s]) for s in by}
    w = np.array([3.0 if r["src"] == "real" else 1.0 for r in by["train"]], dtype=np.float32)
    src = np.array([r["src"] for r in by["test"]])

    runs, preds = [], []
    for k, (first, second) in enumerate(SEEDS):
        t0 = time.time()
        p = train_one(first, second, X, y, w)
        m = report(p["val"], p["test"], p["test_unseen"], y, by)
        bins, ece = calibration(p["test"], y["test"])
        m.update(seed=first, ece=ece, minutes=round((time.time() - t0) / 60, 1))
        runs.append(m)
        preds.append((p, m["threshold"], bins))
        print(f"seed {first:3d}: F1 {m['f1']:.3f} precision {m['precision']:.3f} recall {m['recall']:.3f} unseen {m['unseen_format_recall']:.3f} "
              f"FA/1000 real {m['false_alarms_per_1000_real']:.1f} ECE {ece:.3f} ({m['minutes']} min)", flush=True)

    keys = ["f1", "precision", "recall", "unseen_format_recall", "false_alarms_per_1000_real", "false_alarms_per_1000_hardneg", "roc_auc", "pr_auc", "ece"]
    summary = {k: dict(mean=float(np.mean([r[k] for r in runs])), sd=float(np.std([r[k] for r in runs], ddof=1)),
                       min=float(min(r[k] for r in runs)), max=float(max(r[k] for r in runs))) for k in keys}

    # bootstrap the test rows: the seed-averaged metric, each seed at its own validation threshold
    rng = np.random.default_rng(0)
    n, nu = len(y["test"]), len(y["test_unseen"])
    real = np.where(src == "real")[0]
    boot = {"f1": [], "false_alarms_per_1000_real": [], "unseen_format_recall": []}
    for _ in range(BOOTSTRAP):
        i = rng.integers(0, n, n)
        ir = rng.choice(real, len(real))
        iu = rng.integers(0, nu, nu)
        boot["f1"].append(np.mean([f1_at(p["test"][i], y["test"][i], t) for p, t, _ in preds]))
        boot["false_alarms_per_1000_real"].append(np.mean([1000 * (p["test"][ir] >= t).mean() for p, t, _ in preds]))
        boot["unseen_format_recall"].append(np.mean([(p["test_unseen"][iu] >= t).mean() for p, t, _ in preds]))
    ci = {k: [float(np.percentile(v, 2.5)), float(np.percentile(v, 97.5))] for k, v in boot.items()}

    shipped = json.load(open(REPO / "ml" / "results" / "secret_model.json"))["full"]
    sp, sr = shipped["precision"], shipped["recall"]
    shipped_f1 = 2 * sp * sr / max(sp + sr, 1e-9)
    f1s = sorted(r["f1"] for r in runs)
    out = dict(
        what="Five training runs of the shipped recipe, model alone at its own validation threshold (not the shipped policy).",
        seeds=runs, summary=summary, bootstrap=dict(resamples=BOOTSTRAP, n_test=n, n_real_negatives=int(len(real)), n_unseen=nu, ci95=ci),
        calibration=dict(seed=SEEDS[0][0], bins=preds[0][2], ece=runs[0]["ece"], ece_mean=summary["ece"]["mean"]),
        reproduction=dict(shipped_f1=shipped_f1, seed0_f1=runs[0]["f1"], difference=runs[0]["f1"] - shipped_f1,
                          shipped_rank_among_runs=int(sum(f > shipped_f1 + 1e-9 for f in f1s)) + 1),
        caveats=[
            "The dataset has no repository field, so the bootstrap resamples rows, not repositories. Intervals for the real-negative false-alarm rate are therefore narrower than they should be.",
            "Real negatives count 3 times and mined hard negatives 6 times in training, and the test set mixes synthetic and real rows, so the calibration chart describes this test mix, not real-world prevalence.",
            "Seed spread is model variance; the bootstrap interval is test-sampling variance. They are separate sources of uncertainty.",
        ])
    (REPO / "ml" / "results" / "secret_seeds.json").write_text(json.dumps(out, indent=1))
    print(f"reproduction: shipped F1 {shipped_f1:.3f}, seed 0 here {runs[0]['f1']:.3f} (difference {runs[0]['f1'] - shipped_f1:+.3f})")
    print(f"F1 over {len(SEEDS)} runs: {summary['f1']['mean']:.3f} +- {summary['f1']['sd']:.3f}, range {summary['f1']['min']:.3f} to {summary['f1']['max']:.3f}; "
          f"bootstrap 95% {ci['f1'][0]:.3f} to {ci['f1'][1]:.3f}")


if __name__ == "__main__":
    main()
