"""Writes the workflow files that compare.py runs both programs on. The same seed gives the same bytes.

    python3 -I experimental/blood/gen_cases.py OUT_DIR

Only the Rust program says what is right, so nothing here records an expected answer.
"""

import itertools
import pathlib
import random
import shutil
import sys

SEED = 5
GENERATED = 600

# Names whose order is easy to get wrong, and names that YAML reads as something other than text.
NAMES = ["job-1", "job-10", "job-2", "Job", "_x", "JOB", "job_1", "a", "B", "b", "é", "z", "😀", "\ufffd", "1", "010", "true", "null"]
NOT_TEXT = {"1", "true", "null"}


def write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data if isinstance(data, bytes) else data.encode())


def quote(rng, name):
    """A need as it stands in the file. A name that is not text to YAML is left bare one time in four."""
    if name in NOT_TEXT and rng.random() < 0.75:
        return f'"{name}"'
    return rng.choice([name, name, f"'{name}'", f'"{name}"'])


def needs_block(rng, needs):
    if not needs:
        return rng.choice(["", "    needs: []\n"])
    items = [quote(rng, n) for n in needs]
    if len(items) == 1 and rng.random() < 0.5:
        return f"    needs: {items[0]}\n"
    if rng.random() < 0.5:
        return f"    needs: [{', '.join(items)}]\n"
    pad = rng.choice(["    ", "      "])
    return "    needs:\n" + "".join(f"{pad}- {i}\n" for i in items)


def workflow(rng, needs):
    """A workflow for `needs`, a dict of job to list of needs, with the jobs in a random order."""
    jobs = list(needs)
    rng.shuffle(jobs)
    text = "name: case\non: push\njobs:\n"
    for job in jobs:
        body = ["    runs-on: ubuntu-latest\n", "    steps:\n      - run: echo hi\n", needs_block(rng, needs[job])]
        rng.shuffle(body)
        text += f"  {job}:\n" + "".join(body)
    return text


def pick_names(rng, count):
    plain = [f"{rng.choice(['build', 'test', 'deploy', 'lint'])}-{i}" for i in range(count)]
    if rng.random() < 0.5:
        return rng.sample(NAMES, min(count, len(NAMES)))
    return plain


def no_cycle(rng, names):
    return {n: rng.sample(names[:i], rng.randint(0, min(i, 3))) for i, n in enumerate(names)}


def add_ring(needs, ring):
    for a, b in zip(ring, ring[1:] + ring[:1]):
        needs[a].append(b)


def generated(rng, kind):
    names = pick_names(rng, rng.randint(2, 14))
    if kind == "dense":
        return {n: [m for m in names if rng.random() < 0.35] for n in names}
    needs = no_cycle(rng, names)
    if kind == "ring":
        add_ring(needs, rng.sample(names, rng.randint(2, len(names))))
    elif kind == "rings":
        rest = rng.sample(names, len(names))
        # Nothing joins the rings, so every one is a message of its own.
        needs = {n: [] for n in names}
        while len(rest) >= 2:
            size = rng.randint(2, min(4, len(rest)))
            add_ring(needs, rest[:size])
            rest = rest[size:]
    elif kind == "self":
        for n in rng.sample(names, rng.randint(1, len(names))):
            needs[n].append(n)
    elif kind == "missing":
        for n in names:
            needs[n] += rng.sample(["gone", "nope", "job-3"], rng.randint(0, 2))
            needs[n] += needs[n][:1]
        if rng.random() < 0.5:
            add_ring(needs, rng.sample(names, 2))
    for n in names:
        rng.shuffle(needs[n])
    return needs


def jobs(body):
    return "on: push\njobs:\n" + body


def chain(*edges):
    return jobs("".join(f"  {a}:\n    needs: [{b}]\n" for a, b in edges))


# The cases in the tests of src/auditors/dag.rs.
DAG = {
    "missing-need": jobs("  build:\n    needs: nonexistent\n"),
    "two-jobs": jobs("  a:\n    needs: b\n  b:\n    needs: a\n"),
} | {
    f"order-{i}": chain(*order)
    for i, order in enumerate(itertools.permutations([("job-a", "job-b"), ("job-b", "job-c"), ("job-c", "job-a")]))
}

# Each is the one need of a job of that name, so the job needs itself if the need is read as text.
SCALARS = """1 -1 +7 0 -0 1.5 .5 1. 1e5 1E+5 -1.e-5 0x1F +0x1F -0x1F 0xff 0o7 +0o7 0b101 -0b1 true True TRUE false tRUE
yes no on off y null Null NULL nULL ~ .inf -.INF +.inf .iNF .nan .NaN +.nan 00 010 -010 +07 09 0.10 1e400 -1e400 1_000 0x 0xG
0b2 0o8 0X1F inf nan Infinity 1e e5 +-1 -+1 1.2.3 v1 12:30 2024-01-01 0x1_0 18446744073709551616
340282366920938463463374607431768211456 0xFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF 0x1FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF
-0x7FFFFFFFFFFFFFFFFFFFFFFFFFFFFFFF""".split()

CYCLE = "  a:\n    needs: b\n  b:\n    needs: a\n"

ODD = {
    # Needs in other YAML forms.
    "needs-single-quoted": jobs("  a:\n    needs: 'a'\n"),
    "needs-block-scalar": jobs("  a:\n    needs: |-\n      a\n"),
    "needs-block-scalar-newline": jobs("  a:\n    needs: |\n      a\n"),
    "needs-map": jobs("  a:\n    needs: {a: 1}\n"),
    "needs-empty": jobs("  a:\n    needs:\n"),
    "needs-nested-list": jobs("  a:\n    needs: [[a], a]\n"),
    "needs-alias-list": jobs("  a:\n    needs: &n [b, a]\n  b:\n    needs: *n\n"),
    "needs-alias-item": jobs("  a:\n    name: &n a\n    needs: [*n]\n"),
    "job-alias": jobs("  a: &j\n    needs: [b]\n  b: *j\n"),
    "merge-key": jobs("  a: &j\n    needs: [b]\n  b:\n    <<: *j\n"),
    "flow-list-bracket-deeper": jobs("  a:\n    needs: [\n      a\n      ]\n"),
    "flow-list-bracket-at-parent": jobs("  a:\n    needs: [\n      a\n    ]\n"),
    "flow-map-brace-at-parent": jobs("  a:\n    needs: a\n    env: {\n      A: 1\n    }\n"),
    "flow-list-trailing-comma": jobs("  a:\n    needs: [a, ]\n"),
    "flow-workflow": '{"on": "push", "jobs": {"a": {"needs": ["a"]}}}\n',
    "tag-str": jobs("  '1':\n    needs: [!!str 1]\n"),
    "tag-str-alone": jobs("  '1':\n    needs: !!str 1\n"),
    "tag-int": jobs("  '1':\n    needs: [!!int 1]\n"),
    "tag-custom-item": jobs("  a:\n    needs: [!x a]\n"),
    "tag-custom-alone": jobs("  a:\n    needs: !x a\n"),
    "tag-custom-list": jobs("  a:\n    needs: !x [a]\n"),
    "tag-custom-item-number": jobs("  '1':\n    needs: [!x 1]\n"),
    "tag-custom-item-quoted": jobs("  '1':\n    needs: [!x '1']\n"),
    "tag-custom-job": jobs("  a: !x\n    needs: a\n"),
    "tag-global-alone": jobs("  a:\n    needs: !<tag:example.com,2000:x> a\n"),
    "tag-global-list": jobs("  a:\n    needs: !<tag:example.com,2000:x> [a]\n"),
    "tag-handle": "%TAG !e! tag:example.com,2000:\n---\n" + jobs("  a:\n    needs: !e!x a\n"),
    "tag-binary": jobs("  YQ==:\n    needs: !!binary YQ==\n"),
    "tag-timestamp-item": jobs("  2001-12-14:\n    needs: [!!timestamp 2001-12-14]\n"),
    "tag-empty": jobs("  a:\n    needs: [! a]\n"),
    "tag-int-on-text": jobs("  a:\n    needs: !!int a\n"),
    "tag-bool-on-text": jobs("  a:\n    needs: [!!bool a]\n"),
    "tag-null-on-text": jobs("  a:\n    needs: !!null a\n"),
    "tag-str-on-list": jobs("  a:\n    needs: !!str [a]\n"),
    "tag-seq-on-text": jobs("  a:\n    needs: !!seq a\n"),
    "tag-on-jobs": "on: push\njobs: !x\n" + CYCLE,
    "tag-on-name": "name: !x a\n" + jobs(CYCLE),
    "tag-on-env": "env: !x {A: 1}\n" + jobs(CYCLE),
    "tag-on-the-file": "--- !x\n" + jobs(CYCLE),
    "tag-on-a-job-id": jobs("  !x a:\n    needs: a\n"),
    "tag-on-the-key": jobs("  a:\n    !x needs: a\n"),
    "need-starts-with-colon": jobs("  ':a':\n    needs: [:a]\n"),
    "need-ends-with-u2028": jobs("  a:\n    needs: a\u2028\n"),
    "need-ends-with-u0085": jobs("  a:\n    needs: a\u0085\n"),
    # Job ids.
    "id-number": jobs("  1:\n    needs: '1'\n"),
    "id-null": jobs("  ~:\n    needs: '~'\n"),
    "id-same-text": jobs("  1:\n    needs: '1'\n  '1': {}\n"),
    "id-same-text-cycle-last": jobs("  1: {}\n  '1':\n    needs: '1'\n"),
    "id-same-number": jobs("  1: {}\n  0x1:\n    needs: '0x1'\n"),
    "id-octal-pair": jobs("  8: {}\n  010:\n    needs: '010'\n"),
    "id-alias": jobs("  a:\n    name: &n b\n    needs: a\n  *n :\n    needs: b\n"),
    "id-vertical-tab": jobs('  "x\\vy":\n    needs: "x\\vy"\n'),
    "id-list": jobs("  ? [a]\n  : {}\n"),
    "id-quoted-escape": jobs('  "\\u0061":\n    needs: a\n'),
    # The file itself.
    "crlf": jobs(CYCLE).replace("\n", "\r\n"),
    "bom": b"\xef\xbb\xbf" + jobs(CYCLE).encode(),
    "bom-before-document-start": b"\xef\xbb\xbf---\n" + jobs(CYCLE).encode(),
    "no-final-newline": jobs(CYCLE).rstrip("\n"),
    "document-start": "---\n" + jobs(CYCLE),
    "document-end": jobs(CYCLE) + "...\n",
    "two-documents": jobs(CYCLE) + "---\n" + jobs(CYCLE),
    "directive": "%YAML 1.1\n---\n" + jobs(CYCLE),
    "tab-indent": "on: push\njobs:\n\ta:\n\t\tneeds: a\n",
    "tab-after-colon": "on:\tpush\njobs:\n  a:\n    needs:\ta\n",
    "comments": "# x\non: push # y\njobs: # z\n  a: # a\n    needs: a # b\n",
    "empty": "",
    "only-a-comment": "# nothing\n",
    "only-text": "text\n",
    "top-level-list": "- on\n- jobs\n",
    "not-utf8": b"on: push\njobs:\n  a:\n    name: \xff\n    needs: a\n",
    "control-character": b"on: push\njobs:\n  a:\n    name: \"\x01\"\n    needs: a\n",
    "unclosed-list": "on: [push\njobs:\n  a:\n    needs: a\n",
    "undefined-alias": jobs("  a:\n    needs: *gone\n"),
    "key-twice-in-a-step": jobs("  a:\n    needs: a\n    steps:\n      - run: x\n        run: y\n"),
    "needs-twice": jobs("  a:\n    needs: a\n    needs: a\n"),
    "job-twice": jobs("  a:\n    needs: a\n  a: {}\n"),
    "quoted-text-low-indent": jobs('  a:\n    needs: a\n    name: "one\n  two"\n'),
    "plain-text-two-lines": jobs("  a:\n    needs: a\n    name: one\n      two\n"),
    "depth-100": jobs("  a:\n    needs: a\n    x: " + "[" * 100 + "]" * 100 + "\n"),
    "depth-125": jobs("  a:\n    needs: a\n    x: " + "[" * 125 + "]" * 125 + "\n"),
    "depth-200": jobs("  a:\n    needs: a\n    x: " + "[" * 200 + "]" * 200 + "\n"),
    "alias-bomb": "x0: &x0 [a]\n"
    + "".join(f"x{i}: &x{i} [{', '.join([f'*x{i - 1}'] * 10)}]\n" for i in range(1, 6))
    + jobs(CYCLE),
    # Not longer: Rust needs 13 seconds for a ring of 800 jobs. The Blood tests have one of 3,000.
    "ring-300": chain(*((f"j{1000 + i}", f"j{1000 + (i + 1) % 300}") for i in range(300))),
    # The header.
    "no-on": "jobs:\n" + CYCLE,
    "on-null": "on:\njobs:\n" + CYCLE,
    "on-as-true": "true: push\njobs:\n" + CYCLE,
    "no-jobs": "on: push\n",
    "jobs-empty": "on: push\njobs:\n",
    "jobs-null": "on: push\njobs: ~\n",
    "jobs-empty-quotes": "on: push\njobs: ''\n",
    "jobs-list": "on: push\njobs: [a]\n",
    "jobs-text": "on: push\njobs: a\n",
    "jobs-alias": "x: &j\n" + CYCLE + "on: push\njobs: *j\n",
    "job-text": "on: push\njobs: {a: text, b: {needs: b}}\n",
    "name-with-u2029": "name: a\u2029b\n" + jobs(CYCLE),
    "top-level-list-key": "? [x]\n: 1\n" + jobs(CYCLE),
    "env-list-key": "env: {[x]: 1}\n" + jobs(CYCLE),
    "name-number": "name: 5\n" + jobs(CYCLE),
    "name-empty": "name:\n" + jobs(CYCLE),
    "name-list": "name: [x]\n" + jobs(CYCLE),
    "name-map": "name: {x: 1}\n" + jobs(CYCLE),
    "env-empty": "env:\n" + jobs(CYCLE),
    "env-list": "env: [x]\n" + jobs(CYCLE),
    "env-text": "env: x\n" + jobs(CYCLE),
    "env-empty-quotes": "env: ''\n" + jobs(CYCLE),
    "env-number-key": "env: {1: x}\n" + jobs(CYCLE),
}


def main():
    out = pathlib.Path(sys.argv[1])
    for name in ("dag", "generated", "scalars", "odd"):
        shutil.rmtree(out / name, ignore_errors=True)
    for name, text in DAG.items():
        write(out / "dag" / f"{name}.yml", text)
    for i, scalar in enumerate(SCALARS):
        write(out / "scalars" / f"{i:02}.yml", jobs(f"  '{scalar}':\n    needs: [{scalar}]\n"))
    for name, data in ODD.items():
        write(out / "odd" / f"{name}.yml", data)
    kinds = ["none", "ring", "rings", "self", "missing", "dense"]
    for i in range(GENERATED):
        rng = random.Random(f"{SEED}-{i}")
        kind = kinds[i % len(kinds)]
        needs = no_cycle(rng, pick_names(rng, rng.randint(2, 14))) if kind == "none" else generated(rng, kind)
        write(out / "generated" / f"{i:03}-{kind}.yml", workflow(rng, needs))


if __name__ == "__main__":
    main()
