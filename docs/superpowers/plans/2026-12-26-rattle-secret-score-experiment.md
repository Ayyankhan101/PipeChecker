# Rattle Secret-Score Experiment Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A Rattle program in `experimental/rattle/` that prints the PC006 detector's score for (where, key, value) cases and matches the Rust build.

**Architecture:** One dependency-free scoring file in plain Rust (`score.rs`), compiled two ways: by `cargo test` through a `#[path]` include (any machine, compared with the shipped detector) and by Rattle as its Rust dialect (x86-64 Linux). The cargo test can also write the weight file, the cases and the Rust build's scores, which the Rattle program is checked against.

**Tech Stack:** Rust (std only in the experiment), Rattle research preview (Rust dialect, Bazel rule `rattle_binary`), AWS EC2 for the Linux build.

**Spec:** `docs/superpowers/specs/2026-12-26-rattle-secret-score-experiment-design.md`

## Global Constraints

- Scores match `tests/data/secret_golden.json` within 2e-3, and the Rust build within 1e-5 under Rattle (1e-6 under cargo), on the 35 golden cases and at least 500 generated cases.
- No change to what the Rust crate or the npm package ships: `/experimental` and `/tests/rattle_experiment.rs` are added to `exclude` in `Cargo.toml` (the test's `#[path]` target would be missing from the package otherwise); no new dependency; no release, tag or publish.
- `score.rs` uses only: `Vec`, `String`, `&str`, `char`, slices, `u64::wrapping_mul`, `f64::ln`, `f64::log2`, `f64::ln_1p`, `f32::exp`, `from_le_bytes`. No maps, no `format!`, no traits of its own, no `unsafe`.
- Checked in Rattle's sources before this plan was locked: `std::fs::read`, `std::env::args`, `std::process::exit`, `std::io::stdin`, `from_le_bytes`, `sort_by`, `str::lines` and `{:.2}` float formatting exist. Not confirmed: the scalar float methods `ln`, `log2`, `ln_1p`, `exp`. Fallbacks, in this order: (a) another library spelling of the same function; (b) own `f64` versions in `score.rs`, accurate to 1e-12, used under both compilers so the source stays one. If `{:.6}` fails, print the score as whole millionths and have `check.sh` divide.
- **A difference above 1e-5 is a finding, not a tolerance problem.** Rattle's math library may round the last bit differently from Rust's, which can flip a tree split. Diagnose it (which case, which input, which tree), report it in the readme, and never loosen the bar or drop the case.
- Generated files (`weights.bin`, `cases.tsv`, `expected.txt`) are not committed. No value from `ml/data/` is used.
- The readme's first lines say what Rattle proved: memory safety (Bazel build), or nothing (`--unproved`).
- AWS: profile `ayyan`, Region `us-east-1`, one `m7i.2xlarge` (8 cores, 32 GiB, 0.40 US dollars per hour; Rattle asks for 16 GiB usable, which a 16 GiB machine does not have), at most 3 hours, total under 2 US dollars, deleted afterwards.

## Review Focus

1. A value with characters outside ASCII (multi-byte UTF-8): same score as the Rust build; no split inside a character.
2. A value longer than 128 characters: only the first 128 characters count, as in the Rust build.
3. An empty value, and an empty key: a score, not a crash.
4. A damaged or short weight file: an error message and exit code 2, never an out-of-bounds read or an endless tree walk.
5. A case line with fewer than three fields, or an unknown escape: an error naming the line number, exit code 2.

## File Structure

- `experimental/rattle/src/score.rs`: weights format, features, network, forest, score, case-line parsing. No input or output.
- `experimental/rattle/src/main.rs`: reads the weight file and standard input, prints scores.
- `experimental/rattle/BUILD.bazel` and `experimental/rattle/build.sh`: the Rattle build, after `rattle/tests/outside`. `build.sh` writes `MODULE.bazel` and `.bazelversion` into a work folder at build time, because `MODULE.bazel` must hold the path of the Rattle checkout on that machine; they are not committed.
- `experimental/rattle/check.sh`: runs the program on `cases.tsv` and compares with `expected.txt`.
- `experimental/rattle/README.md`: what it is, how to build, what was checked, what was proved.
- `tests/rattle_experiment.rs`: cargo test that includes `score.rs`, compares with the shipped detector, and writes the three generated files when `RATTLE_FIXTURE_DIR` is set.

---

### Task 1: The scorer in plain Rust, pinned to the shipped detector

**Files:**
- Create: `experimental/rattle/src/score.rs`
- Create: `tests/rattle_experiment.rs`
- Modify: `Cargo.toml` (`exclude` gains `"/experimental"` and `"/tests/rattle_experiment.rs"`)

**Interfaces (produced):**

```rust
pub struct Weights { /* hidden, w1, b1, w2, b2, trees */ }
impl Weights { pub fn parse(bytes: &[u8]) -> Result<Weights, &'static str> }
pub fn score(w: &Weights, key: &str, value: &str, where_: &str) -> f32
pub fn parse_case(line: &str) -> Result<(String, String, String), &'static str>   // (where, key, value)
pub fn escape(field: &str) -> String                                             // test side only uses it
```

`weights.bin`, little-endian: 8 bytes `PCSW0001`; `u32` hidden; `u32` inputs (1806); `u32` trees; `f32` b2; `f32` × inputs × hidden (w1, input rows); `f32` × hidden (b1); `f32` × hidden (w2); then per tree `u32` nodes, `i32` × nodes (f), `f32` × nodes (t), `i32` × nodes (l), `i32` × nodes (r), `f32` × nodes (v). `parse` rejects: wrong magic, inputs ≠ 1806, hidden = 0, any length mismatch, bytes left over, and any tree that fails the Rust build's `Tree::is_valid` rule (children greater than the parent and inside the tree, feature below inputs).

Case line: `where<TAB>key<TAB>value`, escapes `\t`, `\n`, `\r`, `\\` in each field.

Order of arithmetic must equal `src/auditors/secret_model.rs` (`forward`, `dense_features`, `sparse_counts`) and `src/auditors/trees.rs` (`walk`, `z`): inputs added in ascending index, character counts summed in ascending character order, trees summed in file order.

- [ ] **Step 1: Write the failing tests** in `tests/rattle_experiment.rs`, with a helper `weight_bytes()` that builds the file from `src/ml/secret_model.json` and `src/ml/secret_trees.json` with `serde_json`, and `cases()` returning the 35 golden cases plus 600 generated from a fixed seed (hex, base64-like, words, URLs with and without `user:pass@`, `${{ }}` expressions, UUIDs, empty, 300 characters, non-ASCII; keys in SNAKE, camelCase and with digits; the four `where` kinds of the golden file):
  - `scores_equal_the_shipped_detector`: for every case, `(score(&w, k, v, wh) - pipechecker::auditors::secret_model::score(k, v, wh)).abs() < 1e-6`.
  - `scores_match_the_python_export`: golden cases within 2e-3 of the file's `score`.
  - `a_damaged_weight_file_is_refused`: truncated by one byte, one byte appended, wrong magic, a tree whose right child is 0, a feature index of 1806: each `parse` is `Err`.
  - `a_case_line_round_trips`: `parse_case(&[escape(wh), escape(k), escape(v)].join("\t"))` gives the fields back for values holding tab, newline, backslash and non-ASCII; two fields only is `Err`; `\q` is `Err`.
  - `long_and_empty_inputs_score`: empty value, empty key, 5,000-character value: finite scores in 0..=1, equal to the shipped detector.
  - `writes_the_fixture_when_asked`: when `RATTLE_FIXTURE_DIR` is set, writes `weights.bin`, `cases.tsv` and `expected.txt` (the shipped detector's scores, nine decimals) there; otherwise does nothing.
- [ ] **Step 2: Run** `cargo test --test rattle_experiment`. Expected: does not compile (`score.rs` missing).
- [ ] **Step 3: Implement `score.rs`.**
- [ ] **Step 4: Run** `cargo test --test rattle_experiment`. Expected: all pass. Then `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, and `cargo package --list --allow-dirty | grep -c "experimental\|rattle_experiment"` (expected 0).
- [ ] **Step 5: Commit** (`feat: an experimental scorer in plain Rust that equals the secret detector`).

### Task 2: The program and its check

**Files:**
- Create: `experimental/rattle/src/main.rs`, `experimental/rattle/check.sh`

**Interfaces:** consumes Task 1's `Weights::parse`, `score`, `parse_case`. Produces the command `secret-score WEIGHTS < cases.tsv`: one score per line with six decimals; on a bad weight file or a bad line, a message on standard error (with the line number) and exit code 2. `check.sh PROGRAM DIR` runs it on `DIR/cases.tsv` and fails unless every score is within 1e-5 of `DIR/expected.txt` and the line counts are equal.

- [ ] **Step 1:** Write `check.sh` and run it against a missing program. Expected: fails.
- [ ] **Step 2:** Write `main.rs` (`mod score;`).
- [ ] **Step 3:** Local check with rustc: `RATTLE_FIXTURE_DIR=$PWD/target/rattle cargo test --test rattle_experiment`, `rustc -O experimental/rattle/src/main.rs -o target/rattle/secret-score-rustc`, `experimental/rattle/check.sh target/rattle/secret-score-rustc target/rattle`. Expected: `635 scores, largest difference` below 1e-5. Also: a truncated weight file and a two-field line each give exit code 2.
- [ ] **Step 4: Commit** (`feat: the experimental scorer as a program, with a check against the Rust build`).

### Task 3: Build with Rattle on Linux and record what was proved

**Files:**
- Create: `experimental/rattle/BUILD.bazel`, `build.sh`, `README.md`
- Modify: `experimental/rattle/src/*.rs` only where Rattle rejects something; every such change must keep Task 1's tests passing under cargo.
- Modify: `CHANGELOG.md` (Unreleased → Added, one entry, marked experimental and not shipped)

- [ ] **Step 0 (free, if Tasks 1 and 2 are done in time):** upload the sources and the fixture to the bucket; in the build machine's 30-minute window after `done`, confirm the bucket holds the compiler, `rattle.sha256`, `packed.txt` and a `check.log` with `hello`, and try `build/rattle build --unproved` on the sources there to learn about missing methods.
- [ ] **Step 1:** When the compiler build reports `done`, start one `m7i.2xlarge` (reusing the role, the firewall group, a 3-hour self-delete and an idle alarm), fetch the compiler and the experiment's files from the bucket, and run Rattle's own `echo hello | bazel run //tests/programs/cat` first. Expected: `hello`.
- [ ] **Step 2:** Bazel build of `secret-score` after `rattle/tests/outside`. If a proof or a missing library method stops it, fix the source (keeping it valid Rust) or, as the last resort, build with `rattle build --unproved`.
- [ ] **Step 3:** `check.sh` with the Rattle program. Expected: 635 scores within 1e-5. Record the largest difference, the program's size, and the build's proof output.
- [ ] **Step 4:** Write `README.md` (first lines: what was proved; then build steps, check result, limits, link to the spec) and the changelog entry. Delete the machine; confirm nothing tagged `rattle-toolchain-build` is running.
- [ ] **Step 5:** `cargo test`, clippy, fmt; commit (`feat: build the experimental scorer with Rattle and record the result`).

## Self-review

Spec coverage: goals 1 to 3 are Tasks 1 to 3; non-goals hold (no rule code, no CI job, `/experimental` excluded from the crate). Review Focus lines 1 to 3 are pinned by `scores_equal_the_shipped_detector` and `long_and_empty_inputs_score`, line 4 by `a_damaged_weight_file_is_refused`, line 5 by `a_case_line_round_trips` and Task 2 Step 3.

## Result (2026-12-26, after the Rattle build)

- Rattle's compiler was built from commit `3237c1496bb7566637d2bacf51c67d8c984d4e56` on one 16-core cloud machine in
  2 h 16 min, and passed its own check (`bazel run //tests/programs/cat` in a fresh checkout that held only the
  compiler).
- `secret_score_unproved`: built in 20 s; 635 scores, largest difference 4.99e-07, 0 over 1e-5.
- `secret_score` (proofs on): built in 161 s; the same 635 scores. No source change was needed, so none of the
  fallbacks for missing float methods was used.
- The `rustc -O` build of the same files on that machine prints the same 635 lines.
- The first trial on the build machine failed before it built anything: its command lost its line breaks on the way
  to the machine. It was sent again as a script file.
- The second, smaller machine was started as a fallback and deleted after about six minutes, unused.
- What the verdict means and does not mean is in `experimental/rattle/README.md`.

