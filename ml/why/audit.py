"""Your blind check of the AI-made labels. python3 -I ml/why/audit.py sheet|kappa

sheet writes 100 random labelled logs without their labels; fill the kind column of answers.csv; kappa compares.
"""
import csv
import os
import random
import sys

from sklearn.metrics import cohen_kappa_score

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from batches import CODES, excerpt  # noqa: E402
from data import ROOT, gha, labels, logchunks  # noqa: E402

DIR = os.path.join(ROOT, "audit")
SHEET, ANSWERS = os.path.join(DIR, "sheet.md"), os.path.join(DIR, "answers.csv")
AI_ANSWERS = os.path.join(DIR, "ai_answers.csv")
BAR = 0.7
RUBRIC = """# Why did each build fail?

Write one code per number in `answers.csv`. When two fit, the one higher in this list wins.

- `m` timeout: a time limit, or the job was killed for memory or disk. A test that hit its time limit is timeout.
- `n` network: connection, DNS, TLS, HTTP 5xx or rate-limit failure talking to a remote machine.
- `p` permission: 401/403, a missing token or secret, or a file or action the job may not use.
- `d` dependency: a package could not be found, resolved, verified or installed, and the registry did answer.
- `b` build: the project's own code did not compile or type-check.
- `t` test: a test ran and failed.
- `l` lint: a linter, formatter or style check failed.
- `o` other: anything else, or the log does not say.

How the common cases go:

- A check of the PR title, commit messages or PR description: `l`.
- A CLA, a required label, an approval, or "another check failed": `o`.
- A registry answering 401: `p`. Answering 429 or 5xx: `n`.
- A language or runtime version that is not available: `d`.

Open the full log when the excerpt is not enough.
"""


def answers(path=None):
    with open(path or ANSWERS, newline="") as f:
        return list(csv.DictReader(f))


def sheet():
    if os.path.exists(ANSWERS) and any(r["kind"].strip() for r in answers()):
        sys.exit(f"{ANSWERS} already has answers; move it away first")
    records = {r["id"]: r for r in logchunks() + gha()}
    # Half from the main test set, half from everything else, so that both are checked.
    known = sorted(i for i in labels() if i in records)
    main_set = [i for i in known if records[i].get("split") == "test"]
    rng = random.Random(0)
    ids = rng.sample(main_set, 50) + rng.sample([i for i in known if i not in set(main_set)], 50)
    rng.shuffle(ids)
    os.makedirs(DIR, exist_ok=True)
    with open(SHEET, "w", encoding="utf-8") as f:
        f.write(RUBRIC)
        for n, i in enumerate(ids, 1):
            f.write(f"\n## {n}\n\nFull log: `{os.path.abspath(records[i]['path'])}`\n\n"
                    f"~~~~\n{excerpt(records[i])}\n~~~~\n")
    with open(ANSWERS, "w", newline="") as f:
        out = csv.writer(f, lineterminator="\n")
        out.writerow(["number", "id", "kind"])
        out.writerows((n, i, "") for n, i in enumerate(ids, 1))
    print(os.path.abspath(SHEET))
    print(os.path.abspath(ANSWERS))


def kappa(only=None, *, path=None):
    """(agreement, Cohen's kappa, [(number, yours, Claude's)] where they differ), over the ids in `only`."""
    claude, given = labels(), [r for r in answers(path) if only is None or r["id"] in only]
    yours = []
    for r in given:
        k = r["kind"].strip().lower()
        k = CODES.get(k, k)
        if k not in CODES.values():
            sys.exit(f"{os.path.basename(path or ANSWERS)} number {r['number']}: "
                     f"{r['kind']!r} is not one of {' '.join(CODES)}")
        yours.append(k)
    theirs = [claude[r["id"]] for r in given]
    differ = [(r["number"], a, b) for r, a, b in zip(given, yours, theirs) if a != b]
    return 1 - len(differ) / len(given), cohen_kappa_score(yours, theirs), differ


def main():
    if sys.argv[1] == "sheet":
        sheet()
        return
    agreement, k, differ = kappa()
    print(f"agreement {agreement:.0%}, Cohen's kappa {k:.2f} ({'passes' if k >= BAR else 'below'} {BAR})")
    main_agreement, main_k, _ = kappa({r["id"] for r in gha("test")})
    print(f"of which the GitHub test logs: agreement {main_agreement:.0%}, kappa {main_k:.2f} (the gate is on all 100)")
    for number, a, b in differ:
        print(f"  {number}: you {a}, Claude {b}")


if __name__ == "__main__":
    main()
