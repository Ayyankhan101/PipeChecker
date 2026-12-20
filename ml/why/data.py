"""The two log collections under ml/data/why/ (gitignored). Run with python3 -I."""
import csv
import glob
import json
import os
import random
import re
import sys
import xml.etree.ElementTree as ET

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from clean import clean, read  # noqa: E402

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "data", "why")
LOGCHUNKS = os.path.join(ROOT, "logchunks", "files", "LogChunks")
GHA = os.path.join(ROOT, "gha")


# XML cannot hold the escape byte, so the marked chunks keep colour codes without it.
CODES = re.compile(r"\[[0-9;]*[mK]")


def bare(line):
    return CODES.sub("", line).strip()


def chunk_lines(lines, chunk):
    """Indices of the cleaned log lines that hold the marked chunk; empty if it cannot be found."""
    want = [bare(x) for x in clean(chunk)]
    want = [x for x in want if x]
    if not want:
        return set()
    have = [(i, bare(x)) for i, x in enumerate(lines) if bare(x)]
    # The window of the chunk's length that holds most of it: single lines can differ (terminal codes, cut ends).
    exact, ends = set(want), (want[0], want[-1])  # the chunk may start or stop part way through a line
    hits = [x in exact or any(w in x for w in ends) or any(len(w) >= 12 and w in x for w in want) for _, x in have]
    best, start = 0, 0
    for i in range(max(len(have) - len(want) + 1, 1)):
        score = sum(hits[i:i + len(want)])
        if score > best:
            best, start = score, i
    if best == 0 or best < 0.6 * len(want):
        return set()
    return {i for (i, _), hit in zip(have[start:start + len(want)], hits[start:start + len(want)]) if hit}


def logchunks():
    records = []
    for xml in sorted(glob.glob(os.path.join(LOGCHUNKS, "build-failure-reason", "*", "*.xml"))):
        project = os.path.basename(xml)[:-4].replace("@", "/")
        for n, example in enumerate(ET.parse(xml).getroot()):
            path = os.path.join(LOGCHUNKS, "logs", example.findtext("Log"))
            chunk = example.findtext("Chunk") or ""
            records.append({
                "id": f"lc:{project}:{n}",
                "project": project,
                "path": path,
                "chunk": chunk,
                "chunk_lines": chunk_lines(clean(read(path)), chunk),
            })
    return records


def labels():
    with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "labels.csv"), encoding="utf-8") as f:
        return {r["id"]: r["kind"] for r in csv.DictReader(f)}


def lc_order(records):
    """LogChunks projects in a fixed random order; the first 16 are only ever tested on."""
    projects = sorted({r["project"] for r in records})
    random.Random(0).shuffle(projects)
    return projects


def gha(split=None):
    """Collected GitHub Actions job logs, optionally of one split."""
    records = []
    with open(os.path.join(GHA, "index.jsonl"), encoding="utf-8") as f:
        for line in f:
            r = json.loads(line)
            if split is None or r["split"] == split:
                r["project"] = r["repo"]
                r["path"] = os.path.join(GHA, r["split"], r["file"])
                records.append(r)
    return records


if __name__ == "__main__":
    lc = logchunks()
    print(len(lc), "logs,", len({r["project"] for r in lc}), "projects,",
          sum(not r["chunk_lines"] for r in lc), "chunks not matched to lines")
