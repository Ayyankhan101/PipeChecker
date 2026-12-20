"""Compare the Rust prediction paths, counting every abstention as wrong.

Build with `cargo build --release --example why_compare`. Use `--development` for the previously scored logs.
Run with `python3 -I ml/why/evaluate_hybrid.py` only after freezing the candidate and blind reference labels.
The command exits with status 1 if the hybrid falls below 70% accuracy.
"""

import argparse
import csv
import json
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from collect_hybrid_test import HOLDOUTS, SIZE, add_round_argument, previous_repositories  # noqa: E402
from data import gha, labels  # noqa: E402
from keywords import KINDS  # noqa: E402

MIN_ACCURACY_PERCENT = 70


def fresh(reference=None, *, round_number=1):
    source_dir = HOLDOUTS[round_number - 1]
    with (source_dir / "index.jsonl").open(encoding="utf-8") as source:
        records = [json.loads(row) for row in source]
    repositories = {row["repo"].casefold() for row in records}
    if len(records) != SIZE or len(repositories) != SIZE or repositories & previous_repositories(round_number):
        raise ValueError("expected the frozen sample of previously unused repositories")
    if len({row["file"] for row in records}) != SIZE or any(
        not row["id"].startswith(f"gha:{row['repo']}:") for row in records
    ):
        raise ValueError("invalid job identities in the frozen manifest")
    answers = []
    if round_number > 1 and reference is None:
        raise ValueError("later holdouts require a frozen reference keyed by job ID")
    sources = [reference] if reference is not None else [source_dir / name for name in ("labels_a.csv", "labels_b.csv")]
    for path in sources:
        with path.open(newline="", encoding="utf-8") as source:
            answers.extend(csv.DictReader(source))
    if [int(row["number"]) for row in answers] != list(range(1, SIZE + 1)):
        raise ValueError("fresh reference labels must cover each frozen row exactly once")
    if reference is not None and [row.get("id") for row in answers] != [row["id"] for row in records]:
        raise ValueError("alternate reference IDs must match the frozen manifest in order")
    return [source_dir / "test" / row["file"] for row in records], [row["kind"] for row in answers]


def predict(binary, paths):
    result = subprocess.run([binary.resolve()], input="".join(f"{path}\n" for path in paths), text=True,
                            capture_output=True, check=True, timeout=120)
    predictions = [json.loads(row) for row in result.stdout.splitlines()]
    if len(predictions) != len(paths) or any(len(row) != 4 for row in predictions):
        raise ValueError("unexpected number of Rust predictions")
    return list(zip(*predictions, strict=True))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    dataset = parser.add_mutually_exclusive_group()
    dataset.add_argument("--development", action="store_true")
    dataset.add_argument("--reference", type=Path, help="CSV with number, id and revised kind for each holdout job")
    add_round_argument(parser)
    parser.add_argument("--baseline-binary", type=Path, help="previous why_compare executable")
    args = parser.parse_args()
    if args.round_number > 1 and args.reference is None:
        parser.error("later holdouts require --reference")
    if args.development:
        known = labels()
        records = [row for row in gha("test") if row["id"] in known]
        paths, expected = [row["path"] for row in records], [known[row["id"]] for row in records]
    else:
        paths, expected = fresh(args.reference, round_number=args.round_number)
    n = len(paths)
    if not n or any(kind not in KINDS for kind in expected):
        raise ValueError("invalid reference labels")
    binary = HERE.parents[1] / "target" / "release" / "examples" / "why_compare"
    predictions = predict(binary, paths)
    if args.development:
        print("Previous GitHub set, now development")
    elif args.round_number == 4:
        print("Fourth GitHub holdout, blind reference labels")
    elif args.round_number == 3:
        print("Third GitHub holdout, blind reference labels")
    elif args.round_number == 2:
        print("Follow-up GitHub holdout, blind reference labels")
    elif args.reference is not None:
        print("Same GitHub holdout, revised reference labels")
    else:
        print("Fresh GitHub holdout, original blind AI labels")
    scores = []
    names = ["Rules only", "Linear", "Linear at hybrid threshold", "Hybrid"]
    if args.baseline_binary is not None:
        previous = predict(args.baseline_binary, paths)
        if previous[1:3] != predictions[1:3]:
            raise ValueError("linear controls differ between builds")
        names.insert(0, "Previous hybrid")
        predictions.insert(0, previous[-1])
    for name, actual in zip(names, predictions, strict=True):
        hits = [answer == truth for answer, truth in zip(actual, expected, strict=True)]
        scores.append(hits)
        print(f"{name}: {sum(hits)}/{n} correct ({sum(hits) / n:.1%}), {actual.count(None)} unsure")
    hybrid = scores[-1]
    for name, baseline in zip(names[:-1], scores[:-1], strict=True):
        improved = sum(h and not b for h, b in zip(hybrid, baseline, strict=True))
        regressed = sum(b and not h for h, b in zip(hybrid, baseline, strict=True))
        print(f"Hybrid vs {name}: fixes {improved} misses and loses {regressed} hits.")
    required = (MIN_ACCURACY_PERCENT * n + 99) // 100
    passed = sum(hybrid) >= required
    print(f"At least {MIN_ACCURACY_PERCENT}% ({required}/{n} required): {'PASS' if passed else 'FAIL'}")
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
