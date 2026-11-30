#!/usr/bin/env python3
"""Build a browsable folder of the workflows the secret detector was trained and tested on.

Copies the scraped workflows (ml/data/raw, named owner__repo__file.yml) into a folder on your Mac, runs the real
PipeChecker on each one, and writes INDEX.json: per file the repository, which split it belongs to (train / val /
test, the same repository-level rule as ml/secrets/gen_data.py, so "test" files were never seen in training),
the number of jobs, the findings, and how many values the original rule and the learned detector flagged. It also
writes a double-click launcher that opens the dashboard on this folder.

The files are third-party public workflows kept on this computer only; they are not committed to the repository.

    cargo build --release
    python3 ml/dashboard/make_library.py [DEST]      (default: ~/Desktop/PipeChecker-training-workflows)
"""
import hashlib
import json
import shutil
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BIN = ROOT / "target" / "release" / "pipechecker"
RAW = ROOT / "ml" / "data" / "raw"
PORT = 7897


def repo_split(repo):
    # same rule as ml/secrets/gen_data.py
    h = int(hashlib.md5(f"secrets:{repo}".encode()).hexdigest(), 16) % 100
    return "train" if h < 70 else ("val" if h < 85 else "test")


def audit(content, name):
    req = urllib.request.Request(
        f"http://127.0.0.1:{PORT}/api/audit",
        data=json.dumps({"name": name, "content": content}).encode(),
        headers={"Content-Type": "application/json"},
    )
    try:
        with urllib.request.urlopen(req, timeout=30) as r:
            return json.load(r)
    except Exception:
        return None


def top(entries, key, n=12, reverse=True):
    return [e["file"] for e in sorted(entries, key=key, reverse=reverse)[:n]]


def main():
    dest = Path(sys.argv[1]).expanduser() if len(sys.argv) > 1 else Path.home() / "Desktop" / "PipeChecker-training-workflows"
    if not BIN.exists():
        sys.exit("build the binary first: cargo build --release")
    (dest / "workflows").mkdir(parents=True, exist_ok=True)
    server = subprocess.Popen(
        [str(BIN), "gui", "--no-open", "--port", str(PORT), "--dir", str(ROOT)],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL,
    )
    entries = []
    try:
        for _ in range(50):
            try:
                urllib.request.urlopen(f"http://127.0.0.1:{PORT}/api/health", timeout=1)
                break
            except OSError:
                time.sleep(0.1)
        files = sorted(RAW.glob("*.yml"))
        for i, f in enumerate(files):
            parts = f.name.split("__", 2)
            repo = "/".join(parts[:2])
            content = f.read_text(errors="replace")
            shutil.copyfile(f, dest / "workflows" / f.name)
            rep = audit(content, f.name)
            e = dict(file=f.name, repo=repo, name=parts[2] if len(parts) > 2 else f.name, split=repo_split(repo), readable=rep is not None)
            if rep:
                vals = rep["values"]
                e.update(
                    provider=rep["provider"],
                    jobs=len(rep["jobs"]),
                    errors=rep["counts"]["errors"],
                    warnings=rep["counts"]["warnings"],
                    values=len(vals),
                    old_alarms=sum(1 for v in vals if v["heuristic"] and v["place"] != "with"),
                    brain_alarms=sum(1 for v in vals if v["flagged"]),
                )
            entries.append(e)
            if (i + 1) % 500 == 0:
                print(i + 1, "of", len(files), flush=True)
    finally:
        server.terminate()

    ok = [e for e in entries if e["readable"]]
    picks = {
        "cried_wolf": top([e for e in ok if e["old_alarms"] > 0 and e["brain_alarms"] == 0], lambda e: (e["split"] == "test", e["old_alarms"])),
        "brain_alarms": top([e for e in ok if e["brain_alarms"] > 0], lambda e: (e["split"] == "test", e["brain_alarms"])),
        "never_seen": top([e for e in ok if e["split"] == "test" and e["jobs"] >= 3], lambda e: e["jobs"]),
        "tangled": top([e for e in ok if e["errors"] > 0], lambda e: (e["errors"], e["jobs"])),
        "big": top(ok, lambda e: e["jobs"]),
    }
    (dest / "INDEX.json").write_text(json.dumps({"count": len(entries), "picks": picks, "files": entries}, indent=1))
    launcher = dest / "Run dashboard.command"
    launcher.write_text(f'#!/bin/bash\ncd "$(dirname "$0")"\nexec "{BIN}" gui --library "$(pwd)"\n')
    launcher.chmod(0o755)
    (dest / "README.txt").write_text(
        "Workflows the PipeChecker secret detector was trained and tested on (public GitHub repositories, kept on this "
        "computer only).\n\nDouble-click 'Run dashboard.command' to open the dashboard with this folder as its library. "
        "Files marked TEST belong to repositories the brain never saw during training.\n\nworkflows/  the files\n"
        "INDEX.json  per file: split, jobs, findings, alarms of the old rule vs the brain\n"
    )
    print(f"{len(entries)} workflows ({len(ok)} readable) -> {dest}")
    by = {}
    for e in entries:
        by[e["split"]] = by.get(e["split"], 0) + 1
    print("splits:", by, "| picks:", {k: len(v) for k, v in picks.items()})


if __name__ == "__main__":
    main()
