"""Failed job logs from public GitHub repositories, through `gh api` (read-only). Run with python3 -I; resumable.

A repository lands in exactly one split, by the hash of its name. Logs stay in ml/data/why/gha/ (gitignored).
"""
import hashlib
import json
import os
import random
import re
import subprocess
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from data import GHA  # noqa: E402

QUOTA = {"test": 250, "train": 150, "unlabelled": 3000}
PER_REPO = {"test": 2, "train": 2, "unlabelled": 4}
MAX_BYTES = 10 * 1024 * 1024
SINCE = "2026-10-01"  # GitHub keeps job logs for about 90 days
LANGUAGES = ["Python", "JavaScript", "TypeScript", "Go", "Rust", "Java", "C++", "C#", "Ruby", "PHP", "Kotlin",
             "Swift", "C", "Scala", "Shell", "Dart", "Elixir"]
STARS = ["100..300", "300..1000", "1000..5000", ">5000"]
NAME = re.compile(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$")
# CI means a run started by a code change. Without this, most "failed jobs" are repository chores: PR title checks,
# labellers, CLA bots, project boards.
EVENTS = {"push", "pull_request", "merge_group"}
CHORE = re.compile(r"label|title|template|steward|auto.?merge|(?<![a-z])(cla|issues?)(?![a-z])", re.I)

calls = 0
WORKERS = 6
lock = threading.Lock()  # the index, the done list and the counts


def gh(path, raw=False):
    """One GET. None on 404, 410 (log expired) and the like; waits out the rate limit."""
    global calls
    calls += 1
    if calls % 200 == 0:
        wait_for_quota()
    for attempt in range(3):
        # gh withholds a response with colour codes unless told otherwise, which silently dropped coloured logs: most
        # test and build output. The bytes go to a file, never to a terminal.
        command = ["gh", "api", path] + (["--allow-escape-sequences"] if raw else [])
        p = subprocess.run(command, capture_output=True, timeout=300)
        if p.returncode == 0:
            return p.stdout if raw else json.loads(p.stdout)
        error = p.stderr.decode("utf-8", "replace").lower()
        if "rate limit" in error:
            wait_for_quota()
            time.sleep(60 * (attempt + 1))
            continue
        if "404" not in error and "410" not in error:  # expired logs are expected, anything else is not
            print("gh failed:", path.split("?")[0], error.strip()[:120], flush=True)
        return None
    return None


def wait_for_quota():
    p = subprocess.run(["gh", "api", "rate_limit"], capture_output=True, timeout=60)
    if p.returncode == 0:
        core = json.loads(p.stdout)["resources"]["core"]
        if core["remaining"] < 300:
            pause = max(core["reset"] - time.time(), 0) + 10
            print(f"rate limit: sleeping {pause:.0f} s", flush=True)
            time.sleep(pause)


def split_of(repo):
    n = int(hashlib.sha1(repo.lower().encode()).hexdigest(), 16) % 10
    return "test" if n < 2 else "train" if n == 2 else "unlabelled"


def repositories():
    path = os.path.join(GHA, "repositories.json")
    if os.path.exists(path):
        with open(path) as f:
            return json.load(f)
    found = []
    for stars in STARS:
        for language in LANGUAGES:
            q = f"language:{language.replace('+', '%2B').replace('#', '%23')}+stars:{stars}+pushed:>{SINCE}"
            page = gh(f"search/repositories?q={q.replace('>', '%3E')}&per_page=100&sort=updated")
            found += [i["full_name"] for i in (page or {}).get("items", []) if NAME.match(i["full_name"])]
            time.sleep(2.2)  # the search API allows 30 calls a minute
    found = sorted(set(found))
    random.Random(0).shuffle(found)
    with open(path, "w") as f:
        json.dump(found, f)
    return found


def failed_job(repo, run):
    jobs = gh(f"repos/{repo}/actions/runs/{run['id']}/jobs?per_page=100")
    for conclusion in ("timed_out", "failure"):
        for job in (jobs or {}).get("jobs", []):
            if job["conclusion"] == conclusion:
                return job
    return None


def is_ci(run):
    workflow = f"{run.get('name')} {str(run.get('path')).split('/')[-1]}"
    return run.get("event") in EVENTS and not CHORE.search(workflow)


def take(repo, split, wanted, index):
    """Up to `wanted` failed jobs of one repository, from different workflows."""
    runs = (gh(f"repos/{repo}/actions/runs?status=failure&per_page=50&created=%3E{SINCE}") or {}).get(
        "workflow_runs", [])
    if split == "train":
        timed = gh(f"repos/{repo}/actions/runs?status=timed_out&per_page=3&created=%3E{SINCE}")
        runs = (timed or {}).get("workflow_runs", []) + runs
    taken, workflows = 0, set()
    for run in runs:
        if taken >= wanted:
            break
        if not is_ci(run) or run["workflow_id"] in workflows:
            continue
        workflows.add(run["workflow_id"])
        job = failed_job(repo, run)
        if job is None:
            continue
        log = gh(f"repos/{repo}/actions/jobs/{job['id']}/logs", raw=True)
        if not log or len(log) > MAX_BYTES:
            continue
        name = f"{repo.replace('/', '__')}__{int(job['id'])}.log"
        with open(os.path.join(GHA, split, name), "wb") as f:
            f.write(log)
        with lock:
            index.write(json.dumps({"id": f"gha:{repo}:{job['id']}", "repo": repo, "split": split, "file": name,
                                    "conclusion": job["conclusion"], "run": run["id"]}) + "\n")
            index.flush()
        taken += 1
    return taken


def main():
    for split in QUOTA:
        os.makedirs(os.path.join(GHA, split), exist_ok=True)
    index_path, done_path = os.path.join(GHA, "index.jsonl"), os.path.join(GHA, "done.txt")
    have = {split: 0 for split in QUOTA}
    if os.path.exists(index_path):
        with open(index_path) as f:
            for line in f:
                have[json.loads(line)["split"]] += 1
    done = set()
    if os.path.exists(done_path):
        with open(done_path) as f:
            done = set(f.read().split())
    repos = repositories()
    print(len(repos), "repositories; have", have, flush=True)
    order = list(QUOTA)  # the test set first: it is the one everything waits for
    repos.sort(key=lambda r: order.index(split_of(r)))
    seen = 0
    with open(index_path, "a") as index, open(done_path, "a") as finished:
        def visit(repo):
            nonlocal seen
            split = split_of(repo)
            with lock:
                left = QUOTA[split] - have[split]
            if repo in done or left <= 0:
                return
            try:
                got = take(repo, split, min(PER_REPO[split], left), index)
            except (subprocess.TimeoutExpired, ValueError, KeyError) as error:
                print("skipped", repo, type(error).__name__, flush=True)
                got = 0
            with lock:
                have[split] += got
                finished.write(repo + "\n")
                finished.flush()
                seen += 1
                if seen % 100 == 0:
                    print(seen, "repositories seen;", have, flush=True)

        with ThreadPoolExecutor(WORKERS) as pool:
            list(pool.map(visit, repos))
    print("done", have)


if __name__ == "__main__":
    main()
