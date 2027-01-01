"""Runs the Rust program and the Blood program on the same files and compares their PC005 messages.

    python3 -I experimental/blood/compare.py --rust RUST --blood BLOOD [--time ROUNDS] NAME=FOLDER ...

Rust is the judge. A file matches only if both give the same messages in the same order, and Blood exits 2 exactly when
Rust says it could not check the file (otherwise 1 with messages, 0 without). Rust's own exit code covers all its
checks, so it is not compared. Exits 1 if any file differs.
"""

import argparse
import collections
import json
import pathlib
import re
import subprocess
import sys
import time

TIMEOUT = 60


def run(command):
    """Exit code, stdout and stderr. The code is None after a timeout, and negative after a crash."""
    try:
        done = subprocess.run(command, capture_output=True, timeout=TIMEOUT)
    except subprocess.TimeoutExpired:
        return None, b"", b"timeout"
    return done.returncode, done.stdout, done.stderr


def ask_rust(binary, file):
    code, out, err = run([binary, "--format", "json-v2", "--config", "/dev/null", str(file)])
    try:
        report = json.loads(out)
    except ValueError:
        return "broken", [f"exit {code}: {err.decode(errors='replace')[:200]}"]
    if report["failed"]:
        return "cannot check", []
    if report["audited"] != 1:
        return "broken", ["Rust skipped the file"]
    issues = [i for f in report["files"] for i in f["issues"] if i["rule_code"] == "PC005"]
    return "checked", [i["message"] for i in issues]


def ask_blood(binary, file):
    code, out, err = run([binary, str(file)])
    try:
        # Not splitlines(): a job name can hold other characters that it takes for a line break.
        *messages, rest = out.decode().split("\n")
    except UnicodeDecodeError:
        return "broken", ["the output is not UTF-8"]
    if rest:
        return "broken", ["the output stops in the middle of a line"]
    if code == 2 and not messages:
        return "cannot check", []
    if code == (1 if messages else 0):
        return "checked", messages
    return "broken", [f"exit {code}: {err.decode(errors='replace')[:200]}"] + messages


def compare(rust, blood, files):
    """The files that differ, and how many of them Rust found a cycle in or could not check."""
    differ, seen = [], collections.Counter()
    for file in files:
        a, b = ask_rust(rust, file), ask_blood(blood, file)
        seen["with a cycle"] += bool(a[0] == "checked" and a[1])
        seen[a[0]] += 1
        # A program that broke never counts as a match, not even when both did.
        if a != b or a[0] == "broken":
            differ.append((file, a, b, run([blood, str(file)])[2].decode(errors="replace").strip()))
    return differ, seen


def mean_ms(command, files, rounds):
    start = time.perf_counter()
    for _ in range(rounds):
        for file in files:
            run([*command, str(file)])
    return (time.perf_counter() - start) * 1000 / (rounds * len(files))


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--rust", required=True)
    parser.add_argument("--blood", required=True)
    parser.add_argument("--time", type=int, default=0, metavar="ROUNDS")
    parser.add_argument("sets", nargs="+", metavar="NAME=FOLDER")
    args = parser.parse_args()

    bad = 0
    for item in args.sets:
        name, folder = item.split("=", 1)
        files = sorted(p for p in pathlib.Path(folder).resolve().iterdir() if p.suffix in (".yml", ".yaml"))
        if not files:
            sys.exit(f"{name}: no workflow in {folder}")
        silenced = [f.name for f in files if re.search(rb"#\s*pipechecker:\s*ignore", f.read_bytes())]
        if silenced:
            sys.exit(f"{name}: an ignore comment would silence Rust in {silenced}")

        if args.time:
            times = {
                "Rust": mean_ms([args.rust, "--format", "json-v2", "--config", "/dev/null"], files, args.time),
                "Blood": mean_ms([args.blood], files, args.time),
                "an empty program": mean_ms(["/usr/bin/true"], files, args.time),
            }
            print(f"{name}: {len(files)} files, {args.time} rounds: " + ", ".join(f"{k} {v:.1f} ms" for k, v in times.items()))
            continue

        differ, seen = compare(args.rust, args.blood, files)
        bad += len(differ)
        print(
            f"{name}: {len(files) - len(differ)} of {len(files)} match"
            f" (Rust: {seen['with a cycle']} with a cycle, {seen['cannot check']} it cannot check)"
        )
        for file, a, b, why in differ:
            print(f"  {file.name}\n    Rust:  {a[0]} {a[1]}\n    Blood: {b[0]} {b[1]} {why}")
        if name == "generated" and seen["with a cycle"] < 200:
            sys.exit("generated: too few files with a cycle to prove anything")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
