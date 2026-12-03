"""Which findings do people fix? Per-rule fix rates from workflow-file history. (ML roadmap item 5)

For each file ml/fixes/collect.py saved three versions: v0 (~180 days before the corpus copy), v1 (~90 days) and v2 (the
corpus copy). The real `pipechecker` is run on each. For each pair of neighbouring versions, a finding is identified by
(rule, job) and counted: of the `a` findings in the older version and `b` in the newer, max(0, a - b) were fixed and
min(a, b) were not. Findings in a job that no longer exists are left out (a rename or a deleted job is not a fix).
Unchanged files count as "not fixed": that is the honest base rate of how often a finding is dealt with in ~90 days.

The question is whether ranking findings by how often people fix them tells you anything beyond severity. Both are scored
on held-out REPOSITORIES (GroupKFold) by AUC. Ship gate, decided before looking: the per-rule fix-rate table must beat
the severity ordering by at least 0.03 AUC. Only then is src/ml/fix_rates.json written.

Caveats that stay with the numbers: "fixed" is not "important" (bots such as Dependabot and Renovate do many pinning
fixes), a rewrite can remove findings by accident, and the sample is public workflows of active repositories.

    python3 ml/fixes/analyze.py          -> ml/results/fix_rates.json (and src/ml/fix_rates.json if the gate passes)
"""
import collections
import json
import math
import pathlib
import subprocess

import numpy as np
import yaml
from sklearn.linear_model import LogisticRegression
from sklearn.metrics import roc_auc_score
from sklearn.model_selection import GroupKFold

ROOT = pathlib.Path(__file__).resolve().parents[2]
BIN = ROOT / "target" / "release" / "pipechecker"
SEV = {"Error": 2, "Warning": 1, "Info": 0}
MIN_UNITS, MIN_REPOS, GATE = 30, 5, 0.03


def findings(path):
    r = subprocess.run([str(BIN), "--format", "json", str(path)], capture_output=True, text=True)
    try:
        data = json.loads(r.stdout)
        data = data[0] if isinstance(data, list) else data
        return collections.Counter((i["rule_code"], (i.get("location") or {}).get("job"), i["severity"]) for i in data["issues"])
    except Exception:
        return None


def job_ids(path):
    try:
        jobs = (yaml.safe_load(path.read_text()) or {}).get("jobs") or {}
        return set(jobs) if isinstance(jobs, dict) else set()
    except Exception:
        return set()


def units():
    rows = []
    for folder in sorted((ROOT / "ml" / "data" / "fixes").iterdir()):
        v = {t: folder / f"{t}.yml" for t in ("v0", "v1", "v2")}
        repo = "__".join(folder.name.split("__")[:2])
        churn = math.log1p(json.loads((folder / "meta.json").read_text())["commits"])  # how actively the file is edited
        for old, new in (("v0", "v1"), ("v1", "v2")):
            if not (v[old].exists() and v[new].exists()):
                continue
            a, b, jobs = findings(v[old]), findings(v[new]), job_ids(v[new])
            if a is None or b is None:
                continue
            total_a, n_jobs_old = sum(a.values()), len(job_ids(v[old]))
            for (code, job, sev), n_old in a.items():
                if job is not None and job not in jobs:
                    continue
                n_new = b.get((code, job, sev), 0)
                fixed = max(0, n_old - n_new)
                ctx = [math.log1p(total_a), math.log1p(n_jobs_old)]
                rows.extend([dict(repo=repo, code=code, sev=SEV[sev], y=1, ctx=ctx, churn=churn)] * fixed + [dict(repo=repo, code=code, sev=SEV[sev], y=0, ctx=ctx, churn=churn)] * min(n_old, n_new))
    return rows


def rate_table(rows):
    c = collections.defaultdict(lambda: [0, 0])
    for r in rows:
        c[r["code"]][0] += r["y"]
        c[r["code"]][1] += 1
    return {k: v[0] / v[1] for k, v in c.items()}


def main():
    rows = units()
    repos = sorted({r["repo"] for r in rows})
    print(f"{len(rows)} findings followed over ~90 days in {len(repos)} repositories", flush=True)
    codes = sorted({r["code"] for r in rows})
    per = {}
    rng = np.random.default_rng(0)
    idx = {c: i for i, c in enumerate(codes)}
    fixed = np.zeros((len(repos), len(codes)))
    total = np.zeros_like(fixed)
    ridx = {r: i for i, r in enumerate(repos)}
    for r in rows:
        fixed[ridx[r["repo"]], idx[r["code"]]] += r["y"]
        total[ridx[r["repo"]], idx[r["code"]]] += 1
    boots = []
    for _ in range(500):
        pick = rng.integers(0, len(repos), len(repos))
        f, t = fixed[pick].sum(0), total[pick].sum(0)
        boots.append(np.where(t > 0, f / np.maximum(t, 1), np.nan))
    boots = np.array(boots)
    for code, j in idx.items():
        n, k = int(total[:, j].sum()), int(fixed[:, j].sum())
        per[code] = dict(findings=n, fixed=k, repos=int((total[:, j] > 0).sum()), rate=k / n,
                         ci95_by_repo=[float(np.nanpercentile(boots[:, j], 2.5)), float(np.nanpercentile(boots[:, j], 97.5))])
    # held-out comparison: severity order vs per-rule fix-rate table vs logistic regression
    y = np.array([r["y"] for r in rows])
    g = np.array([r["repo"] for r in rows])
    sev = np.array([r["sev"] for r in rows], dtype=float)
    onehot = np.array([[int(r["code"] == c) for c in codes] for r in rows], dtype=float)
    X = np.hstack([onehot, np.eye(3)[[r["sev"] for r in rows]], np.array([r["ctx"] for r in rows])])
    X2 = np.hstack([X, np.array([[r['churn']] for r in rows])])  # the same plus how often the file is edited
    table_score, logit_score, churn_score = np.zeros(len(y)), np.zeros(len(y)), np.zeros(len(y))
    for tr, te in GroupKFold(5).split(X, y, g):
        t = rate_table([rows[i] for i in tr])
        table_score[te] = [t.get(rows[i]["code"], y[tr].mean()) for i in te]
        logit_score[te] = LogisticRegression(max_iter=2000, C=1.0).fit(X[tr], y[tr]).predict_proba(X[te])[:, 1]
        churn_score[te] = LogisticRegression(max_iter=2000, C=1.0).fit(X2[tr], y[tr]).predict_proba(X2[te])[:, 1]
    auc = dict(severity_order=float(roc_auc_score(y, sev)), rule_fix_rate_table=float(roc_auc_score(y, table_score)),
               logistic_regression=float(roc_auc_score(y, logit_score)), logistic_plus_file_activity=float(roc_auc_score(y, churn_score)))
    gain = auc["rule_fix_rate_table"] - auc["severity_order"]
    ship = bool(gain >= GATE)
    out = dict(findings=len(rows), repositories=len(repos), base_rate=float(y.mean()), per_rule=per, held_out_auc=auc,
               table_gain_over_severity=float(gain), ship=ship, gate=f"the per-rule fix-rate table must beat the severity order by at least {GATE} AUC on held-out repositories",
               caveats=["Fixed is not important: bots such as Dependabot and Renovate do many pinning fixes.",
                        "A rewrite can remove findings by accident; findings in jobs that no longer exist are excluded.",
                        "Public workflows of active repositories; windows of about 90 days; unchanged files count as not fixed."])
    (ROOT / "ml" / "results" / "fix_rates.json").write_text(json.dumps(out, indent=1))
    print(f"base rate fixed in ~90 days: {y.mean():.3f}")
    print(f"{'rule':8} {'findings':>8} {'repos':>5} {'fixed':>6} {'rate':>7}   95% interval (by repo)")
    for c, m in sorted(per.items(), key=lambda kv: -kv[1]["rate"]):
        if m["findings"] >= MIN_UNITS:
            print(f"{c:8} {m['findings']:8d} {m['repos']:5d} {m['fixed']:6d} {m['rate']:7.1%}   {m['ci95_by_repo'][0]:.1%} to {m['ci95_by_repo'][1]:.1%}")
    print("held-out AUC:", {k: round(v, 3) for k, v in auc.items()}, f"| table gain over severity {gain:+.3f}")
    if ship:
        table = {c: round(m["rate"], 4) for c, m in per.items() if m["findings"] >= MIN_UNITS and m["repos"] >= MIN_REPOS}
        (ROOT / "src" / "ml").mkdir(exist_ok=True)
        (ROOT / "src" / "ml" / "fix_rates.json").write_text(json.dumps(table, indent=1, sort_keys=True) + "\n")
        print(f"gate passed: wrote src/ml/fix_rates.json ({len(table)} rules)")
    else:
        print("gate NOT passed: written up as a negative result, nothing ships")


if __name__ == "__main__":
    main()
