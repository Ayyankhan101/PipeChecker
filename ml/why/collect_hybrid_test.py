"""Collect one failed CI job per previously unused repository for the hybrid holdout.

Run with `python3 -I ml/why/collect_hybrid_test.py`. Keep the output under gitignored ml/data.
"""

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


def previous_repositories():
    previous = {"ayyankhan101/pipechecker"}
    for path in Path(GHA).glob("index*.jsonl"):
        with path.open(encoding="utf-8") as rows:
            previous.update(json.loads(row)["repo"].casefold() for row in rows)
    for path in Path(GHA).glob("done*.txt"):
        with path.open(encoding="utf-8") as rows:
            previous.update(row.strip().casefold() for row in rows)
    xml = Path(LOGCHUNKS) / "build-failure-reason"
    previous.update(path.stem.replace("@", "/").casefold() for path in xml.glob("*/*.xml"))
    return previous


def main():
    manifest = HOLDOUT / "index.jsonl"
    if manifest.exists():
        sys.exit(f"Holdout is already frozen at {manifest}")
    with (Path(GHA) / "repositories.json").open(encoding="utf-8") as source:
        previous = previous_repositories()
        candidates = [repo for repo in json.load(source) if repo.casefold() not in previous]

    (HOLDOUT / "test").mkdir(parents=True, exist_ok=True)
    collect_gha.GHA = str(HOLDOUT)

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
