"""M2: does a gradient-boosted forest, alone or averaged with the network, beat the network on held-out data?

Same data, features, sample weights, hard-negative mining, validation-chosen threshold and test definitions as
train.py / baselines.py / seeds.py. Five seeds per model. Candidates:

  network        the shipped recipe (seeds.py train_one)
  forest         LightGBM on the same 1,806 inputs, same mining
  mean           average of the two probabilities (no fitted parameter, so nothing leaks from validation)
  logit mean     average of the two logits

Gate (docs/ML_ROADMAP.md, M2): a candidate must beat the network on held-out F1 AND unseen-provider recall by more
than the network's own seed spread (one SD; the two-SD result is recorded too), AND not raise false alarms on real values.

    python3 ml/secrets/ensemble.py     -> ml/results/secret_ensemble.json   (never touches the shipped weights)
"""
import json
import pathlib
import sys
import time

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).parent))
from baselines import report
from seeds import SEEDS as BASE_SEEDS, train_one
from train import matrix

import lightgbm as lgb  # after torch: the other order segfaults on macOS (two OpenMP runtimes)

REPO = pathlib.Path(__file__).resolve().parents[2]
CACHE = REPO / "ml" / "data" / "secrets" / "ensemble_cache.npz"
SPLITS = ("val", "test", "test_unseen")
# The five seeds seeds.py uses, then ten more (spaced out the same way) so the seed spread and the paired
# differences rest on 15 runs, not 5.
SEEDS = BASE_SEEDS + [(500 + 100 * i, 501 + 100 * i) for i in range(10)]
BOOTSTRAP = 2000
# Forest size knobs. Fixed up front, not tuned on test. Chosen so the exported JSON stays small.
FOREST = dict(n_estimators=200, max_depth=6, num_leaves=40, learning_rate=0.08, min_child_samples=20,
              subsample=0.8, subsample_freq=1, colsample_bytree=0.5, reg_lambda=1.0, verbose=-1, n_jobs=4)


def fit_forest(X, y, w, seed):
    """Fit, then again with the training negatives it scored >= 0.1 counting six times (as train.py does)."""
    make = lambda: lgb.LGBMClassifier(random_state=seed, **FOREST)
    model = make().fit(X["train"].astype(np.float32), y["train"], sample_weight=w)
    hard = (y["train"] == 0) & (model.predict_proba(X["train"].astype(np.float32))[:, 1] >= 0.1)
    w2 = w.copy()
    w2[hard] *= 6.0
    return make().fit(X["train"].astype(np.float32), y["train"], sample_weight=w2)


def logit(p):
    p = np.clip(p, 1e-6, 1 - 1e-6)
    return np.log(p / (1 - p))


def sigmoid(z):
    return 1 / (1 + np.exp(-z))


def paired_checks(out, combos, net_p, forest_p, y, by):
    """Paired comparison against the network, per seed and with the unseen rows resampled.

    unseen recall: per-seed difference at each model's own validation threshold, plus a bootstrap over the unseen rows
    (the difference averaged over seeds). Real values: how many of the real GitHub values in val+test each model flags
    (the held-out values; the shipped policy's own count is 10 of 5,707)."""
    rng = np.random.default_rng(0)
    nu = len(y["test_unseen"])
    real = {s: np.array([r["src"] == "real" for r in by[s]]) for s in ("val", "test")}
    n_real = int(real["val"].sum() + real["test"].sum())
    out["paired"] = {"seeds": len(net_p), "n_unseen": nu, "n_real_val_test": n_real}
    thr = {name: [report(*(mix(n, f)[s] for s in SPLITS), y, by)["threshold"] for n, f in zip(net_p, forest_p)] for name, mix in combos.items()}
    flags = {}
    for name, mix in combos.items():
        hit_un = np.array([(mix(n, f)["test_unseen"] >= t) for (n, f), t in zip(zip(net_p, forest_p), thr[name])])  # seeds x rows
        real_hits = [int(sum((mix(n, f)[s][real[s]] >= t).sum() for s in ("val", "test"))) for (n, f), t in zip(zip(net_p, forest_p), thr[name])]
        flags[name] = (hit_un, real_hits)
    base_un, base_real = flags["network"]
    for name in combos:
        if name == "network":
            continue
        hit_un, real_hits = flags[name]
        per_seed = (hit_un.mean(1) - base_un.mean(1))
        boot = []
        for _ in range(BOOTSTRAP):
            i = rng.integers(0, nu, nu)
            boot.append(float((hit_un[:, i].mean(1) - base_un[:, i].mean(1)).mean()))
        lo, hi = float(np.percentile(boot, 2.5)), float(np.percentile(boot, 97.5))
        out["paired"][name] = dict(
            unseen_diff_per_seed=[float(x) for x in per_seed], unseen_diff_mean=float(per_seed.mean()),
            unseen_seeds_better=int((per_seed > 0).sum()), unseen_diff_bootstrap_ci95=[lo, hi],
            real_flagged_mean=float(np.mean(real_hits)), network_real_flagged_mean=float(np.mean(base_real)),
            real_flagged_per_seed=real_hits, network_real_flagged_per_seed=base_real)
        d = out["paired"][name]
        print(f"paired {name}: unseen diff {d['unseen_diff_mean']:+.3f}, better in {d['unseen_seeds_better']}/{len(net_p)} seeds, "
              f"bootstrap 95% [{lo:+.3f}, {hi:+.3f}]; real values flagged {d['real_flagged_mean']:.1f} vs network {d['network_real_flagged_mean']:.1f} of {n_real}")


def main():
    rows = [json.loads(line) for line in open(REPO / "ml" / "data" / "secrets" / "dataset.jsonl")]
    by = {s: [r for r in rows if r["split"] == s] for s in ("train", "val", "test", "test_unseen")}
    y = {s: np.array([r["label"] for r in by[s]]) for s in by}
    X = {s: matrix(by[s]) for s in by}
    w = np.array([3.0 if r["src"] == "real" else 1.0 for r in by["train"]], dtype=np.float32)

    cache = dict(np.load(CACHE)) if CACHE.exists() else {}
    net_p, forest_p = [], []
    for k, (first, second) in enumerate(SEEDS):
        if f"net{first}_val" not in cache:
            t0 = time.time()
            p = train_one(first, second, X, y, w)
            model = fit_forest(X, y, w, seed=first)
            for s in SPLITS:
                cache[f"net{first}_{s}"] = p[s]
                cache[f"forest{first}_{s}"] = model.predict_proba(X[s].astype(np.float32))[:, 1]
            np.savez(CACHE, **cache)
            print(f"seed {first}: trained network + forest in {time.time() - t0:.0f}s", flush=True)
            if first == 0:
                model.booster_.save_model(str(REPO / "ml" / "data" / "secrets" / "forest_seed0.txt"))
        net_p.append({s: cache[f"net{first}_{s}"] for s in SPLITS})
        forest_p.append({s: cache[f"forest{first}_{s}"] for s in SPLITS})

    combos = {
        "network": lambda n, f: n,
        "forest": lambda n, f: f,
        "mean": lambda n, f: {s: (n[s] + f[s]) / 2 for s in SPLITS},
        "logit mean": lambda n, f: {s: sigmoid((logit(n[s]) + logit(f[s])) / 2) for s in SPLITS},
    }
    keys = ["f1", "precision", "recall", "unseen_format_recall", "false_alarms_per_1000_real", "false_alarms_per_1000_hardneg",
            "roc_auc", "pr_auc"]
    out = {"what": "Five seeds each; model at its own validation threshold, as in seeds.py.", "forest_params": FOREST, "candidates": {}}
    for name, mix in combos.items():
        runs = [report(*(mix(n, f)[s] for s in SPLITS), y, by) for n, f in zip(net_p, forest_p)]
        out["candidates"][name] = {
            "runs": runs,
            "summary": {k: dict(mean=float(np.mean([r[k] for r in runs])), sd=float(np.std([r[k] for r in runs], ddof=1)),
                                min=float(min(r[k] for r in runs)), max=float(max(r[k] for r in runs))) for k in keys},
        }
    base = out["candidates"]["network"]["summary"]
    out["gate"] = {}
    print(f"{'candidate':12} {'F1':>13} {'unseen recall':>15} {'FA/1000 real':>13} {'FA/1000 lookalike':>18}")
    for name, c in out["candidates"].items():
        s = c["summary"]
        print(f"{name:12} {s['f1']['mean']:.3f}+-{s['f1']['sd']:.3f} {s['unseen_format_recall']['mean']:.3f}+-{s['unseen_format_recall']['sd']:.3f}"
              f" {s['false_alarms_per_1000_real']['mean']:13.2f} {s['false_alarms_per_1000_hardneg']['mean']:18.2f}")
        if name == "network":
            continue
        # the plan's rule: beat the network by more than its own seed spread (1 SD); the 2 SD result is kept as an extra
        d_f1 = s["f1"]["mean"] - base["f1"]["mean"]
        d_un = s["unseen_format_recall"]["mean"] - base["unseen_format_recall"]["mean"]
        d_fa = s["false_alarms_per_1000_real"]["mean"] - base["false_alarms_per_1000_real"]["mean"]
        out["gate"][name] = dict(
            delta_f1=d_f1, f1_spread=base["f1"]["sd"], f1_pass=bool(d_f1 > base["f1"]["sd"]), f1_pass_2sd=bool(d_f1 > 2 * base["f1"]["sd"]),
            delta_unseen=d_un, unseen_spread=base["unseen_format_recall"]["sd"], unseen_pass=bool(d_un > base["unseen_format_recall"]["sd"]),
            unseen_pass_2sd=bool(d_un > 2 * base["unseen_format_recall"]["sd"]),
            delta_real_alarms_per_1000=d_fa, alarms_pass=bool(d_fa <= 0.0))
        g = out["gate"][name]
        g["passes"] = g["f1_pass"] and g["unseen_pass"] and g["alarms_pass"]
        g["passes_2sd"] = g["f1_pass_2sd"] and g["unseen_pass_2sd"] and g["alarms_pass"]
        print(f"   gate vs network: dF1 {d_f1:+.3f} (spread {g['f1_spread']:.3f}) dUnseen {d_un:+.3f} (spread {g['unseen_spread']:.3f}) "
              f"dRealAlarms {d_fa:+.2f}/1000 -> {'PASS' if g['passes'] else 'fail'} (2 SD bar: {'pass' if g['passes_2sd'] else 'fail'})")
    paired_checks(out, combos, net_p, forest_p, y, by)
    (REPO / "ml" / "results" / "secret_ensemble.json").write_text(json.dumps(out, indent=1))


if __name__ == "__main__":
    main()
