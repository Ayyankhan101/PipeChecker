"""Which findings do people fix? Collect each sampled workflow file as it was ~180 and ~90 days before the corpus copy.

Item 5 of the ML roadmap. One API request per file lists the commits that touched it; the versions themselves come from
raw.githubusercontent.com, which does not count against the API limit. For each file the folder
ml/data/fixes/<owner>__<repo>__<file>/ gets v0.yml (about 180 days earlier), v1.yml (about 90 days earlier), v2.yml (the
corpus copy) and meta.json. A version is missing when the file did not exist yet. Nothing here is committed
(ml/data/ is gitignored) and no author, message or branch is read. Resumable; stops below STOP_AT requests left.

    python3 ml/fixes/collect.py [N]       N workflow files, default 1200
"""
import datetime
import json
import pathlib
import random
import shutil
import subprocess
import sys
import urllib.request
from concurrent.futures import ThreadPoolExecutor

ROOT = pathlib.Path(__file__).resolve().parents[2]
RAW = ROOT / "ml" / "data" / "raw"
OUT = ROOT / "ml" / "data" / "fixes"
STOP_AT = 1500


def gh(path):
    r = subprocess.run(["gh", "api", path], capture_output=True, text=True)
    return json.loads(r.stdout) if r.returncode == 0 and r.stdout else None


def remaining():
    d = gh("rate_limit")
    return d["resources"]["core"]["remaining"] if d else 0


def raw_text(owner, repo, sha, wf):
    url = f"https://raw.githubusercontent.com/{owner}/{repo}/{sha}/.github/workflows/{wf}"
    try:
        return urllib.request.urlopen(url, timeout=20).read().decode("utf-8")
    except Exception:
        return None


def sample():
    """The same shuffled order as ml/jobs/collect.py, so the two samples overlap."""
    files = sorted(p.name for p in RAW.glob("*.yml"))
    random.Random(0).shuffle(files)
    return files


def one(name):
    folder = OUT / name
    parts = name.split("__", 2)
    if (folder / "meta.json").exists() or len(parts) != 3:
        return
    owner, repo, wf = parts
    t2 = datetime.datetime.fromtimestamp((RAW / name).stat().st_mtime, datetime.timezone.utc)
    commits = gh(f"repos/{owner}/{repo}/commits?path=.github/workflows/{wf}&per_page=100") or []
    dated = [(datetime.datetime.fromisoformat(c["commit"]["committer"]["date"].replace("Z", "+00:00")), c["sha"]) for c in commits]
    folder.mkdir(parents=True, exist_ok=True)
    meta = dict(file=name, t2=t2.isoformat(), commits=len(dated), versions={})
    for tag, days in (("v0", 180), ("v1", 90)):
        cutoff = t2 - datetime.timedelta(days=days)
        sha = next((s for t, s in dated if t <= cutoff), None)  # newest first: the version in force at the cutoff
        text = raw_text(owner, repo, sha, wf) if sha else None
        if text is not None:
            (folder / f"{tag}.yml").write_text(text)
            meta["versions"][tag] = sha[:10]
    shutil.copy(RAW / name, folder / "v2.yml")
    meta["versions"]["v2"] = "corpus"
    (folder / "meta.json").write_text(json.dumps(meta))


def main():
    n = int(sys.argv[1]) if len(sys.argv) > 1 else 1200
    OUT.mkdir(parents=True, exist_ok=True)
    todo = [f for f in sample()[:n] if not (OUT / f / "meta.json").exists()]
    print(f"{len(todo)} files to fetch, {remaining()} requests left", flush=True)
    for i in range(0, len(todo), 50):
        if remaining() < STOP_AT:
            print("stopping: rate limit budget reached; run again later to resume", flush=True)
            return
        with ThreadPoolExecutor(6) as pool:
            list(pool.map(one, todo[i:i + 50]))
        print(f"{min(i + 50, len(todo))}/{len(todo)}", flush=True)


if __name__ == "__main__":
    main()
