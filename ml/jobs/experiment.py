"""Can a job's config predict how long the job takes? (ML roadmap item 4)

Target: the median wall-clock time of a job over its recent successful runs (ml/jobs/collect.py). A job is matched to its
API record by id or `name:`, exactly or as a matrix variant ("<name> (...)"). Features come from the job's own YAML and
never include `timeout-minutes` (the use case is suggesting one when it is missing): runner OS, matrix size, step
counts, script size and a few dozen command keywords.

Models are scored on held-out REPOSITORIES (GroupKFold), against two baselines: the global median and the median per
runner OS. Ship gate, decided before looking at the result: the model must cut the median error by at least 10% against
the per-OS baseline AND have at least 60% of jobs within a factor of 2. If it does not, the result is written up and
nothing ships.

    python3 ml/jobs/experiment.py        -> ml/results/job_durations.json
"""
import json
import math
import pathlib
import re
import statistics

import numpy as np
import yaml
from scipy.stats import spearmanr
from sklearn.ensemble import HistGradientBoostingRegressor
from sklearn.linear_model import Ridge
from sklearn.model_selection import GroupKFold
from sklearn.preprocessing import StandardScaler

ROOT = pathlib.Path(__file__).resolve().parents[2]
KEYWORDS = ["build", "test", "install", "docker", "deploy", "publish", "release", "lint", "format", "check", "clippy", "cache",
            "artifact", "checkout", "setup-", "cargo", "npm", "yarn", "pnpm", "pip", "pytest", "gradle", "mvn", "maven", "go test",
            "go build", "make", "cmake", "dotnet", "xcodebuild", "swift", "helm", "kubectl", "terraform", "e2e", "integration",
            "benchmark", "coverage", "sleep", "wait"]


def runner(job):
    labels = job.get("runs-on")
    text = " ".join(map(str, labels)) if isinstance(labels, list) else json.dumps(labels) if isinstance(labels, dict) else str(labels)
    text = text.lower()
    if "${{" in text and isinstance(job.get("strategy"), dict):  # the runner comes from the matrix
        text += " " + json.dumps(job["strategy"].get("matrix", {})).lower()
    return [int(k in text) for k in ("ubuntu", "linux", "windows", "macos", "self-hosted", "arm", "large", "xlarge")] + [int("${{" in text)]


def matrix_size(job):
    m = (job.get("strategy") or {}).get("matrix") if isinstance(job.get("strategy"), dict) else None
    if not isinstance(m, dict):
        return 0, 1
    n = 1
    for k, v in m.items():
        if k not in ("include", "exclude") and isinstance(v, list):
            n *= max(len(v), 1)
    return 1, min(n + len(m.get("include", []) if isinstance(m.get("include"), list) else []), 64)


def features(job):
    steps = [s for s in job.get("steps", []) if isinstance(s, dict)]
    runs = "\n".join(str(s.get("run", "")) for s in steps)
    text = (runs + " " + " ".join(f"{s.get('uses', '')} {s.get('name', '')}" for s in steps)).lower()
    is_matrix, size = matrix_size(job)
    f = runner(job) + [is_matrix, math.log2(size), math.log1p(len(steps)), math.log1p(sum("uses" in s for s in steps)),
                       math.log1p(sum("run" in s for s in steps)), math.log1p(len(runs)), math.log1p(runs.count("\n")),
                       int(bool(job.get("container"))), int(bool(job.get("services")))]
    return f + [math.log1p(text.count(k)) for k in KEYWORDS]


def load():
    rows = []
    for path in sorted((ROOT / "ml" / "data" / "jobs").glob("*.json")):
        rec = json.loads(path.read_text())
        raw = ROOT / "ml" / "data" / "raw" / rec["file"]
        try:
            jobs = (yaml.safe_load(raw.read_text()) or {}).get("jobs") or {}
        except Exception:
            continue
        if not isinstance(jobs, dict):
            continue
        seen = {}  # api job name -> durations (s)
        for run in rec["runs"]:
            for j in run["jobs"]:
                if j["conclusion"] == "success" and j["started_at"] and j["completed_at"]:
                    from datetime import datetime
                    t = lambda s: datetime.fromisoformat(s.replace("Z", "+00:00"))
                    d = (t(j["completed_at"]) - t(j["started_at"])).total_seconds()
                    if d > 0:
                        seen.setdefault(j["name"], []).append(d)
        repo = "__".join(rec["file"].split("__")[:2])
        for jid, job in jobs.items():
            if not isinstance(job, dict) or "uses" in job:
                continue
            names = {jid} | ({job["name"]} if isinstance(job.get("name"), str) and "${{" not in job["name"] else set())
            obs = [d for n, ds in seen.items() for d in ds if any(n == x or n.startswith(x + " (") for x in names)]
            if len(obs) >= 2 and statistics.median(obs) >= 5:
                rows.append(dict(repo=repo, file=rec["file"], job=jid, minutes=statistics.median(obs) / 60, x=features(job)))
    return rows


def main():
    rows = load()
    out = dict(jobs=len(rows), repos=len({r["repo"] for r in rows}))
    print(out, flush=True)
    if len(rows) < 300:
        out["verdict"] = f"only {len(rows)} matched jobs; too few to say anything, nothing ships"
        (ROOT / "ml" / "results" / "job_durations.json").write_text(json.dumps(out, indent=1))
        return print(out["verdict"])
    X = np.array([r["x"] for r in rows], dtype=float)
    y = np.log2(np.array([max(r["minutes"], 0.05) for r in rows]))
    g = np.array([r["repo"] for r in rows])
    os_key = np.array([int(r["x"][0] or r["x"][1]) * 1 + int(r["x"][2]) * 2 + int(r["x"][3]) * 4 for r in rows])  # linux/windows/macos
    pred = {k: np.zeros(len(y)) for k in ("global median", "median per runner OS", "ridge", "gradient-boosted trees")}
    q90 = {k: np.zeros(len(y)) for k in ("ridge",)}
    for tr, te in GroupKFold(5).split(X, y, g):
        pred["global median"][te] = np.median(y[tr])
        for k in np.unique(os_key[te]):
            m = os_key[tr] == k
            pred["median per runner OS"][te[os_key[te] == k]] = np.median(y[tr][m]) if m.sum() >= 5 else np.median(y[tr])
        sc = StandardScaler().fit(X[tr])
        ridge = Ridge(alpha=30.0).fit(sc.transform(X[tr]), y[tr])
        pred["ridge"][te] = ridge.predict(sc.transform(X[te]))
        res = y[tr] - ridge.predict(sc.transform(X[tr]))
        q90["ridge"][te] = np.quantile(np.abs(res), 0.9)  # the interval half-width, in log2 units
        pred["gradient-boosted trees"][te] = HistGradientBoostingRegressor(max_iter=150, learning_rate=0.05, max_depth=3, random_state=0).fit(X[tr], y[tr]).predict(X[te])
    table = {}
    for k, p in pred.items():
        e = np.abs(p - y)
        table[k] = dict(median_error_factor=float(2 ** np.median(e)), within_2x=float((e <= 1).mean()), spearman=float(spearmanr(p, y)[0]) if k.endswith(("median", "OS")) is False else None)
    cover = float((np.abs(pred["ridge"] - y) <= q90["ridge"]).mean())
    table["ridge"]["interval_90_coverage_on_held_out_repos"] = cover
    table["ridge"]["interval_90_typical_factor"] = float(2 ** float(np.median(q90["ridge"])))
    base, best = table["median per runner OS"], max(("ridge", "gradient-boosted trees"), key=lambda k: table[k]["within_2x"])
    gain = 1 - np.log2(table[best]["median_error_factor"]) / np.log2(base["median_error_factor"])
    ship = bool(gain >= 0.10 and table[best]["within_2x"] >= 0.60)
    out.update(models=table, best=best, error_reduction_vs_os_baseline=float(gain), ship=ship,
               gate="median error cut by at least 10% against the per-OS baseline and at least 60% of jobs within a factor of 2",
               verdict="gate passed" if ship else "gate NOT passed: the config does not predict job time well enough to ship; written up as a negative result, nothing ships")
    (ROOT / "ml" / "results" / "job_durations.json").write_text(json.dumps(out, indent=1))
    print(f"{'model':26} {'typical error':>14} {'within 2x':>10} {'Spearman':>9}")
    for k, m in table.items():
        print(f"{k:26} {m['median_error_factor']:13.2f}x {m['within_2x']:10.2f} {m['spearman'] if m['spearman'] is not None else float('nan'):9.2f}")
    print(f"ridge 90% interval covers {cover:.2f} of held-out jobs, typical width factor {table['ridge']['interval_90_typical_factor']:.1f}x")
    print(out["verdict"], f"(best {best}, error reduction vs per-OS baseline {gain:.0%})")


if __name__ == "__main__":
    main()
