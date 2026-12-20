"""Text features of `pipechecker why`. src/why/model.rs must compute the same numbers.

ASCII-only case folding and digits, FNV-1a over UTF-8 bytes (as PC006 does).
"""
import functools
import math
import os
import re

import numpy as np

LOCATOR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "data", "why", "locator.npz")
LINE_BUCKETS = 8192
KIND_BUCKETS = 8192  # for words and pairs, and again for 3-grams
PICKED, CONTEXT, WIDTH = 10, 5, 200  # as in src/why/mod.rs

WORD = re.compile(r"[a-z0-9]+|[^\x00-\x7f]+")
LOWER = str.maketrans("ABCDEFGHIJKLMNOPQRSTUVWXYZ123456789", "abcdefghijklmnopqrstuvwxyz000000000")
ERROR = re.compile(r"error|err!|fail|fatal|exception|denied|timed out|not found", re.I | re.A)
# A package manager naming a package as it fetches or builds it; PROGRESS_LINE in src/why/mod.rs.
PROGRESS = re.compile(r"^\s*(?:downloaded|downloading|compiling|checking|fresh|documenting|installing|installed|updating|unpacking|locking|adding|removing|building|built)\s+[a-z0-9_.@/-]+(?:\s+v?[0-9][a-z0-9_.+-]*)?(?:\s+\([ -(*-~]*\))?\s*$", re.I | re.A)


@functools.lru_cache(maxsize=1 << 20)
def fnv(text):
    h = 0xcbf29ce484222325
    for byte in text.encode("utf-8"):
        h = ((h ^ byte) * 0x100000001b3) & 0xffffffffffffffff
    return h


def words(text):
    return WORD.findall(text.translate(LOWER))


def line_features(lines, i):
    """Sparse vector of line `i`: hashed words and word pairs of it and its neighbours, then two numbers."""
    found = set()
    for space, j in (("p", i - 1), ("l", i), ("n", i + 1)):
        if 0 <= j < len(lines):
            w = words(lines[j][:WIDTH])
            found.update(fnv(space + x) % LINE_BUCKETS for x in w)
            found.update(fnv(space + a + " " + b) % LINE_BUCKETS for a, b in zip(w, w[1:]))
    value = 1.0 / math.sqrt(len(found)) if found else 0.0
    out = {k: value for k in sorted(found)}
    out[LINE_BUCKETS] = (len(lines) - 1 - i) / len(lines)  # how far from the end
    out[LINE_BUCKETS + 1] = 1.0 if ERROR.search(lines[i][:WIDTH]) else 0.0
    return out


def kind_features(excerpt):
    """Sparse vector of an excerpt: hashed words, word pairs and character 3-grams, log counts, unit length."""
    text = excerpt.translate(LOWER)
    w = WORD.findall(text)
    counts = {}
    for k in [fnv(x) % KIND_BUCKETS for x in w] + [fnv(a + " " + b) % KIND_BUCKETS for a, b in zip(w, w[1:])] + [
            KIND_BUCKETS + fnv(text[i:i + 3]) % KIND_BUCKETS for i in range(len(text) - 2)]:
        counts[k] = counts.get(k, 0) + 1
    values = {k: math.log1p(counts[k]) for k in sorted(counts)}
    norm = math.sqrt(sum(v * v for v in values.values()))
    return {k: v / norm for k, v in values.items()}


def heuristic(lines):
    """The last lines that look like errors, else the last lines (locate_heuristic in Rust)."""
    full = [i for i, x in enumerate(lines) if x.strip()]
    return ([i for i in full if ERROR.search(lines[i]) and not PROGRESS.search(lines[i])] or full)[-PICKED:]


def window(lines, scores, size=PICKED):
    """The `size` consecutive non-blank lines with the highest score sum; the latest one on a tie."""
    full = [i for i, x in enumerate(lines) if x.strip()]
    if len(full) <= size:
        return full
    total = best = sum(scores[i] for i in full[:size])
    start = 0
    for s in range(1, len(full) - size + 1):
        total += scores[full[s + size - 1]] - scores[full[s - 1]]
        if total >= best:
            best, start = total, s
    return full[start:start + size]


def line_scores(lines, weights, bias):
    """Probability per line that it shows the failure; 0 for blank lines."""
    out = [0.0] * len(lines)
    for i, line in enumerate(lines):
        if line.strip():
            z = bias + sum(weights[k] * v for k, v in line_features(lines, i).items())
            out[i] = 1.0 / (1.0 + math.exp(-z)) if z > -700 else 0.0
    return out


_locator = None


def locate(lines):
    """The shipped choice: the model if it passed its gate, else the heuristic."""
    global _locator
    if _locator is None:
        with np.load(LOCATOR) as f:
            _locator = (f["weights"].tolist(), float(f["bias"]), bool(f["passed"]))
    weights, bias, passed = _locator
    return window(lines, line_scores(lines, weights, bias)) if passed else heuristic(lines)


def excerpt(lines):
    """What every classifier reads: the located lines with context, each cut to WIDTH."""
    wanted = {j for i in locate(lines) for j in range(max(i - CONTEXT, 0), min(i + CONTEXT + 1, len(lines)))}
    return "\n".join(lines[j][:WIDTH] for j in sorted(wanted))
