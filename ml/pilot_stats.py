"""Pilot: how much graph structure do real workflows have? Decides GNN fallback."""
import sys, pathlib, collections, yaml
import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt

raw = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "ml/data/raw")
jobs_n, edges_n, steps_n, bad = [], [], [], 0
for f in sorted(raw.glob("*.yml")) + sorted(raw.glob("*.yaml")):
    try:
        doc = yaml.safe_load(f.read_text())
        jobs = doc["jobs"]
        assert isinstance(jobs, dict)
    except Exception:
        bad += 1
        continue
    e = 0
    s = 0
    for j in jobs.values():
        if not isinstance(j, dict):
            continue
        needs = j.get("needs", [])
        e += 1 if isinstance(needs, str) else len(needs or [])
        s += len(j.get("steps", []) or [])
    jobs_n.append(len(jobs)); edges_n.append(e); steps_n.append(s)

n = len(jobs_n)
print(f"workflows parsed={n} unparsable={bad}")
print(f"jobs>=2: {sum(x>=2 for x in jobs_n)} ({100*sum(x>=2 for x in jobs_n)/n:.0f}%)")
print(f"edges>=1: {sum(x>=1 for x in edges_n)} ({100*sum(x>=1 for x in edges_n)/n:.0f}%)")
print(f"jobs>=2 and edges>=1 (fallback A): {sum(j>=2 and e>=1 for j,e in zip(jobs_n,edges_n))}")
print(f"median jobs={sorted(jobs_n)[n//2]} median steps={sorted(steps_n)[n//2]} total jobs={sum(jobs_n)} total steps={sum(steps_n)}")
fig, ax = plt.subplots(1, 3, figsize=(13, 3.5))
for a, d, t in zip(ax, (jobs_n, edges_n, steps_n), ("jobs / workflow", "needs edges / workflow", "steps / workflow")):
    a.hist(d, bins=range(0, min(max(d), 30) + 2)); a.set_title(t)
plt.tight_layout(); plt.savefig("ml/results/pilot_hist.png", dpi=120)
