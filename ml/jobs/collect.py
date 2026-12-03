"""Real job durations: for sampled workflow files, the jobs of their most recent successful runs (GitHub API via `gh`).

Item 4 of the ML roadmap (can the config predict how long a job takes?). One request for the runs of a workflow plus
one per run for its jobs, so N files cost about N * (1 + RUNS) requests. Every answer is cached under ml/data/jobs/
(gitignored, never committed), so an interrupted run resumes. It stops when the token has fewer than STOP_AT requests
left, so your own `gh` use keeps working. Only facts about jobs are kept: name, outcome, start, end, runner labels.

    python3 ml/jobs/collect.py [N]        N workflow files, default 300 -> ml/data/jobs/<owner>__<repo>__<file>.json
"""
import json
import pathlib
import random
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

ROOT = pathlib.Path(__file__).resolve().parents[2]
RAW = ROOT / "ml" / "data" / "raw"
OUT = ROOT / "ml" / "data" / "jobs"
RUNS, STOP_AT = 3, 1500


def gh(path):
    r = subprocess.run(["gh", "api", path], capture_output=True, text=True)
    return json.loads(r.stdout) if r.returncode == 0 and r.stdout else None


def remaining():
    d = gh("rate_limit")
    return d["resources"]["core"]["remaining"] if d else 0


def sample():
    """The same shuffled order as ml/fixes/collect.py, so the two samples overlap."""
    files = sorted(p.name for p in RAW.glob("*.yml"))
    random.Random(0).shuffle(files)
    return files


def one(name):
    out = OUT / (name + ".json")
    parts = name.split("__", 2)
    if out.exists() or len(parts) != 3:
        return
    owner, repo, wf = parts
    runs = gh(f"repos/{owner}/{repo}/actions/workflows/{wf}/runs?status=success&per_page={RUNS}")
    rec = dict(file=name, runs=[])
    for run in (runs or {}).get("workflow_runs", []):
        jobs = (gh(f"repos/{owner}/{repo}/actions/runs/{run['id']}/jobs?per_page=100") or {}).get("jobs", [])
        rec["runs"].append(dict(id=run["id"], jobs=[
            {k: j.get(k) for k in ("name", "conclusion", "started_at", "completed_at", "labels")} for j in jobs]))
    out.write_text(json.dumps(rec))


def main():
    n = int(sys.argv[1]) if len(sys.argv) > 1 else 300
    OUT.mkdir(parents=True, exist_ok=True)
    todo = [f for f in sample()[:n] if not (OUT / (f + ".json")).exists()]
    print(f"{len(todo)} files to fetch, {remaining()} requests left", flush=True)
    for i in range(0, len(todo), 40):
        if remaining() < STOP_AT:
            print("stopping: rate limit budget reached; run again later to resume", flush=True)
            return
        with ThreadPoolExecutor(4) as pool:
            list(pool.map(one, todo[i:i + 40]))
        print(f"{min(i + 40, len(todo))}/{len(todo)}", flush=True)


if __name__ == "__main__":
    main()
