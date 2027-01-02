# Blood experiment: PC005 in a second language

**Result (2027-01-01).** PC005 (circular `needs`) can be written in [Blood](https://github.com/anomalyco/blood) 0.0.30.
The Blood program gives the same messages as the Rust program on all 641 cases we set out to compare. We then looked for
differences and found them:

- **Real workflows:** 3,369 of 3,413 match. Blood's own `yaml` package refuses 43 files that PipeChecker reads, all for one
  reason. They come from 4 of 230 projects, 39 of them from `ggml-org/llama.cpp`. PipeChecker refuses 1 that Blood reads.
- **Unusual YAML that we wrote:** 160 of 178 match. In 3 of the other 18, both programs read the file and disagree.

**Recommendation: stop here for now.** The reasons are at the end.

This is an experiment. Nothing here is in the released program: PipeChecker is still built with Rust, and the crate
excludes this folder.

## What it does not mean

- **Not that PipeChecker can be ported.** This is one check of 33 for one CI system, without config, line numbers,
  fixes, other output formats, the secret detector or the dashboard. PipeChecker's `src` has 27,986 lines.
- **Not that Blood is faster or smaller.** The Rust program runs every check and contains everything else too.
- **Not that the check is proved right.** Rust is the judge here, so a mistake that both programs share stays unseen.

## Numbers

One run on one machine (Apple M1 Pro, macOS 27.2.1), PipeChecker 0.7.9 at `2fa1fa7`, Blood 0.0.30 (`#76630ce8`).

| Cases | Match | Rust finds a cycle in | Rust refuses |
|---|---|---|---|
| The tests of `src/auditors/dag.rs` | 8 of 8 | 7 | 0 |
| `tests/fixtures/github` | 10 of 10 | 1 | 0 |
| Blood's own workflows (`6d8c266`) | 23 of 23 | 0 | 0 |
| Generated, seed 5 | 600 of 600 | 445 | 0 |
| **The comparison we set out to do** | **641 of 641** | 453 | 0 |
| Extra: one unquoted value as a need | 69 of 72 | 35 | 3 |
| Extra: odd YAML | 91 of 106 | 57 | 38 |
| Extra: real workflows (`ml/data/raw`, not in the repository) | 3,369 of 3,413 | 0 | 1 |

A match means the same messages in the same order, and exit code 2 from Blood exactly when Rust refuses the file. A
stand-in program that prints nothing fails 445 of the 600 generated files, so the comparison can fail. The real
workflows, Blood's included, hold no cycle: they only test that both programs can read a file.

| | Rust, every check | Blood, PC005 only |
|---|---|---|
| Clean build, packages already downloaded | 48.3 s (one run) | 1.6 s (mean of 3) |
| Program size | 9,342,864 bytes | 384,578 bytes |
| Time for one fixture file | 11.2 ms | 3.6 ms |
| Time for one of Blood's workflows | 16.6 ms | 3.4 ms |
| Code for this check, without tests, comments and blank lines | 102 lines (`dag.rs`) | 212 lines |

- None of these is like for like. The Rust binary contains every check, so it is larger and does more work per file, and
  its build compiles all of PipeChecker and its libraries. Blood compiles 212 lines and two packages.
- The times are the mean of 10 rounds and include starting the program. An empty program takes 2.2 ms.
- The 212 include reading the YAML, which Rust does in `src/parsers/github.rs`;
  the 102 include CircleCI. The Blood tests have another 180 lines.
- `blood test` passes 19 of 19, `blood check` and `blood lint` report nothing, and `cargo test` passes all 1,115 tests.

## Every mismatch

62 files differ: 44 real ones and 18 of our own. Where both programs report a cycle, it is always the same one.

**Blood refuses a file that Rust reads (47).** Its `yaml` package wants every line of a `[...]` list, a `{...}` mapping or
a quoted text to be indented deeper than its key (46 files). That may be right by the letter of YAML 1.2, but real
projects write lists this way. The smallest example ends with `line 6, column 5: flow continuation line not indented
enough`:

```yaml
on: push
jobs:
  a:
    needs: [
      b
    ]
```

43 of these are real files: 39 from `ggml-org/llama.cpp`, 2 from `grafana/grafana`, and 1 each from
`ggml-org/whisper.cpp` and `react/react`. The strict rule looks deliberate: the package follows YAML 1.2.2 and has no
option to relax it. The last of the 47 is a list nested 125 levels deep, just over the package's default limit, which can
be raised.

**Rust refuses a file that Blood reads (12).** Most of these are limits of PipeChecker, not of Blood:

- A byte order mark right before the first key or before `---` (1 real file, from `jellyfin/jellyfin`, and 2 of ours).
  Before a key the error is `deserializing from YAML containing more than one document is not supported`.
- A whole number too large for 64 bits but not for 128 (3 of ours).
- A YAML tag that does not fit its value, such as `needs: !!int a` (3 of ours). Here Rust is right to refuse.
- One each: aliases that repeat 100,000 times, the character U+2029 in a name, and `needs: [:a]`.

**Both read the file but disagree (3, all ours).** A need followed by the character U+0085 or U+2028, which only Rust's
YAML library takes for a line break, and a tag on the key itself (`!x needs: a`), which hides the key from Rust.

Other differences were mistakes in our program and are fixed: how it read tags such as `!x` and `!!binary`, and keys that
are lists. A review found most of them after the 641 cases already matched, so those cases alone did not prove much about
unusual YAML.

One case was made smaller: a ring of 3,000 jobs ran into the limit of 60 seconds in Rust, so the compared ring has 300.
The Blood tests check the one of 3,000. Rust needs 10 to 14 s for a ring of 800 and 5 to 7 s for a plain chain of 800.
The time goes to `needed_jobs` in `src/auditors/expressions.rs` (PC033), not to PC005.

## Problems with Blood

- The `yaml` package, as above. We could not work around it without changing the file before it is read.
- `needs: [010]` is text to PipeChecker and a number to Blood, and `0b101` is the other way round. About 60 lines of the
  program only repeat the rules of Rust's YAML library.
- There is no formatter yet.
- Blood is pre-alpha and about three weeks old, so its syntax may still change. We guessed three things wrong (range
  patterns, `[x]` being a fixed-size array, matching an enum of errors). The compiler explained each one clearly.
- We met no compiler bug.

## Part A: PipeChecker on Blood's workflows

`pipechecker --all` on 23 workflows: no crash, no file refused, no error-level finding, 56 warnings and hints. We read
all 56. Nothing is fixed yet.

| Rule | Found | Correct | False positive | Unclear |
|---|---|---|---|---|
| PC008 undeclared variable | 6 | 0 | 6 | 0 |
| PC011 no timeout | 8 | 5 | 3 | 0 |
| PC016 no `cancel-in-progress` | 1 | 1 | 0 | 0 |
| PC017 fixed cache key | 21 | 2 | 19 | 0 |
| PC018 no `retention-days` | 7 | 7 | 0 | 0 |
| PC020 long timeout | 10 | 0 | 0 | 10 |
| PC021 no `concurrency` | 3 | 2 | 1 | 0 |
| Total | 56 | 17 | 29 | 10 |

- **PC017:** the rule only looks for the word `hashFiles`. In `ci.yml` (813, 910, 933, 1174, 1557, 1587, 2346, 2508, 2531)
  the key is a step output made from hashes. In `windows.yml` (256, 679, 913, 948, 1579, 2006, 2041, 2056, 2071, 2188) it
  holds a version and a SHA-256.
- **PC008:** `windows.yml` 257 and 680, three findings each. An earlier step (198, 641) runs a script file that writes both
  variables to `GITHUB_ENV`. One of the two messages is also printed twice per step.
- **PC011:** the job has a `timeout-minutes`, but it is an expression: `bsqlite-trust.yml:110`, `ci.yml:1102`,
  `nightly.yml:578` (the lines of the `timeout-minutes`).
- **PC021:** `schedule-gate.yml` only runs when another workflow calls it, so the caller decides.
- **PC020** is unclear because the real run times are not in the files.

`--all` reads `.github/workflows` only, so Blood's composite actions are not covered.

## Limits

- GitHub Actions only. The program does not notice a GitLab or CircleCI file.
- Only the messages and their order are compared, not the line number that PipeChecker adds.
- A job name with a line break in it cannot be compared, because each message is one line.
- Only Apple clang 21 on arm64 macOS was tried. The times are from one machine.

## Files

| File | What it is |
|---|---|
| `pc005.blood` | The program: `pc005 WORKFLOW.yml`. Exit code 0 clean, 1 a cycle, 2 the file cannot be read or parsed. |
| `pc005_tests.blood` | Its tests. |
| `package.blood`, `package.lock` | The package. It uses Blood's `yaml` and `graph`, pinned to v0.0.30. |
| `gen_cases.py` | Writes the cases. The same seed gives the same bytes. |
| `compare.py` | Runs both programs on every file and prints each difference. With `--time 10` it measures them instead. |
| `run.sh` | Tests, builds, writes the cases and compares. |

## Run it again

Blood goes into `target/blood` only and changes nothing else on the machine: 222 MB, and about 120 MB for its cache. Read
the installer before you run it. Ours had the SHA-256 `aa370ee4ec5204e7c76273840e27af55ca55a72f8171f29de323aae0ad6a2a6e`.

```bash
mkdir -p target/blood/installer
curl -fsSL https://blood-lang.org/install.sh -o target/blood/installer/install.sh
shasum -a 256 target/blood/installer/install.sh
sh target/blood/installer/install.sh --version 0.0.30 --root "$PWD/target/blood/toolchain" --no-default
cargo build --release

# Blood's workflows: only their folder, and never run anything in it.
git clone --depth 1 --filter=blob:none --no-checkout https://github.com/anomalyco/blood target/blood-corpus
git -C target/blood-corpus sparse-checkout set --no-cone /.github/
git -C target/blood-corpus fetch --depth 1 origin 6d8c2663d48e44bcb9a80f2422a80533e8d884d4
git -C target/blood-corpus checkout --detach 6d8c2663d48e44bcb9a80f2422a80533e8d884d4

experimental/blood/run.sh blood-repo=target/blood-corpus/.github/workflows
```

The first run also downloads the two packages. Each extra `NAME=FOLDER` compares one more folder of workflows; ours was
`real=ml/data/raw`.

It prints one line per set, such as `generated: 600 of 600 match`, and every difference. It ends with exit code 1,
because of the differences above. Delete `target/blood` and `target/blood-corpus` to remove everything.

## Recommendation

**Stop for now**, and keep this folder as the test to repeat. The first reason decides:

- **A port would give users nothing new**, and it would tie a released tool to a pre-alpha language that is three weeks old.
- The `yaml` package does not fit PipeChecker. A full port would refuse those 43 real files for every check, not only PC005.
- The language itself is not the obstacle. The graph part worked as soon as it compiled, this small program builds in
  1.6 s, and the compiler's errors are clear.

Look again when two things are true. Blood has a stable release, or PipeChecker has a reason of its own to want it. And its
`yaml` package reads `flow-list-bracket-at-parent`, `flow-map-brace-at-parent` and `quoted-text-low-indent`, three cases
that `gen_cases.py` writes. Then port three more checks, and compare line numbers too, before deciding on anything larger:

1. **PC004**, a need that names a missing job: the same data.
2. **PC011**, no timeout: other job keys. Fix its false positive (Part A) in Rust first, or the port has to copy it.
3. **PC018**, no `retention-days`: steps and their inputs.

The more useful results are about PipeChecker itself: the false positives of PC017, PC008, PC011 and PC021 in Part A, the
byte order mark, and the slow `needed_jobs`.
