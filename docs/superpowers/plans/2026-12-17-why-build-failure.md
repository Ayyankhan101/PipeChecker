# `pipechecker why` Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans (native; the user does not want subagents
> unless they ask). Steps use checkbox (`- [ ]`) syntax.

**Goal:** `pipechecker why <log|->` names why a CI run failed, shows the failing lines and a next step.

**Architecture:** clean the log, pick an excerpt with a line scorer, classify the excerpt. Python in `ml/why/` trains;
Rust in `src/why/` runs hand-written forward passes over embedded weights. A keyword table and a "last error lines"
heuristic work on their own from Task 2, so the command ships even if every model gate fails.

**Tech Stack:** Rust (no ML crates; `regex`, `serde_json`, `clap` already in the crate); Python (torch 2.12 MPS,
transformers 5.14, scikit-learn 1.9) for training only.

**Spec:** `docs/superpowers/specs/2026-12-17-why-build-failure-design.md` (approved 2026-12-17). Read both.

## Global Constraints

- Categories, highest precedence first: `timeout network permission dependency build test lint other`. No "flaky".
- Inference: pure Rust, no ML crates, no network, same output every run.
- Raw logs only under `ml/data/why/` (gitignored). Commit ids, labels, weights, synthetic fixtures; never log text.
- Every Python read of third-party data runs as `python3 -I`; scripts add their own folder to `sys.path`.
- Weights 3 MB or less; packaged `.crate` 5 MB or less; a 5 MB log explained in under 1 s.
- Pass bars are the spec's; change none after a result is seen.
- Version 0.7.0. Work on `develop`; no tag, publish or merge without the user's yes.

## Review Focus

- Empty file, or a log with no error at all: exit 0, `other`, says no failing line was found, never panics.
- Non-UTF-8 bytes and very long lines (minified output, 1 MB on one line): lossy read, lines cut, still under 1 s.
- `gh run view --log` input (job and step columns, timestamps): same answer as the plain log, original line numbers.
- Colour codes and `\r` progress bars: removed before matching and before printing (no escape codes reach the terminal).
- A passing log: must not be presented with high confidence as a failure; `unsure` or `other`.

---

### Task 1: Keyword table, frozen before any log is read

**Files:** Create `src/ml/why_keywords.json`.
**Produces:** `{"order":[...8 ids], "hints":{id: str}, "rules":{id: [regex,...]}}`. Regexes use only syntax shared by
Rust `regex` and Python `re`, matched case-insensitively per line. Kind = first category in `order` with any match,
else `other`.

- [ ] Write it from the spec's rubric and general tool knowledge only.
- [ ] Commit: `feat(why): keyword table and hints, written before any log was read`.

### Task 2: `why` command on the heuristic and the keyword table

**Files:** Create `src/why/mod.rs`, `src/why/clean.rs`, `tests/why_test.rs`; modify `src/lib.rs`, `src/main.rs`.
**Produces:**
- `clean::clean(raw: &str) -> Vec<String>`: one entry per input line (numbers preserved). Order: keep text after the
  last inner `\r`; drop ANSI CSI/OSC sequences and other control characters; drop `travis_(fold|time):\S+`; drop `gh`
  job and step columns when a timestamp follows; drop a leading ISO timestamp and BOM; drop `##[group]`/`##[endgroup]`.
- `why::locate_heuristic(lines: &[String]) -> Vec<usize>`: last 10 non-blank lines matching
  `error|err!|fail|fatal|exception|denied|timed out|not found`, else last 10 non-blank lines.
- `why::explain(raw: &str) -> Explanation { kind: &'static str, confidence: Option<f32>, unsure: bool,
  second: Option<&'static str>, lines: Vec<(usize, String)>, hint: String }` (`Serialize`; line numbers 1-based;
  printed lines cut to 200 characters).
- CLI: `Commands::Why { file: String, --format text|json }`; `-` is stdin; unreadable file exits 2.

- [ ] This task writes `tests/data/why_clean_golden.json` (`[{"raw":str,"clean":[str]}]`, with non-ASCII text, tabs and
  control characters); Task 3's Python test reads the same file.
- [ ] Tests (synthetic logs written in the test): `npm_resolve_is_dependency`, `download_timeout_is_network`,
  `gh_prefixed_log_matches_plain_log`, `ansi_and_cr_are_removed`, `empty_log_is_other_with_no_lines`,
  `non_utf8_and_huge_line_finish`, `cli_reads_stdin_and_prints_json`, `cli_missing_file_exits_2`,
  `passing_log_is_other`.
- [ ] `cargo test --test why_test` fails, implement, passes; `cargo clippy --all-targets -- -D warnings` clean.
- [ ] Commit: `feat(why): explain a failed build from its log (keyword version)`.

### Task 3: Data

**Files:** Create `ml/why/data.py`, `ml/why/clean.py`, `ml/why/collect_gha.py`, `ml/why/test_why.py`.
**Produces:**
- `clean.clean(raw: str) -> list[str]`, same steps as Rust, checked by `test_why.py` against Task 2's golden file.
- `keywords.kind(excerpt: str) -> str` (`ml/why/keywords.py`): model 0, the shipped fallback itself: same JSON, first
  match in `order`, applied to the same excerpt as the other models.
- `data.logchunks() -> [{id:"lc:<owner/repo>:<n>", project, path, chunk, chunk_lines:set[int]}]`.
- `collect_gha.py`: repositories from `search/repositories` (several languages, stars, recently pushed); split by
  `sha1(repo)`: test, train, unlabelled. Test: at most 2 failed jobs per repository, 250 logs. Train: 150, plus
  `status=timed_out` runs. Unlabelled: about 3,000, at most 4 per repository. Logs over 10 MB skipped. Writes
  `ml/data/why/gha/<split>/*.log` and `index.jsonl` (`id:"gha:<owner/repo>:<job>"`). Resumable, respects rate limits.

- [ ] Unzip LogChunks into a new empty `ml/data/why/logchunks/files/`; parse; print log, project and unmatched-chunk
  counts (not text).
- [ ] Run the collector in the background. Commit scripts.

### Task 4: Labels

**Files:** Create `ml/why/batches.py`, `ml/why/labels.csv` (`id,kind`).
**Consumes:** Task 3 records.

- [ ] `batches.py`: 50 excerpts per `ml/data/why/batches/NNN.md`. LogChunks: first 600 characters of the chunk.
  GHA: 10 lines each side of the first `##[error]` plus the last 25 lines, cleaned, 200 characters a line, at most
  2,000 characters. Test-split ids are shuffled in with the others.
- [ ] Claude reads each batch and appends to `labels.csv`; commit every few batches.
- [ ] Fix the scored category list (10 or more test examples) and record it in `ml/why/scored.json`. Commit.

### Task 5: Audit (waits for the user)

**Files:** Create `ml/why/audit.py`.

- [ ] `audit.py sheet`: 100 random labelled ids (seed 0), excerpt and log path, no labels, to
  `ml/data/why/audit/sheet.md` and `answers.csv`. `audit.py kappa`: agreement and Cohen's kappa.
- [ ] Hand the sheet to the user. Below 0.7: fix rubric, relabel all, repeat. No test result is read before this passes.
  Tasks 6 and 7 may proceed meanwhile on train and validation data.

### Task 6: Line scorer

**Files:** Create `ml/why/features.py`, `ml/why/train_locator.py`.
**Produces:** `features.line_features(lines, i) -> dict[int, float]` over 8,192 buckets (words and word pairs of the
line, previous and next line in separate namespaces, digits as `0`) plus numbers: position from end, error-word flag.
No `##[error]` feature: LogChunks has none. Linear logistic model. Window = 10 consecutive non-blank lines with the highest score sum.

- [ ] A hit is a 10-line window holding at least one marked chunk line. Logs whose chunk cannot be matched to lines are
  left out of both arms and counted.
- [ ] Split LogChunks by project (64 train, 16 test, seed 0). Train; print hit rate of model against heuristic on the
  16 test projects with a bootstrap interval over projects.
- [ ] Gate: model at least 10 points higher, else ship the heuristic. Record in `ml/results/why_locator.txt`. Commit.
- [ ] No-gate sanity number: share of GHA test logs whose window holds a `##[error]` line, model and heuristic.
- [ ] `features.excerpt(lines) -> str`: the winner's window plus 5 lines each side, 200 characters a line.

### Task 7: Kind models

**Files:** Create `ml/why/train_small.py`, `ml/why/teacher.py`.
**Produces:** `features.kind_features(excerpt) -> dict[int, float]`: words and word pairs (8,192 buckets) and
character 3-grams (8,192), `log(1+count)`, L2 normalised. Parity rules (line features too): lowercase ASCII only;
digits are ASCII `0-9`, written `0`; a word is a run of ASCII letters and digits or of non-ASCII characters; 3-grams are
over Unicode characters; FNV-1a over UTF-8 bytes, as in PC006. Golden vectors include non-ASCII, tabs and controls.

- [ ] Train/validation: LogChunks train projects and GHA train, 15% of projects for validation.
- [ ] Linear model (scikit-learn, regularisation chosen on validation).
- [ ] CodeBERT from `ml/data/why/codebert` (`truncation_side="left"`, 512 tokens, class weights, lr 2e-5, best epoch
  on validation, 3 seeds). The gate uses the mean of the 3 seeds; soft labels for train and unlabelled excerpts are the
  mean of their probabilities.
- [ ] Student 16,384-128-8, loss = a·cross-entropy + (1−a)·KL to teacher at T=2 (unlabelled: KL only); `a` and dropout
  chosen on validation; 3 seeds, gated on the mean, spread reported. Quantise to int8 with a per-column scale. Every
  student number, and the golden probabilities, come from the dequantised int8 weights. The shipped seed is the best on
  validation.
- [ ] Threshold: lowest confidence at which validation accuracy of answered logs is 0.85 or more, else 0.5. Commit.

### Task 8: Evaluate

**Files:** Create `ml/why/evaluate.py`, `ml/results/why_eval.txt`.
**Consumes:** passed audit.

- [ ] Four models on the GHA test excerpts: macro-F1 over `scored.json`, accuracy, paired bootstrap over repositories,
  per-category counts; same on the labelling excerpts and on held-out LogChunks projects.
- [ ] Apply the gates as written; name the model that ships. Commit.

### Task 9: Ship the winner in Rust

**Files:** Create `src/why/model.rs`, `ml/why/export.py`, `src/ml/why_kind.bin`, `src/ml/why_meta.json`
(and `why_locator.bin` if its gate passed), `tests/data/why_golden.json`; modify `src/why/mod.rs`, `tests/why_test.rs`.
**Produces:** `model::locate(lines: &[String]) -> Vec<usize>`, `model::classify(excerpt: &str) -> [f32; 8]`.

- [ ] Golden test `rust_matches_python`: excerpt, feature indices and probabilities from Python within 1e-5.
- [ ] Implement; `confidence`, `unsure`, `second` filled from probabilities. Re-run Task 2 tests.
- [ ] Measure weights size, `cargo package` size, time on a generated 5 MB log with a `--release` build. Commit.

### Task 10: Documents and pull request

- [ ] `README.md`, `docs/PACKAGE_README.md`, `CHANGELOG.md`, `docs/ML_ROADMAP.md`, `ml/README.md` (four numbers,
  every gate, AI-made labels, LogChunks credit), versions 0.7.0 in `Cargo.toml`, `Cargo.lock`, `package.json`.
  `grep -rn "0\.6\.9"` for other version mentions.
- [ ] Full `cargo test`, clippy, `cargo package`; advisor review of the diff.
- [ ] Push `develop`, open a PR to `main`, bind it, do not merge.
