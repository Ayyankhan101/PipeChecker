"""Collect one failed CI job per previously unused repository for the hybrid holdout.

Run with `python3 -I ml/why/collect_hybrid_test.py`. Keep the output under gitignored ml/data.
"""

import argparse
import csv
import io
import json
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import collect_gha  # noqa: E402
from data import GHA, LOGCHUNKS, ROOT  # noqa: E402

SIZE = 120
HOLDOUT = Path(ROOT) / "hybrid_test"
FOLLOWUP = Path(ROOT) / "hybrid_test_followup"


def previous_repositories(*, followup=False):
    previous = {"ayyankhan101/pipechecker"}
    for path in Path(GHA).glob("index*.jsonl"):
        with path.open(encoding="utf-8") as rows:
            previous.update(json.loads(row)["repo"].casefold() for row in rows)
    for path in Path(GHA).glob("done*.txt"):
        with path.open(encoding="utf-8") as rows:
            previous.update(row.strip().casefold() for row in rows)
    xml = Path(LOGCHUNKS) / "build-failure-reason"
    previous.update(path.stem.replace("@", "/").casefold() for path in xml.glob("*/*.xml"))
    if followup:
        indexed = HOLDOUT / "index.jsonl"
        if indexed.exists():
            with indexed.open(encoding="utf-8") as rows:
                previous.update(json.loads(row)["repo"].casefold() for row in rows)
        with Path(__file__).with_name("hybrid_reference_v2.csv").open(newline="", encoding="utf-8") as rows:
            previous.update(row["id"].split(":")[1].casefold() for row in csv.DictReader(rows))
    return previous


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--followup", action="store_true", help="exclude and preserve the original hybrid holdout")
    args = parser.parse_args()
    destination = FOLLOWUP if args.followup else HOLDOUT
    manifest = destination / "index.jsonl"
    if manifest.exists():
        sys.exit(f"Holdout is already frozen at {manifest}")
    with (Path(GHA) / "repositories.json").open(encoding="utf-8") as source:
        seen = previous_repositories(followup=args.followup)
        candidates = []
        for repo in json.load(source):
            key = repo.casefold()
            if key not in seen:
                candidates.append(repo)
                seen.add(key)

    (destination / "test").mkdir(parents=True, exist_ok=True)
    collect_gha.GHA = str(destination)

    def visit(repo):
        row = io.StringIO()
        collect_gha.take(repo, "test", 1, row)
        return row.getvalue()

    selected = []
    batch = 4 * collect_gha.WORKERS
    with ThreadPoolExecutor(collect_gha.WORKERS) as pool:
        for start in range(0, len(candidates), batch):
            selected.extend(row for row in pool.map(visit, candidates[start:start + batch]) if row)
            print(f"{min(len(selected), SIZE)}/{SIZE} fresh jobs collected", flush=True)
            if len(selected) >= SIZE:
                break
    if len(selected) < SIZE:
        sys.exit(f"Only {len(selected)} eligible jobs found")
    with manifest.open("x", encoding="utf-8") as out:
        out.writelines(selected[:SIZE])
    print(f"Froze {SIZE} jobs from {SIZE} previously unused repositories")


if __name__ == "__main__":
    main()
