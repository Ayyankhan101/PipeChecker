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
HOLDOUTS = tuple(Path(ROOT) / name for name in (
    "hybrid_test", "hybrid_test_followup", "hybrid_test_third", "hybrid_test_fourth",
))
REFERENCES = ("hybrid_reference_v2.csv", "hybrid_followup_reference.csv", "hybrid_third_reference.csv")


def add_round_argument(parser):
    rounds = parser.add_mutually_exclusive_group()
    rounds.add_argument("--followup", dest="round_number", action="store_const", const=2,
                        help="use the second holdout")
    rounds.add_argument("--third", dest="round_number", action="store_const", const=3,
                        help="use the third holdout")
    rounds.add_argument("--fourth", dest="round_number", action="store_const", const=4,
                        help="use the fourth holdout")
    parser.set_defaults(round_number=1)


def previous_repositories(round_number=1):
    previous = {"ayyankhan101/pipechecker"}
    for path in Path(GHA).glob("index*.jsonl"):
        with path.open(encoding="utf-8") as rows:
            previous.update(json.loads(row)["repo"].casefold() for row in rows)
    for path in Path(GHA).glob("done*.txt"):
        with path.open(encoding="utf-8") as rows:
            previous.update(row.strip().casefold() for row in rows)
    xml = Path(LOGCHUNKS) / "build-failure-reason"
    previous.update(path.stem.replace("@", "/").casefold() for path in xml.glob("*/*.xml"))
    for holdout, reference in zip(HOLDOUTS[:round_number - 1], REFERENCES):
        indexed = holdout / "index.jsonl"
        if indexed.exists():
            with indexed.open(encoding="utf-8") as rows:
                previous.update(json.loads(row)["repo"].casefold() for row in rows)
        with Path(__file__).with_name(reference).open(newline="", encoding="utf-8") as rows:
            previous.update(row["id"].split(":")[1].casefold() for row in csv.DictReader(rows))
        if round_number >= 4:
            # Earlier collectors downloaded more jobs than the manifest kept.
            for path in (holdout / "test").glob("*.log"):
                repo, separator, job = path.stem.rpartition("__")
                if separator and job.isdigit():
                    previous.add(repo.replace("__", "/", 1).casefold())
    return previous


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    add_round_argument(parser)
    args = parser.parse_args()
    destination = HOLDOUTS[args.round_number - 1]
    manifest = destination / "index.jsonl"
    if manifest.exists():
        sys.exit(f"Holdout is already frozen at {manifest}")
    with (Path(GHA) / "repositories.json").open(encoding="utf-8") as source:
        seen = previous_repositories(args.round_number)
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
