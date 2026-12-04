"""Graph spike (ML roadmap, stage G): does the `needs:` graph add signal that per-job features do not?

Target (independent of every PipeChecker rule): the real wall-clock time of the workflow, from run history
(ml/data/runs.jsonl, same definition as ml/runtime.py: median minutes over first-attempt runs of at least 30 s,
at least MIN_RUNS runs). Wall-clock time of a DAG is a relational quantity: jobs run in parallel and a chain of
`needs:` adds up, so a model that only sees counts can miss it.

Gate, fixed before running: on held-out repositories (GroupKFold by repository), adding graph features to the best
non-graph feature set must cut the mean absolute error of log duration by at least 5% AND the 95% interval of the
difference, from a bootstrap over repositories, must exclude zero. Only then is a graph neural network worth building
(a network sees nothing the hand-made graph features cannot, on 2,000 workflows). Otherwise: write up and stop.

    python3 ml/graph_spike.py     -> ml/results/graph_spike.json
"""
import json
import pathlib

import numpy as np
import yaml
from sklearn.ensemble import HistGradientBoostingRegressor
from sklearn.model_selection import GroupKFold

REPO = pathlib.Path(__file__).resolve().parents[1]
MIN_RUNS, MIN_SECONDS, BOOTSTRAP = 20, 30, 2000
KEYWORDS = ["test", "pytest", "cargo", "npm", "docker", "build", "lint", "install", "deploy", "cmake", "gradle", "mvn", "pip", "make",
            "playwright", "cypress", "e2e", "integration", "benchmark", "release"]


def duration(runs):
    secs = [r[3] for r in runs if r[2] == 1 and r[3] is not None and r[3] >= MIN_SECONDS]
    return float(np.median(secs)) / 60 if len(secs) >= MIN_RUNS else None


def matrix_size(job):
    m = ((job.get("strategy") or {}).get("matrix")) if isinstance(job.get("strategy"), dict) else None
    if not isinstance(m, dict):
        return 1
    n = 1
    for k, v in m.items():
        if k not in ("include", "exclude") and isinstance(v, list):
            n *= max(len(v), 1)
    return n + (len(m["include"]) if isinstance(m.get("include"), list) else 0)


def job_features(job):
    steps = [s for s in (job.get("steps") or []) if isinstance(s, dict)]
    text = " ".join(str(s.get("run", "")) for s in steps).lower()
    runner = str(job.get("runs-on", "")).lower()
    return dict(steps=len(steps), chars=len(text), uses=sum("uses" in s for s in steps), matrix=matrix_size(job),
                windows=int("windows" in runner), mac=int("macos" in runner), **{f"kw_{k}": text.count(k) for k in KEYWORDS})


def graph_stats(jobs, feats):
    """Longest chain, width, and the heaviest path by steps / script size / matrix, from the `needs:` edges."""
    needs = {}
    for jid, job in jobs.items():
        n = job.get("needs") or []
        needs[jid] = [x for x in ([n] if isinstance(n, str) else n) if x in jobs and x != jid]
    memo = {}

    def best(jid, weight, trail=()):
        key = (jid, weight)
        if key in memo:
            return memo[key]
        if jid in trail:  # a cycle: stop
            return 0
        up = max((best(p, weight, trail + (jid,)) for p in needs[jid]), default=0)
        memo[key] = up + (1 if weight == "one" else feats[jid][weight])
        return memo[key]

    level = {j: best(j, "one") for j in jobs}
    widths = np.bincount(list(level.values()))
    return dict(depth=max(level.values()), width=int(widths.max()), edges=sum(len(v) for v in needs.values()),
                roots=sum(not v for v in needs.values()), max_fanin=max(len(v) for v in needs.values()),
                path_steps=max(best(j, "steps") for j in jobs), path_chars=max(best(j, "chars") for j in jobs),
                path_matrix=max(best(j, "matrix") for j in jobs))


def workflow_rows():
    runs = {json.loads(l)["file"]: json.loads(l) for l in open(REPO / "ml" / "data" / "runs.jsonl")}
    rows = []
    for file, r in runs.items():
        y = duration(r["runs"]) if r["status"] == "ok" else None
        if y is None:
            continue
        try:
            doc = yaml.safe_load(open(REPO / file).read())
        except (yaml.YAMLError, OSError, UnicodeDecodeError):
            continue
        jobs = {k: v for k, v in ((doc or {}).get("jobs") or {}).items() if isinstance(v, dict)} if isinstance(doc, dict) else {}
        if not jobs:
            continue
        feats = {jid: job_features(j) for jid, j in jobs.items()}
        jf = list(feats.values())
        base = {f"sum_{k}": float(sum(x[k] for x in jf)) for k in jf[0]}
        base.update({f"max_{k}": float(max(x[k] for x in jf)) for k in ("steps", "chars", "matrix")})
        base["jobs"] = len(jobs)
        name = pathlib.Path(file).name.split("__")
        rows.append(dict(repo="/".join(name[:2]), y=np.log(y), base=base, graph=graph_stats(jobs, feats)))
    return rows


def cv_predict(X, y, groups, seed=0):
    pred = np.zeros(len(y))
    for tr, te in GroupKFold(n_splits=5).split(X, y, groups):
        m = HistGradientBoostingRegressor(max_iter=200, learning_rate=0.05, max_depth=4, random_state=seed).fit(X[tr], y[tr])
        pred[te] = m.predict(X[te])
    return pred


def main():
    rows = workflow_rows()
    y = np.array([r["y"] for r in rows])
    groups = np.array([r["repo"] for r in rows])
    bkeys, gkeys = sorted(rows[0]["base"]), sorted(rows[0]["graph"])
    Xb = np.array([[r["base"][k] for k in bkeys] for r in rows], dtype=float)
    Xg = np.array([[r["graph"][k] for k in gkeys] for r in rows], dtype=float)
    print(f"{len(rows)} workflows, {len(set(groups))} repositories, median duration {np.exp(np.median(y)):.1f} min")

    err = {}
    for name, X in (("constant (median)", np.zeros((len(y), 1))), ("per-job features (no graph)", Xb),
                    ("per-job + graph features", np.hstack([Xb, Xg])), ("graph features only", Xg)):
        preds = np.mean([cv_predict(X, y, groups, seed) for seed in range(3)], axis=0)
        err[name] = np.abs(preds - y)
        print(f"{name:30} MAE(log) {err[name].mean():.3f}  within 2x {np.mean(err[name] < np.log(2)):.2f}")

    # bootstrap over repositories: relative cut in MAE from adding graph features
    repos = sorted(set(groups))
    idx = {r: np.where(groups == r)[0] for r in repos}
    rng = np.random.default_rng(0)
    cuts = []
    for _ in range(BOOTSTRAP):
        pick = np.concatenate([idx[r] for r in rng.choice(repos, len(repos))])
        cuts.append(1 - err["per-job + graph features"][pick].mean() / err["per-job features (no graph)"][pick].mean())
    cut = 1 - err["per-job + graph features"].mean() / err["per-job features (no graph)"].mean()
    ci = [float(np.percentile(cuts, 2.5)), float(np.percentile(cuts, 97.5))]
    passed = bool(cut >= 0.05 and ci[0] > 0)
    print(f"adding graph features cuts MAE by {100 * cut:.1f}% (95% {100 * ci[0]:.1f}% to {100 * ci[1]:.1f}%): gate {'PASSED' if passed else 'failed'}")
    out = dict(workflows=len(rows), repositories=len(repos), mae_log={k: float(v.mean()) for k, v in err.items()},
               within_2x={k: float(np.mean(v < np.log(2))) for k, v in err.items()}, graph_cut_in_mae=float(cut), ci95=ci,
               gate_passed=passed, features=dict(per_job=bkeys, graph=gkeys))
    (REPO / "ml" / "results" / "graph_spike.json").write_text(json.dumps(out, indent=1))


if __name__ == "__main__":
    main()
