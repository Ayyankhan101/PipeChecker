"""Collect recent workflow run history for the workflows we already have, from the GitHub API (via `gh`).

For each workflow file keep up to 100 completed runs from the last 60 days. Only facts about the run are kept;
no actor, commit author, commit message or branch name is read into the output.

    python3 ml/collect_runs.py ml/data/v3.jsonl   ->  ml/data/runs.jsonl  (resumes if interrupted)

Each output line: {"file", "status": "ok"|"missing"|"error", "runs": [[conclusion, event, attempt, duration_s, created_at], ...]}

Pass --timing to write timing-runs.jsonl separately, appending run ID and updated_at
(a completion proxy for completed runs) to each row.
"""
import argparse
import datetime
import json
import pathlib
import subprocess
import threading
from concurrent.futures import ThreadPoolExecutor
from functools import partial

DAYS = 60
OUT = pathlib.Path(__file__).parent / "data" / "runs.jsonl"
lock = threading.Lock()


def parse_file(f):
    """data/raw filenames are owner__repo__workflow.yml. Returns None when ambiguous."""
    name = pathlib.Path(f).name
    parts = name.split("__", 2)
    return tuple(parts) if len(parts) == 3 else None


def ts(s):
    return datetime.datetime.fromisoformat(s.replace("Z", "+00:00"))


def fetch(file, timing=False):
    parsed = parse_file(file)
    if not parsed:
        return {"file": file, "status": "error", "runs": []}
    owner, repo, wf = parsed
    since = (datetime.datetime.now(datetime.timezone.utc) - datetime.timedelta(days=DAYS)).strftime("%Y-%m-%d")
    cmd = ["gh", "api", f"repos/{owner}/{repo}/actions/workflows/{wf}/runs", "-X", "GET",
           "-f", "per_page=100", "-f", "status=completed", "-f", f"created=>={since}",
           "--jq", '.workflow_runs[] | [.conclusion, .event, .run_attempt, .run_started_at, .updated_at, .created_at, .id] | @json']
    res = subprocess.run(cmd, capture_output=True, text=True, check=False)
    if res.returncode != 0:
        status = "missing" if "404" in res.stderr else "error"
        return {"file": file, "status": status, "runs": []}
    runs = []
    for line in res.stdout.splitlines():
        conclusion, event, attempt, started, updated, created, run_id = json.loads(line)
        if not started or not updated:
            continue
        row = [conclusion, event, attempt, int((ts(updated) - ts(started)).total_seconds()), created]
        runs.append(row + [run_id, updated] if timing else row)
    return {"file": file, "status": "ok", "runs": runs}


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("graphs")
    parser.add_argument("--timing", action="store_true")
    args = parser.parse_args()
    output = OUT.with_name("timing-runs.jsonl") if args.timing else OUT
    with open(args.graphs) as graphs:
        files = [json.loads(line)["file"] for line in graphs]
    done = set()
    if output.exists():
        with output.open() as cache:
            done = {json.loads(line)["file"] for line in cache}
    todo = [f for f in files if f not in done]
    print(f"{len(files)} files, {len(done)} already collected, {len(todo)} to go", flush=True)
    n = 0
    with ThreadPoolExecutor(4) as pool, open(output, "a") as out:
        for rec in pool.map(partial(fetch, timing=args.timing), todo):
            with lock:
                out.write(json.dumps(rec) + "\n"); out.flush()
            n += 1
            if n % 200 == 0:
                print(n, "done", flush=True)


if __name__ == "__main__":
    main()
