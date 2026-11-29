"""Do configured job timeouts match how long workflows really run?

Uses single-job workflows with `timeout-minutes` (so workflow time is about job time) and at least 20 first-attempt
runs. First checks how a run that hits its limit is reported (conclusion and duration), because if timed-out runs are
dropped the observed durations can never exceed the limit.

    python3 ml/timeouts.py ml/data/v3.jsonl ml/data/runs.jsonl   ->  ml/results/timeouts.json
"""
import json
import pathlib
import sys

import numpy as np

sys.path.insert(0, str(pathlib.Path(__file__).parent))
import dataset

runs = {}
for line in open(sys.argv[2]):
    r = json.loads(line)
    if r["status"] == "ok":
        runs[r["file"]] = r["runs"]

rows = []
for g in dataset.load(sys.argv[1]):
    if len(g["nodes"]) != 1 or g["file"] not in runs:
        continue
    t = g["nodes"][0]["tokens"].get("#timeout-minutes")
    first = [r for r in runs[g["file"]] if r[2] == 1]
    if not t or len(first) < 20:
        continue
    limit = t * 60
    near = [r for r in first if 0.95 * limit <= r[3] <= 1.15 * limit]
    real = np.array([r[3] for r in first if r[3] >= 30 and r[0] in ("success", "failure")]) / 60
    rows.append(dict(file=pathlib.Path(g["file"]).name, timeout=float(t), runs=len(first),
                     near_limit=len(near), near_conclusions=sorted({r[0] for r in near}),
                     p95=float(np.percentile(real, 95)) if len(real) >= 10 else None,
                     median=float(np.median(real)) if len(real) >= 10 else None,
                     linter_flags_pc020=t > 60))

print(f"single-job workflows with a timeout and >=20 runs: {len(rows)}")
near = [r for r in rows if r["near_limit"] > 0]
print(f"workflows with runs ending at about the limit (0.95-1.15 x timeout): {len(near)}")
conc = {}
for r in near:
    for c in r["near_conclusions"]:
        conc[c] = conc.get(c, 0) + 1
print("  conclusions of those runs (workflows):", conc)
sized = [r for r in rows if r["p95"]]
ratio = np.array([r["timeout"] / r["p95"] for r in sized])
print(f"with p95 duration known: {len(sized)}")
for lab, m in (("timeout >= 10x p95 (very loose)", ratio >= 10), ("timeout 3-10x p95", (ratio >= 3) & (ratio < 10)),
               ("timeout 1-3x p95 (reasonable)", (ratio >= 1) & (ratio < 3)), ("timeout < p95 (cuts runs)", ratio < 1)):
    print(f"  {lab:34} {int(m.sum()):4d}  ({100 * m.mean():.0f}%)")
flag = np.array([r["linter_flags_pc020"] for r in sized])
print(f"linter PC020 (timeout > 60 min) fires on {int(flag.sum())}; of those, p95 under 10 min: "
      f"{int(sum(1 for r in sized if r['linter_flags_pc020'] and r['p95'] < 10))}")
loose_unflagged = sum(1 for r, x in zip(sized, ratio) if x >= 10 and not r["linter_flags_pc020"])
print(f"very loose timeouts (>=10x p95) that PC020 does NOT flag: {loose_unflagged}")
out = pathlib.Path(__file__).parent / "results" / "timeouts.json"
out.write_text(json.dumps(dict(workflows=len(rows), near_limit=len(near), near_conclusions=conc,
                               with_p95=len(sized), ratio_buckets={
                                   "very_loose_10x": int((ratio >= 10).sum()), "loose_3_10x": int(((ratio >= 3) & (ratio < 10)).sum()),
                                   "reasonable_1_3x": int(((ratio >= 1) & (ratio < 3)).sum()), "cuts_runs": int((ratio < 1).sum())},
                               pc020_fires=int(flag.sum()), very_loose_not_flagged=int(loose_unflagged)), indent=1))
