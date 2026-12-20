"""The same steps, in the same order, as src/why/clean.rs. tests/data/why_clean_golden.json pins the two."""
import re

ANSI = re.compile(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)")
CARET = re.compile(r"\^\[\[[0-9;?]*[A-Za-z]")  # gh run view --log-failed prints ESC as "^["
CONTROL = re.compile(r"[\x00-\x08\x0a-\x1f\x7f-\x9f]")
TRAVIS = re.compile(r"travis_(?:fold|time):[^ \t]+")
GH = re.compile(r"^[^\t]*\t[^\t]*\t(﻿?[0-9]{4}-[0-9]{2}-[0-9]{2}T)")
STAMP = re.compile(r"^﻿?(?:[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}(?:\.[0-9]+)?Z ?)?")
GROUP = re.compile(r"##\[(?:end)?group\]")


def clean(raw):
    """One entry per input line, so line numbers stay those of the file."""
    lines = raw.split("\n")
    if lines and lines[-1] == "":
        lines.pop()
    out = []
    for line in lines:
        line = line.rstrip("\r").split("\r")[-1]
        line = CONTROL.sub("", CARET.sub("", ANSI.sub("", line)))
        line = TRAVIS.sub("", line)
        line = GH.sub(r"\1", line, count=1)
        line = STAMP.sub("", line, count=1)
        out.append(GROUP.sub("", line))
    return out


def read(path):
    """A log file as Rust reads it: bytes, lossy UTF-8, carriage returns kept."""
    with open(path, "rb") as f:
        return f.read().decode("utf-8", "replace")
