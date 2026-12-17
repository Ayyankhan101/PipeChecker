"""Numbered excerpts to label, and the labels file. Run with python3 -I.

  batches.py make lc|gha        write batches of 50 (GitHub: 25) for logs not yet in a batch
  batches.py label 3 "1t 2b …"  record batch 3; every number must be given once

Codes: m timeout, n network, p permission, d dependency, b build, t test, l lint, o other.
"""
import csv
import glob
import json
import re
import os
import random
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from clean import clean, read  # noqa: E402
from data import ROOT, bare, gha, logchunks  # noqa: E402

BATCHES = os.path.join(ROOT, "batches")
LABELS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "labels.csv")
CODES = {"m": "timeout", "n": "network", "p": "permission", "d": "dependency", "b": "build", "t": "test",
         "l": "lint", "o": "other"}
SIZE = 50  # LogChunks; GitHub excerpts are longer, so half as many


def cut(lines, limit):
    text = "\n".join(x[:200] for x in lines if x.strip())
    if len(text) <= limit:
        return text
    return text[:limit // 2] + "\n…\n" + text[-limit // 2:]


# Runner clean-up, left out of the batches Claude reads. The excerpt itself, which is scored and audited, keeps it.
NOISE = re.compile(r"git config|git submodule|includeif|extraheader|sshCommand|safe\.directory|git-credentials|"
                   r"Removing (SSH|HTTP|includeIf|credentials)|Temporarily overriding HOME|^git version|"
                   r"Post job cleanup|Cleaning up orphan|Node\.js 20 is deprecated|DEP0|punycode|trace-deprecation|"
                   r"^\s*'x-[a-z-]+':|^\[command\]/usr/bin/git ", re.I)


def excerpt(record):
    """The labelling excerpt: the marked chunk for LogChunks; around the first error and the tail for GitHub."""
    if "chunk" in record:
        return "\n".join(bare(x) for x in clean(record["chunk"]) if bare(x))[:600]
    lines = clean(read(record["path"]))
    first = next((i for i, x in enumerate(lines) if "##[error]" in x), None)
    wanted = set(range(max(len(lines) - 25, 0), len(lines)))
    if first is not None:
        wanted |= set(range(max(first - 10, 0), min(first + 11, len(lines))))
    return cut([lines[i] for i in sorted(wanted)], 2000)


def numbers():
    return sorted(int(os.path.basename(p)[:3]) for p in glob.glob(os.path.join(BATCHES, "*.json")))


def make(source):
    os.makedirs(BATCHES, exist_ok=True)
    done = set()
    for n in numbers():
        with open(os.path.join(BATCHES, f"{n:03}.json")) as f:
            done |= set(json.load(f))
    if source == "lc":
        records = logchunks()
    else:
        records = [r for r in gha() if r["split"] != "unlabelled"]
    records = [r for r in records if r["id"] not in done]
    random.Random(len(done)).shuffle(records)
    n = max(numbers(), default=0)
    size = SIZE if source == "lc" else SIZE // 2
    for start in range(0, len(records), size):
        n += 1
        group = records[start:start + size]
        with open(os.path.join(BATCHES, f"{n:03}.json"), "w") as f:
            json.dump([r["id"] for r in group], f)
        with open(os.path.join(BATCHES, f"{n:03}.md"), "w", encoding="utf-8") as f:
            for i, r in enumerate(group, 1):
                text = excerpt(r)
                if "chunk" not in r:
                    text = "\n".join(x for x in text.split("\n") if not NOISE.search(x))
                f.write(f"=== {i}\n{text}\n")
    print(len(records), "excerpts; batches up to", n)


def label(number, answers):
    with open(os.path.join(BATCHES, f"{number:03}.json")) as f:
        ids = json.load(f)
    given = {}
    for token in answers.split():
        index, code = int(token[:-1]), token[-1]
        assert index not in given, f"{index} given twice"
        given[index] = CODES[code]
    assert sorted(given) == list(range(1, len(ids) + 1)), "every number once"
    labels = {}
    if os.path.exists(LABELS):
        with open(LABELS, newline="") as f:
            labels = {r["id"]: r["kind"] for r in csv.DictReader(f)}
    labels.update({ids[i - 1]: kind for i, kind in given.items()})
    with open(LABELS, "w", newline="") as f:
        out = csv.writer(f, lineterminator="\n")
        out.writerow(["id", "kind"])
        out.writerows(sorted(labels.items()))
    print(len(labels), "labelled")


if __name__ == "__main__":
    if sys.argv[1] == "make":
        make(sys.argv[2])
    else:
        label(int(sys.argv[2]), sys.argv[3])
