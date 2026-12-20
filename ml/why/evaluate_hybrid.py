"""Compare the Rust prediction paths, counting every abstention as wrong.

Build with `cargo build --release --example why_compare`. Use `--development` for the previously scored logs.
Run with `python3 -I ml/why/evaluate_hybrid.py` only after freezing the candidate and blind reference labels.
"""

import argparse
import csv
import json
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from collect_hybrid_test import HOLDOUT, SIZE, previous_repositories  # noqa: E402
from data import gha, labels  # noqa: E402
from keywords import KINDS  # noqa: E402


def fresh():
    with (HOLDOUT / "index.jsonl").open(encoding="utf-8") as source:
        records = [json.loads(row) for row in source]
    repositories = {row["repo"].casefold() for row in records}
    if len(records) != SIZE or len(repositories) != SIZE or repositories & previous_repositories():
        raise ValueError("expected the frozen sample of previously unused repositories")
    answers = []
    for filename in ("labels_a.csv", "labels_b.csv"):
        with (HOLDOUT / filename).open(newline="", encoding="utf-8") as source:
            answers.extend(csv.DictReader(source))
    if [int(row["number"]) for row in answers] != list(range(1, SIZE + 1)):
        raise ValueError("fresh reference labels must cover each frozen row exactly once")
    return [HOLDOUT / "test" / row["file"] for row in records], [row["kind"] for row in answers]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--development", action="store_true")
    args = parser.parse_args()
    if args.development:
        known = labels()
        records = [row for row in gha("test") if row["id"] in known]
        paths, expected = [row["path"] for row in records], [known[row["id"]] for row in records]
    else:
        paths, expected = fresh()
    n = len(paths)
    if not n or any(kind not in KINDS for kind in expected):
        raise ValueError("invalid reference labels")
    binary = HERE.parents[1] / "target" / "release" / "examples" / "why_compare"
    result = subprocess.run([binary], input="".join(f"{path}\n" for path in paths), text=True,
                            capture_output=True, check=True, timeout=120)
    predictions = [json.loads(row) for row in result.stdout.splitlines()]
    if len(predictions) != n or any(len(row) != 4 for row in predictions):
        raise ValueError("unexpected number of Rust predictions")
    print("Previous GitHub set, now development" if args.development else "Fresh GitHub holdout, blind AI labels")
    scores = []
    names = ("Rules only", "Linear", "Linear at hybrid threshold", "Hybrid")
    for name, actual in zip(names, zip(*predictions, strict=True), strict=True):
        hits = [answer == truth for answer, truth in zip(actual, expected, strict=True)]
        scores.append(hits)
        print(f"{name}: {sum(hits)}/{n} correct ({sum(hits) / n:.1%}), {actual.count(None)} unsure")
    hybrid = scores[-1]
    for name, baseline in zip(names[1:3], scores[1:3], strict=True):
        improved = sum(h and not b for h, b in zip(hybrid, baseline, strict=True))
        regressed = sum(b and not h for h, b in zip(hybrid, baseline, strict=True))
        print(f"Hybrid vs {name}: fixes {improved} misses and loses {regressed} hits.")
    print(f"Strictly above 60%: {'PASS' if sum(hybrid) * 5 > n * 3 else 'FAIL'}")


if __name__ == "__main__":
    main()
