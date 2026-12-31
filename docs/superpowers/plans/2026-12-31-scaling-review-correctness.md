# Scaling Review: correctness and output fixes

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans (native, task by task), with superpowers:test-driven-development inside each task. Steps use checkbox (`- [ ]`) syntax.

## Context

The user supplied `~/Downloads/PipeChecker-Scaling-Review.pdf` (20 pages) and asked: check it, verify it against the latest version, implement it. The review looked at commit `700a7e0`, version 0.7.6. That is the latest code: `origin/main` (`454ea03`, tag `v0.7.6`) has the same tree. So nothing in the review is out of date.

Chosen scope: **"Correctness and output"**, the review's work items 01 to 04 plus its low-memory SARIF, the 400-file limit, safe saves and SECURITY.md. Reporting route chosen for SECURITY.md: GitHub private vulnerability report, first reply targeted within 7 days, latest 0.7.x supported.

### What verification found

Reproduced on the 0.7.6 release binary (stdin only), or read in the source where marked.

| # | Review claim | Result |
|---|---|---|
| 1 | CircleCI: two workflows a→b and b→a give a false PC005 | **Confirmed**, exit 1. Worse than stated: an `approval` job or a `name:` alias in `requires` also gives a false PC004 error |
| 2 | Cycle path prints an edge that does not exist | **Confirmed**: `a -> b -> c -> b -> c -> a` |
| 3 | GitLab: first `extends` parent wins, should be the last | **Confirmed**. Also: merge is shallow, and a parent's own `extends` is never followed (false PC003 "no steps") |
| 4 | PC028 says an existing `./file` is missing | **Confirmed**; `/file` too. Cause: `include.rs` uses the YAML text as a path. Also: `include: {local: x}` (one mapping) is never read |
| 5 | SARIF `fixes` lack `artifactChanges`, rule list empty | **Confirmed**, 5 of 5. Also: our `$schema` address answers 404 |
| 6 | SARIF needs far more memory than JSON | **Confirmed**: 195 MB against 80 MB on 10,001 findings in one file (different workload from the review's 6.3×) |
| 7 | Unreadable file is missing from JSON; exit 1 and stderr only | **Confirmed** (source) |
| 8 | Dashboard stops at 400 files without saying so | **Confirmed** (source, `gui_ops.rs` `MAX_YAML`) |
| 9 | Dashboard audits with default settings when the settings file is invalid | **Confirmed** (source, `gui.rs` `folder_config`). The page also never shows `config_error` |
| 10 | Dashboard save continues when the backup failed | **Confirmed** (source, `save_file`, `save_config`) |
| 11 | SECURITY.md is template text for 0.6.x | **Confirmed** |
| 12 | Self-scan with `--strict` exits 1 because of PC016 on the release workflow | **Confirmed** |

Not re-run while planning: the 1,020 / 305 / 32 test counts and the timing tables. Task 0 records the real baseline.

**Not in this plan** (the review itself defers them, or they need people): workspace manifest, baseline v2, strict install mode, attestations, SHA-pinned release actions, npm trusted publishing, watch coalescing, server thread limit, shared parsing and worker pool, caching, collector, ML evaluation, the ten-repository pilot.

**Goal:** every wrong or silent result in the table above is fixed, with a regression test that fails on `700a7e0`.

**Architecture:** no public struct gains a field, because `Pipeline` and `Job` are built by literal in about 140 places and by library users. CircleCI workflow graphs are read from `pipeline.source` when needed, the way `include.rs` already does with `parse_includes`. Reports are serialized from borrowed data straight to stdout.

**Tech stack:** Rust 2021, `serde_yaml_ng`, `petgraph`, `serde_json`; Node 24 `node --test` in `tests/ui`.

**Spec:** the PDF above, pages 5 to 9, 12, 13, 16, 17 and 20.

## Global Constraints

- Work on `develop`. Commit locally per task. **Do not push, unarchive the repository, open a PR, tag or release**: the repository is archived, and each of those needs the user's yes.
- `--format json` keeps its present shape (one object, or an array) and exit codes stay 0/1/2.
- No new crate dependency. New npm dev dependencies only in `tests/ui`.
- Library must still build with `--no-default-features`.
- Existing tests are not weakened. A test that pins wrong behaviour is changed only with a stated reason in the commit message.
- Finding messages stay word for word the same unless a task says otherwise, because baselines store them.
- Version stays 0.7.6; changes go under `## [Unreleased]` in `CHANGELOG.md`.

## Review Focus

1. A CircleCI `requires` name PipeChecker cannot resolve (matrix, `<<parameter>>` names, `build-1` for a job used twice): no error. (Task 2)
2. GitLab `extends` that loops back to itself: the scan ends and reports normally. (Task 3)
3. GitLab local include with a wildcard or a `$VARIABLE`: "not checked", never "not found". (Task 4)
4. File names with spaces, non-ASCII letters or an absolute path in SARIF: a valid URI. (Task 5)
5. `--format sarif | head`: an error and a non-zero exit, no panic text. (Task 5)

---

### Task 0: Baseline

- [ ] Copy this plan to `docs/superpowers/plans/2026-12-31-scaling-review-correctness.md`.
- [ ] Run `cargo test --locked`, `cargo test --lib --no-default-features`, `cargo clippy --all-targets -- -D warnings`, `cargo build --release --locked`, and `npm test` in `tests/ui`. Record counts. A failure here is reported before any change.
- [ ] Keep a copy of the 0.7.6 release binary in the scratchpad as `pc-076` for before/after checks.
- [ ] In the scratchpad, generate the review's dense fixture: 500 GitHub files, ten jobs each, no permissions, concurrency or timeouts; confirm 10,500 findings. Record peak memory for JSON and SARIF with `/usr/bin/time -l`.

### Task 1: Cycle paths use only real edges

**Files:** `src/auditors/dag.rs`; test in `tests/dag_extended.rs`.

**Produces:** `fn cycles(nodes: &[(String, Vec<String>)]) -> Vec<Vec<String>>` in `dag.rs`; each result starts and ends with the same name.

- [ ] Failing test `every_step_of_a_cycle_path_is_a_declared_need`: jobs `a: [b]`, `b: [c]`, `c: [b, d]`, `d: [a]`. Assert the message is `Circular dependency detected: a -> b -> c -> d -> a`, and that each printed pair is a declared need. Repeat for all 24 job orders: same message.
- [ ] Implement: keep Tarjan. Inside each component run an iterative depth-first search from the smallest name, smallest neighbour first, with a visited set, until it returns to the start. (Depth-first in this order gives the same text as today wherever today's path was correct, so those baselines still match.) No recursion: a file can hold thousands of jobs.
- [ ] Follow neighbours inside the component only, in byte order; the start's own self-edge counts (`a: [a, b]` still prints `a -> a`). Existing `dag` tests pass unchanged. Commit.

### Task 2: CircleCI graphs stay inside their workflow

**Files:** `src/parsers/circleci.rs`, `src/auditors/dag.rs`, `src/auditors/syntax.rs`, `src/gui/index.html`, `src/hack.rs`; tests in `tests/parser_circleci_edge.rs`.

**Produces**, in `parsers::circleci`:
```rust
pub(crate) struct Invocation { pub name: String, pub job: Option<String>, pub requires: Vec<String> } // job: None for an approval or orb step
pub(crate) struct Workflow { pub name: String, pub invocations: Vec<Invocation>, pub open_ended: bool }
pub(crate) fn workflows(content: &str) -> Result<Vec<Workflow>>
```
`open_ended` means CircleCI may know names this file does not show, so an unknown `requires` name is not reported. It is true when any invocation has a `matrix`; `<<` in its key, its `name:` or a `requires` entry; the same final name as another invocation; a YAML merge key (`<<: *anchor`, which the parser does not expand); or names a `job-groups:` entry. Values under `workflows:` that are not mappings (`version: 2`) are skipped.

- [ ] Failing tests, each through `audit_content`:
  - `two_workflows_with_opposite_orders_are_not_a_cycle`: no PC005.
  - `a_cycle_inside_one_workflow_is_reported`: one PC005; its suggestion names the workflow.
  - `an_approval_step_and_a_name_alias_can_be_required`: `build: {name: build-linux}`, `hold: {type: approval, requires: [build-linux]}`, `deploy: {requires: [hold]}` gives no PC004, and `deploy.depends_on == ["build"]`.
  - `an_orb_job_can_be_required`: `node/test` then `deploy: {requires: [node/test]}` gives no PC004.
  - `a_required_name_that_is_not_in_the_workflow_is_reported`: PC004, `Job 'deploy' depends on non-existent job 'ghost'`.
  - `a_job_of_another_workflow_is_named_as_such`: the YAML of `tests/parser_test.rs:660-690` gives PC004, `Job 'deploy' requires 'test', which is not in workflow 'deploy-wf'` ("non-existent" would be untrue there).
  - `names_circleci_makes_up_are_not_reported`: a matrix job, a `build-<<matrix.os>>` name, `requires: [build-1]` when `build` appears twice, and a `name:` from a merge key: no PC004.
  - `requires_with_a_status_is_read`: `requires: [{build: [failed]}]` is a dependency on `build`.
  - `approvals_that_wait_for_each_other_end`: two approval steps requiring each other: the parser returns, and one PC005 is reported.
  - `reordering_declarations_changes_nothing`: the two-workflow YAML with workflows and jobs in reverse order gives the same findings.
- [ ] Implement `workflows`. `Job.depends_on` for CircleCI becomes the union over workflows in first-seen order, mapped to job ids under `jobs:`; approval and orb steps are replaced by what they require in turn (with a visited set); unknown names are kept; no duplicates, no self-reference.
- [ ] `dag::audit`: for CircleCI run `cycles` once per workflow, with approval and orb steps as nodes. `syntax::audit`: for CircleCI check `requires` per workflow, and skip a workflow that is `open_ended`. The issue's job is the job id when there is one. Other messages unchanged; the suggestion names the workflow.
- [ ] The union still holds a→b and b→a for the two-workflow file, so the page would draw "circular wait" (`index.html:1034-1045`) and `hack` a red loop (`hack.rs:705,829`) with no PC005 listed. Both mark a loop only when the report has a PC005. Commit.

### Task 3: GitLab `extends` as GitLab does it

**Files:** `src/parsers/gitlab.rs`; tests in `tests/parser_gitlab_edge.rs`.

- [ ] Failing tests:
  - `the_last_parent_wins`: parents 90 then 10 minutes gives 10; reversed gives 90.
  - `nested_mappings_merge_and_lists_are_replaced`: `variables` of two parents and the child are combined; `script` is the child's only.
  - `the_child_wins_and_null_removes`: child `image: null` gives no job image from the parent; `script: null` gives no step (today it would become a step with the text "Null"); `variables: {}` keeps the parent's variables.
  - `a_parent_that_extends_is_followed`: `.root` → `.mid` → `build` gets `script` and `image` from `.root`; no PC003.
  - `extends_that_loops_ends`: `.a` extends `.b`, `.b` extends `.a`, `build` extends `.a`: returns, keeps `build`'s own keys.
- [ ] Replace `resolve_extends_for_job` with a recursive resolve that carries the chain of names already followed (stop at a repeat, and at GitLab's limit of 11 levels), merging parents in order, then the child, with `fn deep_merge(into: &mut Mapping, from: &Mapping)`. Cache each resolved entry, or templates that share parents take exponential time. Drop top-level keys whose merged value is null. Expected fixture change: only `test_job` in `tests/fixtures/gitlab/extends.yml`, which gains `image` and `before_script`. Correct the module comment that says "shallow merge". Commit.

### Task 4: GitLab includes resolve from the project

**Files:** `src/auditors/include.rs`, `src/auditors/syntax.rs`, `src/parsers/gitlab.rs`, `src/lib.rs`, `src/config.rs` (share the git-root lookup from `find_from`); new test file `tests/include_paths_test.rs`.

**Produces:**
```rust
// include.rs
pub fn audit(pipeline: &Pipeline) -> Result<Vec<Issue>>                             // unchanged: resolves from the current folder
pub(crate) fn audit_at(pipeline: &Pipeline, source: Option<&Path>) -> Result<Vec<Issue>>
// lib.rs
#[doc(hidden)] pub fn audit_content_at(content: &str, source: &Path, options: AuditOptions) -> Result<AuditResult>
// gitlab.rs
pub(crate) fn has_include(content: &str) -> bool // also true for `template:` and `component:`; false for `include: []`
```

- [ ] Failing tests in temporary folders, run from a different current folder:
  - `an_include_beside_the_ci_file_is_found`: `./shared.yml`, `/shared.yml`, `shared.yml`: no PC028.
  - `an_include_is_found_from_the_git_root` when the CI file is in a sub-folder.
  - `a_missing_include_is_still_reported`: `Local include not found: ./nope.yml`, Warning.
  - `an_include_that_leaves_the_project_is_not_looked_up`: `../../x.yml` gives Warning `Local include is outside the project: ../../x.yml`.
  - `wildcards_and_variables_are_not_called_missing`: `/ci/*.yml`, `$DIR/x.yml` give Info `Local include not checked: …`.
  - `one_mapping_is_read`: `include: {local: nope.yml}` is reported.
  - `a_need_that_an_include_may_define_does_not_block`: Info PC004, `Job 'build' needs 'x', which is not in this file. An included file may define it.`, exit 0. Without `include:` it stays an Error.
- [ ] Implement. Candidate folders: the nearest parent holding `.git`, then the CI file's own folder; missing only when absent from both. Make the CI file's path absolute first (`Path::ancestors` works on text, so a relative path never climbs). Normalize `.` and `..` by text before touching the disk.
- [ ] `audit_file`, `audit_file_with_suppressed` and `audit_file_with_history` pass their path. In the `CHECKS` loop the include check gets the path; order of findings stays the same. Commit.

### Task 5: Valid SARIF, written without holding it in memory

**Files:** `src/report.rs`, `src/main.rs`; create `tests/ui/sarif.test.mjs` and `tests/ui/sarif-schema-2.1.0.json` (OASIS errata 01 schema, 112,768 bytes, from `https://docs.oasis-open.org/sarif/sarif/v2.1.0/errata01/os/schemas/sarif-schema-2.1.0.json`); `tests/ui/package.json` gains exact versions of `ajv`, `ajv-draft-04`, `ajv-formats`.

**Produces:** `pub fn write_sarif(out: &mut impl Write, scan: &Scan) -> io::Result<()>`, `write_json` likewise; `emit(...) -> io::Result<()>`. `Scan` comes from this task and Task 6 fills in the failures:
```rust
pub struct FailedFile { pub file: String, pub kind: &'static str, pub message: String }
pub struct Scan { pub reports: Vec<FileReport>, pub failed: Vec<FailedFile>, pub discovered: usize, pub ignored: usize }
```

- [ ] Failing Rust tests: no result has `fixes`; message text is `test error\nFix: fix it` (same form as the GitHub annotations); `driver.rules` has one entry per `rules::RULES` row with `id`, `shortDescription` (title), `help` (from `explain::rule`), `defaultConfiguration.enabled = !off_by_default`; `$schema` is the OASIS address above; URIs encode every byte except unreserved characters and `/`: `a b/é.yml` becomes `a%20b/%C3%A9.yml`, `a:b.yml` becomes `a%3Ab.yml`; an absolute path becomes a `file://` URI with no `uriBaseId` (`C:/x` becomes `file:///C:/x`); column 0 is left out.
- [ ] Two existing tests pin the old output; change them and say why in the commit: `sarif_error_with_location_and_fix` (`report.rs:425,434`) asserts the invalid `fixes` and the old message, and `json_and_sarif_never_mention_the_hidden_notes` (`real_user_test.rs:1633`) counts the text `PC011` in the whole document, which now also has a rule list. The second one counts results with `ruleId == "PC011"` instead, still 3.
- [ ] Implement with borrowed `Serialize` structs and `serializer.collect_seq`, into a `BufWriter` on locked stdout, flushed. `rank` and `mlScore` values stay as they are. No per-rule default level: a rule's findings can differ in severity, and every result states its own `level`.
- [ ] A write error prints `pipechecker: cannot write the report: …` and exits 2 (Unix test: reader closed early), also from the "nothing to check" call at `main.rs:787`.
- [ ] `sarif.test.mjs` validates the real binary's output against the schema for: a clean file, findings, several files, one unreadable file among good ones, a name with a space and `é`. It runs in the existing CI `Dashboard` job (`npm test`), no workflow change.
- [ ] On the Task 0 fixture: same number of findings, rule, file, line and level per finding as `pc-076`, and SARIF peak memory **below 80 MiB**. Commit.

### Task 6: A partial scan says so

**Files:** `src/main.rs`, `src/report.rs`; tests in `tests/real_user_test.rs`; `README.md`, `docs/PACKAGE_README.md`.

- [ ] `audit_targets` returns `Scan`. `kind`: `IoError` → `unreadable`, `YamlError` → `invalid_yaml`, `UnknownProvider` → `unknown_provider`, `InvalidPipeline` → `invalid_pipeline`, others → `audit_failed`. The `Error auditing …` line on stderr stays.
- [ ] New format `--format json-v2`, one object for one file or many:
```json
{ "schema": 2, "tool": "0.7.6", "status": "complete|partial|failed", "policyResult": "pass|fail|unknown",
  "discovered": 2, "ignored": 0, "selected": 2, "audited": 1, "failed": 1, "findings": 0, "reason": null,
  "errors": [{ "path": "broken.yml", "kind": "invalid_yaml", "message": "…" }], "files": [ /* same objects as --format json */ ] }
```
  `failed` when no selected file could be checked. `policyResult`: `fail` when a finding fails the run (same rule as the exit code, `--strict` included), else `unknown` unless complete, else `pass`. `reason` is set when nothing was selected (no files changed; every file ignored).
- [ ] Failing tests: `a_broken_file_makes_json_v2_partial` (good + broken: counts above, exit 1); `json_v1_is_unchanged_by_a_broken_file`; `an_empty_diff_gives_a_reason` (exit 0); `selected_equals_audited_plus_failed` with an ignored file; `a_single_broken_file_gives_a_json_v2_document` (status `failed`, exit 1), while `json` still prints nothing; `sarif_prints_nothing_when_no_file_could_be_checked`, for one file and for several (an empty but valid SARIF, uploaded, would close that repository's code-scanning alerts); `the_text_report_says_partial`: `⚠️  1 of 2 files could not be checked. This result is partial.` after `Total:`; `github_format_annotates_the_broken_file`: `::error file=…,title=Not checked::…`.
- [ ] SARIF gains `invocations: [{ executionSuccessful, toolExecutionNotifications }]`, one error notification per failed file.
- [ ] Document `json-v2` and "read the exit code and `status`" next to the output formats in both README files. Commit.

### Task 7: Dashboard shows limits, unreadable files and settings errors

**Files:** `src/gui_ops.rs`, `src/gui.rs`, `src/gui_report.rs`, `src/hack.rs`, `src/gui/index.html`; tests in `tests/ui/api.test.mjs`, `tests/ui/ui.test.mjs`, and unit tests in the Rust files.

- [ ] `/api/project?after=<path>`: walk all YAML names (limits: 6,000 folders, depth 8, 10,000 files), sort them by relative path, take the 400 after `after`, and read contents only for those. "Pipelines first" is applied inside the page, for display only. Adds `"total"`, `"next"` (last path of the page in path order, or null), `"truncated"` (null, or which limit stopped the walk), `"unreadable": [{path, reason}]` for files that are not valid YAML or over 256 KB (size checked before reading). Existing fields keep their meaning.
- [ ] `/api/audit` accepts `path` beside `name`. It must be one of the listed files; then includes resolve from that file. Pasted text resolves from the chosen folder. One helper, `gui_ops::listed_file(base, path) -> Result<PathBuf, String>`, replaces the four copies of that check: `/api/file`, `/api/audit`, `save_file` (`gui_ops.rs:351`), `save_label` (`gui_ops.rs:497`).
- [ ] Settings: one helper, `gui_ops::folder_settings(base) -> (Option<PathBuf>, Result<Config, String>)`, makes `base` absolute (it is `"."` without `--dir`), then uses `config::find_from` and `try_load_from`. `/api/project`, `/api/audit` and `save_config` all use it, so the dashboard reads the same file as the command line, and a save goes to the file that was read, keeping its per-rule levels. With no file yet, a save creates `.pipecheckerrc.yml` in the folder, as today. A settings file with a mistake is not overwritten: the save returns the error.
- [ ] Invalid settings: `/api/audit` still answers 200, now with `config_error` in the body. `hack::run` checks the settings before `enable_raw_mode` (`hack.rs:1284`), prints the error and exits 2, instead of using defaults.
- [ ] Page: one notice line above the file list, plain text through `textContent`, shown only when needed: `The settings file has a mistake, so these results use the default settings: …`; `Showing 400 of 405 YAML files.` with a `Load more` button; `2 files could not be read: …`.
- [ ] Failing tests: 405 files list as 400 then 5 with no repeats and none missing; a file from page 2 opens through `/api/file`; a broken `.yml` is in `unreadable`; `PC999: error` in the settings gives `config_error` from both endpoints; a save in a sub-folder updates the settings file at the git root, keeps `PC011: info`, and creates no second file; the page shows each notice (Playwright), and none for a normal folder. Commit.

### Task 8: Saves need a backup and replace the file in one step

**Files:** `src/fix.rs`, `src/gui_ops.rs`, `src/gui.rs`, `src/tui/mod.rs`, `src/baseline.rs`, `src/main.rs` (watch).

**Produces:** `pub(crate) fn replace_file(path: &Path, text: &str) -> io::Result<()>` in `fix.rs`.

- [ ] Failing tests: `a_save_without_a_backup_is_refused` (put a plain file where `.pipechecker-backups` goes; `save_file` and `save_config` return an error, file unchanged); `a_save_over_a_changed_file_is_refused` (optional `mtime` in the `/api/save` body, the value `/api/project` already sends; a different one on disk is an error, no `mtime` works as today); `replace_file_keeps_the_mode` (Unix 0o755 stays); `a_read_only_file_is_not_replaced` (skipped for root); `a_symlink_stays_a_symlink`; `a_new_file_can_be_written`; `no_temporary_file_is_left_after_an_error`; `a_second_fix_changes_nothing`.
- [ ] Implement: resolve links (for a file that does not exist yet, resolve its folder), check an existing target can be opened for writing, write a temporary file beside it whose name does not end in `.yml`, copy permissions, rename; remove the temporary file on any error. Write directly, as today, when the temporary file or rename is not possible (a single-file container mount), or the target is not a regular file, has more than one hard link, or has another owner.
- [ ] Use it in the five places that rewrite user files: `baseline.rs:137`, `fix.rs:149`, `gui_ops.rs:359`, `gui_ops.rs:619`, `tui/mod.rs:1303`.
- [ ] `--watch FILE` watches the file's folder instead of the file (`main.rs:938`): on Linux a watch on the file itself is lost after a rename. The existing path filter still picks only that file. Commit.

`--fix` on the command line gets the one-step write but still makes no backup copy: that would add a `.pipechecker-backups` folder to every repository and CI run that uses it, and the README already says to commit first and offers `--fix --fix-dry-run`.

### Task 9: Policy text, own workflow, changelog

- [ ] `SECURITY.md`: latest 0.7.x supported, older not; report through `https://github.com/Ayyankhan101/PipeChecker/security/advisories/new`; first reply targeted within 7 days; what to include; do not open a public issue; the repository owner triages; while the repository is archived the form is closed and there is no private route. No email address and no personal name.
- [ ] Regression test the review asks for, in `tests/include_paths_test.rs`: `two_callers_of_one_reusable_workflow`: two jobs with `uses: ./.github/workflows/build.yml`, one needing the other, give no PC003, PC004 or PC005. (Expected to pass already; if it fails, fix it here.)
- [ ] `README.md:353` says the dashboard's Apply fix keeps a copy. The page has no such button any more (it runs the real `--fix`, which keeps none). Say instead that `f` in the terminal browser keeps a copy in `.pipechecker-backups/`.
- [ ] `.github/workflows/release.yml`: a comment saying why a release must not be cancelled half-way, with `# pipechecker: ignore PC016`. Then `pipechecker --all --strict` exits 0.
- [ ] `CHANGELOG.md` under Unreleased, with "If you already use PipeChecker, read this first": SARIF no longer has `fixes`; a baselined cycle whose path was wrong shows once more; CircleCI can report a `requires` name that is not in the workflow; `pipechecker hack` and dashboard saves stop on a settings file with a mistake; `--format sarif` prints nothing when no file could be checked; GitLab results can change because the last parent now wins; a need that an include may define is Info. Commit.

## Verification

1. Each new test is seen failing before its fix. For the CLI cases, `pc-076` shows the old result and the new build the right one, using the exact YAML from the verification table.
2. `cargo fmt -- --check`; `cargo clippy --all-targets -- -D warnings`; clippy and tests with `--lib --no-default-features`; `cargo test --locked`; `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --document-private-items`; `cargo build --release --locked`; `node tests/release_smoke.mjs target/release/pipechecker 0.7.6`; `npm test` in `tests/ui`.
3. Old against new over `~/PipeChecker-Samples` and `tests/fixtures` with `--format json`: every difference is explained by a task above.
4. Dense fixture: SARIF under 80 MiB, and scan time not slower than `pc-076` by more than 5% (seven runs, median).
5. Dashboard opened on a 405-file folder with a broken file and a bad settings file; screenshot checked.
6. **reviewer** agent on the whole diff, then **advisor** and **checker** before calling it done.

## Hand-off

Finish with local commits on `develop`, and report test counts, memory before and after, and anything not done. Then ask the user separately about: unarchiving, pushing, the PR to `main`, a version number (0.8.0 suggested, since SARIF and some results change), and switching on private vulnerability reporting, which only works while the repository is not archived.

**Execution method:** native, in this session, one task after another; Tasks 1–2 and 5–6 share code, so separate workers would collide.

## Decisions made while implementing

- **Setup.** Work in the main checkout on `develop`, no worktree. Why: project CLAUDE.md says "Always work on the develop branch". If wrong: none, commits are local.
- **Task 1.** Cycles() borrows (&[(&str, &[String])]) instead of owning Strings. Why: no copies for 5,000-job files. If wrong: none, private fn.
- **Task 2.** Circleci::workflows takes &Pipeline (empty for other providers) instead of the text. Why: both auditors need the same guard. If wrong: none, crate-private.
- **Task 2.** In an open-ended workflow an unknown `requires` name is dropped from Job.depends_on, not kept. Why: the page would draw a "missing job" box with no finding behind it. If wrong: a real typo in a matrix workflow is not drawn.
- **Task 2.** A matrix entry answers to `alias:` or its job name, not to `name:`. Why: CircleCI documents alias that way. If wrong: a missing edge, never a false error (open-ended).
- **Task 2.** The same PC004/PC005 message in two workflows is reported once. Why: one mistake read twice is noise, and baselines key on the message. If wrong: the second workflow's name is not shown until the first is fixed.
- **Task 3.** The 11-level limit counts each template's own ancestors, not its place in a chain. Why: with a cache, a position-based limit would make results depend on the order of jobs. If wrong: only files GitLab rejects are read differently.
- **Task 4.** Without a git repository the project is the CI file's own folder, so `../x.yml` there is "outside the project". Why: GitLab only includes files of the same repository. If wrong: another wording of the same Warning.
- **Task 4.** The terminal browser's `S` preview audits with the file's path too. Why: otherwise its before/after counts of PC028 differ from the list it shows. If wrong: none.
- **Task 5.** Write_sarif/write_json take the reports, and `Scan` arrives with Task 6. Why: fields nobody reads yet fail clippy -D warnings. If wrong: none, private to the binary.
- **Task 5.** Text and GitHub output go through the same writer, so `| head` ends with a message and exit 2 there too. Why: the plan names only SARIF, the panic was the same. If wrong: a text run piped to `head` says one extra line on stderr.
- **Task 6.** Detect_provider returns the YAML error instead of UnknownProvider("Not a valid YAML file"). Why: the plan's kind `invalid_yaml` could never appear otherwise, and the old text hid the line. If wrong: a library caller that matches UnknownProvider for broken YAML sees YamlError.
- **Task 6.** An empty selection is status `complete`, policyResult `pass`, with a `reason`. Why: the exit code is 0 there. If wrong: a program that ignores `reason` reads "nothing checked" as a pass.
- **Task 6.** `Scan` carries `reason` and `Style` carries `strict`. Why: both are needed by json-v2. If wrong: none, private to the binary.
- **Task 7.** Listed_file checks the one path against the search's own rules instead of walking the folder. Why: the page asks twice per file, and a walk of 10,000 files each time would be slow. If wrong: a file beyond the 10,000-file limit can be opened although it is not listed.
- **Task 7.** The depth limit is reported only when the first folder below it holds YAML directly. Why: source trees deeper than 8 levels are common and a notice in each would be noise. If wrong: YAML two or more levels below the limit is left out without a word.
- **Task 7.** Several YAML documents in one file count as unreadable only where a CI system would read the file. Why: Kubernetes files are valid YAML and would fill the notice. If wrong: a multi-document pipeline in an unusual place is not named.
- **Task 7.** The settings check for hack is in main.rs before hack::run, and build_scan shows the error for library callers. Why: same result for the user, and hack::run keeps its signature. If wrong: none seen.
- **Task 7.** A dashboard save keeps ml_user_weights too. Why: it was dropped without a word. If wrong: none seen.
- **Task 7.** The folder picker keeps its old 400-file count. Why: it runs on every click, also on a home folder. If wrong: its count (not shown on the page) stops at 400.
- **Task 8.** A file that does not exist yet is written directly, not through a temporary file. Why: there is no old text to lose. If wrong: a crash can leave half of a new baseline.
- **Task 8.** A full disk is an error, not a reason to write directly. Why: writing over the old file would lose both texts. If wrong: none seen.
- **Task 8.** The existing path filter did not pick only the named file (any workflow beside it passed too), so --watch FILE compares the real path. If wrong: none seen.
- **Task 8.** The lost watch after a rename was not reproduced: this Mac's file events do not have the problem, so the test passes on the old code here and only fails there on Linux. If wrong: the Linux fix is unproven until CI runs.
- **Task 8.** `mtime` is in whole seconds, as /api/project sends it. If wrong: two changes in the same second are not told apart.
- **Final.** A job that is listed but not defined is reported only when another job requires it, as in 0.7.6. Why: a new error for every such entry was not asked for. If wrong: a config CircleCI refuses can still pass here.
- **Final.** A file without `jobs:`, or with a merge key under it, never gives "not defined". Why: its jobs can come from elsewhere. If wrong: a missed error in such files.
- **Final.** PolicyResult is `pass` when nothing was selected. Why: same as exit code 0, and `reason` says why. If wrong: a program that reads only policyResult takes an empty run for a check.
- **Final.** Valid YAML of the wrong shape (`jobs: [a]`) has kind `invalid_yaml`. Why: as the plan maps it. If wrong: a slightly misleading word in json-v2.
- **Final.** A mistyped GitLab `needs` is only Info when the file has an `include:`. Why: the plan asks for it. If wrong: a real typo no longer fails the run in such files.
- **Final.** With PC005 switched off the views draw no red loop. Why: the plan asks for it. If wrong: none seen.
- **Final.** GitHub files with tens of thousands of jobs stay slow. Why: the same in 0.7.6. If wrong: a hostile file can hold up a scan.
- **Final.** Windows was read, not run. Why: CI tests on Windows after a push. If wrong: CI on the pull request fails and needs a fix.

## Found and left for later

- A GitLab job that extends 20,000 templates takes about 4 s (0.16 s before).
- The dashboard's backup folder and a dangling settings link can lead a write out of the chosen folder (older behaviour).
- The backup copy of a private (0600) file is readable by others (older behaviour).
- A broken pipeline inside a Helm chart's templates folder is not named as unreadable.
- Two rare CircleCI configs still give a false PC004, as in 0.7.6: a numeric job key, an approval whose `type:` is a parameter.
- A GitLab job that extends a template from an included file still gets the Warning PC003, "has no steps".
- A folder without a settings file keeps the learned weights (`ml_user_weights`) of the folder that was open before it.

## Not proven yet

- The `--watch FILE` fix for Linux: the test never failed on the Mac it was written on. The Linux CI run has to pass.
- Windows: the code was read, and only CI runs it.
- Saves on a real network drive: tested on error codes only.
- GitHub accepting the new SARIF: it is valid against the official schema, but no real upload was tried.
