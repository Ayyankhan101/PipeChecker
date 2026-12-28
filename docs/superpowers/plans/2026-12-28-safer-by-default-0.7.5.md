# Safer by Default (0.7.5) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** PipeChecker 0.7.5 stops printing file contents in the fix preview, points out actions that follow a branch, makes its own GitHub Action and install paths follow the advice the tool gives, puts findings on the right line, and tidies how rules and the library are wired.

**Architecture:** Eight changes on `develop`, each with its own tests and review, then one release. No new dependency and no change to the secret detector's scores. Until Task 5 no existing finding changes; Task 5 changes the line of step-level findings and nothing else about them; Task 6 must leave the output byte-identical.

**Tech Stack:** Rust 2021 (clap, serde_yaml_ng, regex), bash for the composite Action, GitHub Actions workflows, pre-commit's `rust` hook language.

**Spec:** the "Findings" section below. It records the architecture review given in chat on 2026-12-28 and the user's request: "plan them, and then make a new version and release it in sequentially manner ... implement your findings in a very proper manner."

## Findings (the spec)

| # | Finding | Evidence | Release |
|---|---|---|---|
| C1 | `--fix --fix-dry-run` prints every indented line of the file, hardcoded values included | `src/main.rs:724-727` prints each entry of `FixResult.changes` that starts with two spaces; `fix_content` pushes every line of the file | 0.7.5 |
| C2 | The project's own Action is installed from a moving branch and fetches an unverified, unversioned binary | `README.md:309` says `pipecheck@main`; `action.yml` downloads `releases/latest` with no checksum; no Windows ARM64 mapping | 0.7.5 |
| A1 | An action that follows a branch passes every rule | PC009 fires only when there is no `@` at all (`src/auditors/pinning.rs:107`); 0.7.4 on the README snippet reports no pinning finding | 0.7.5 |
| A3 | No entry for the pre-commit framework | no `.pre-commit-hooks.yaml`; `--install-hook` covers one local repository | 0.7.5 |
| C3 | Findings get their line by text search, so several point at the wrong line | `find_job_line(job, "uses")` returns the job's first `uses:` for every step; `.max(1)` in `src/gui_report.rs:349` shows `L1` | 0.7.5 |
| C4 | Rules are wired by a hand-written if-chain with two switch styles | `src/lib.rs:100-235` | 0.7.5 |
| C5 | Library users compile the terminal UI, dashboard and file watcher; no release profile | `Cargo.toml` has no `[features]` and no `[profile.release]` | 0.7.5 |

## Release

One release, 0.7.5, the next number after the published 0.7.4. It carries all seven findings. The first version of this plan spread them over 0.7.5, 0.7.6 and 0.7.7; on 2026-12-28 the user asked for "a released new version with all of the things that we discussed to add in it", so Tasks 5 to 8 were added and the release became Task 9.

Left out, with the reason:

- **Trusted publishing** (no stored `NPM_TOKEN` / `CARGO_TOKEN`): the user has to register the repository as a publisher on npmjs.com and crates.io with their own logins.
- **Fresh real-file exam for the secret detector:** it is a crawl of public files and changes nothing in the program. The user's approval covers commit, push and release, not a crawl.
- **More CI providers, editor integration:** agreed as "only if users ask".

## Global Constraints

- Work on `develop`. Never commit to `main`. Only Task 9 pushes, opens the pull request, merges and tags.
- No new crate dependency. `cargo deny` and `cargo audit` stay clean.
- `src/ml/*`, `src/auditors/secret_model.rs` and `src/auditors/trees.rs` are not edited. `src/auditors/secrets.rs` is edited only in Task 5, and only where a finding's line is looked up. PC006 scores and verdicts do not change.
- Tasks 1 to 4: existing findings do not move (PC009 keeps its text, level and line). Task 5 changes the line of step-level findings, PC009 included, and nothing else about them.
- No existing test is deleted or loosened, with three named exceptions, each listed in the task's report: a test that counts findings, or embedded sample data that lists them, may gain the new PC031 findings; Task 5 corrects an expected line that described the old wrong line; Task 5 removes `find_job_value_line` (added in Task 2) together with that helper's own tests.
- Test values must not look like real credentials (GitHub push protection blocks token-shaped strings). Use plain words such as `value-that-must-not-print`.
- `cargo fmt -- --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` pass at the end of every task.
- One build or test job at a time on this laptop.
- Rule codes: PC024 stays retired. The new codes are PC031 and PC032.
- User-facing text is plain English, no emoji beyond the ones the surrounding output already uses.

## Review Focus

1. A file with Windows line endings, or with no final newline, goes through the fix preview: the line numbers printed are the file's real line numbers. (Task 1)
2. `uses: actions/checkout@MAIN`, `uses: "owner/repo@main"`, and a job-level `uses: owner/repo/.github/workflows/x.yml@main`: each is flagged once. `uses: owner/repo@v4`, a 40-character commit, `./local`, `docker://alpine:3.20` and `${{ matrix.action }}` are not flagged by default. (Task 2)
3. A short commit such as `@a1b2c3d` is not a full pin: it gets PC032 when PC032 is on, and never PC031. (Task 2)
4. The Action is pinned to a commit or a branch, not a tag: it installs the latest release and says so. `version: 0.7.5` without the `v` works; `version: banana` stops with a clear message. (Task 3)
5. `SHA256SUMS` exists but does not list the downloaded file, or lists a different hash: the Action fails and does not fall back to building from source. (Task 3)
6. A job-level ignore comment keeps working after lines move; a comment right above the offending step now works too. (Task 5)
7. A script line that starts with `uses:` or `image:` inside `run: |` is script text: `--fix` neither rewrites it nor reports it. (Task 8)
8. The library builds with `default-features = false` and pulls none of clap, ratatui, crossterm, notify. (Task 7)

---

### Task 1: The fix preview prints only the lines it changes

**Files:**
- Modify: `src/fix.rs` (add two functions next to `fixed_text`)
- Modify: `src/main.rs:706-741` (the `--fix` branch; it exits before any audit runs)
- Test: `src/fix.rs` unit tests; `tests/real_user_test.rs`

**Interfaces:**
- Produces: `pub fn changed_lines(content: &str, result: &FixResult) -> Vec<(usize, String)>`: the 1-based line number and the new text (leading whitespace trimmed) of every line where `fixed_text(content, result)` differs from `content`.
- Produces: `pub fn warnings(result: &FixResult) -> Vec<String>`: the text of each warning entry in `result.changes`, without the leading spaces and the `⚠️` marker.

- [ ] **Step 1: Write the failing tests**

In `src/fix.rs` tests:

```rust
#[test]
fn changed_lines_lists_only_what_the_fix_rewrites() {
    let src = "jobs:\n  build:\n    env:\n      DB_PASSWORD: value-that-must-not-print\n    steps:\n      - uses: actions/checkout\n      - uses: unknown-org/unknown-action\n";
    let r = fix_content(src);
    let changed = changed_lines(src, &r);
    assert_eq!(changed.len(), 1);
    assert_eq!(changed[0].0, 6);
    assert!(changed[0].1.starts_with("- uses: actions/checkout@"));
    assert_eq!(warnings(&r).len(), 1);
    assert!(warnings(&r)[0].contains("unknown-org/unknown-action"));
}

#[test]
fn changed_lines_keeps_real_line_numbers_with_crlf_and_no_final_newline() {
    let src = "jobs:\r\n  build:\r\n    steps:\r\n      - uses: actions/checkout";
    let r = fix_content(src);
    assert_eq!(changed_lines(src, &r).iter().map(|c| c.0).collect::<Vec<_>>(), [4]);
}
```

In `tests/real_user_test.rs`, using the file's `Proj` helper:

```rust
#[test]
fn fix_preview_and_fix_print_changed_lines_only() {
    let p = Proj::new();
    p.wf(
        "ci.yml",
        "name: CI\non: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    env:\n      DB_PASSWORD: value-that-must-not-print\n    steps:\n      - uses: actions/checkout\n      - run: echo done\n",
    );
    for args in [&["--fix", "--fix-dry-run"][..], &["--fix"][..]] {
        let o = p.run(args);
        let text = format!("{}{}", out(&o), err(&o));
        assert!(!text.contains("value-that-must-not-print"), "{text}");
        assert!(!text.contains("DB_PASSWORD"), "{text}");
        assert!(!text.contains("echo done"), "{text}");
        assert!(text.contains("line 9: - uses: actions/checkout@"), "{text}");
    }
}
```

The dry run leaves the file as it was, so the second pass sees the same unpinned line.

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test --lib fix:: 2>&1 | tail -5` and `cargo test --test real_user_test fix_preview 2>&1 | tail -5`
Expected: compile error for `changed_lines` / `warnings`; with stubs in place the real-user test fails on `value-that-must-not-print`.

- [ ] **Step 3: Implement `changed_lines` and `warnings` in `src/fix.rs`**

`changed_lines` compares `content.split_inclusive('\n')` with the same split of `fixed_text(content, result)`, line endings stripped.

- [ ] **Step 4: Print from them in `src/main.rs`**

Replace the `for change in &result.changes` loop: for each `(n, text)` of `changed_lines` print `  line {n}: {text}`; then for each warning print `  ⚠️  {warning}`. `fix_file` reads the file itself, so read the content once in `main.rs` before calling it (the preview needs the text from before the write).

- [ ] **Step 5: Run the tests**

Run: `cargo test --lib fix:: && cargo test --test real_user_test && cargo test --test coverage_tests fix`
Expected: all pass.

- [ ] **Step 6: Commit**

```bash
git add src/fix.rs src/main.rs tests/real_user_test.rs
git commit -m "fix: the fix preview prints only the lines it changes, never the rest of the file"
```

---

### Task 2: PC031 (action follows a branch) and PC032 (action not pinned to a commit)

**Files:**
- Modify: `src/models.rs` (rule codes, `ALL`, one line-lookup helper)
- Modify: `src/auditors/pinning.rs`
- Modify: `src/config.rs:46-49` (`OFF_BY_DEFAULT`), `src/config.rs:192` (message)
- Modify: `src/main.rs:250` (message), `src/explain.rs` (two entries)
- Modify: `src/gui/index.html:1023` (the `PH` map: `PC031:'action follows a branch'`, `PC032:'action not pinned to a commit'`)
- Modify: `README.md` (lines 146, 259, 275), `docs/PACKAGE_README.md:44`, `docs/START_HERE.md:148`
- Modify: `.github/workflows/*.yml` (Step 7)
- Test: `tests/pinning_refs_test.rs` (new)

**Interfaces:**
- Produces: `rule_codes::MOVING_ACTION_REF = "PC031"`, `rule_codes::ACTION_NOT_SHA = "PC032"`.
- Produces: `Pipeline::find_job_value_line(&self, job_id: &str, key: &str, value: &str, occurrence: usize) -> (usize, usize)`: inside the job's block, the `occurrence`-th (0-based) line whose text, after an optional `- `, starts with `key:` and contains `value`. Falls back to `find_job_line(job_id, key)`.

**Rule definitions:**

- The ref is the text after the last `@` of a step's `uses:` or of a job's `reusable_workflow`. Skip the value when it starts with `./`, starts with `docker://`, contains `${{`, or has no `@` (PC009 already covers that).
- A full commit is 40 hexadecimal characters.
- **PC031**, on by default, severity **Info**. It fires when the ref, lower-cased, is one of: `main`, `master`, `develop`, `dev`, `trunk`, `head`, `latest`, `nightly`, `stable`, `beta`, `canary`, `next`, `edge`. Message: `Job '{job}' uses an action that follows a branch: {uses}`. Suggestion: `Pin it to a release tag, or better a full commit SHA: the branch can change under you, and the new code runs with this job's token.`
  - Why Info and not Warning: the README told people to use `pipecheck@main` with `strict: "true"`, and the Action installs the latest release. A Warning would turn their checks red on the day 0.7.5 comes out, with no change on their side. Info never fails a run. `PC031: warning` in the config raises it. A later release may raise the default, announced one release ahead.
- **PC032**, severity Info, **off by default** (add to `OFF_BY_DEFAULT`). It fires when the ref is not a full commit and PC031 did not fire. Message: `Job '{job}' uses an action pinned to a tag, not a commit: {uses}`. Suggestion: `A tag can be moved to different code. Pin the full commit SHA and keep the tag in a comment, for example: uses: {name}@<40-character commit> # {ref}`.
- Both run where PC009 runs today, inside `auditors::pinning::audit`, so `--no-pinning` and `docker_latest_tag: false` switch them off too.
- A PC031 or PC032 finding for a step carries the line of that step's own `uses:` (`find_job_value_line`, counting repeats of the same value within the job). PC009's line lookup is not touched.

**Volume, measured for the record (it does not decide the level):** with the release binary and `--format json`, count the files under `~/Desktop/PipeChecker-training-workflows/workflows` that get at least one PC031, and the three most flagged actions. Write the count and the total into the module comment of `src/auditors/pinning.rs` and the CHANGELOG.

- [ ] **Step 1: Write the failing tests** in `tests/pinning_refs_test.rs`

A helper `codes(yaml: &str, config: Option<&str>) -> Vec<(String, usize)>` returns `(rule_code, line)` for PC009, PC031 and PC032 findings. It calls `pipechecker::audit_content` with `check_docker_images: true`, then always applies a `Config` with `apply_levels`: the default one for `None` (so off-by-default rules are dropped, as on the command line), otherwise the parsed text. It sorts the result by line, then code, so the order of jobs does not matter.

```rust
const WF: &str = "on: push\njobs:\n  build:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v4\n      - uses: owner/tool@MAIN\n      - uses: \"owner/other@main\"\n      - uses: owner/pinned@0123456789abcdef0123456789abcdef01234567\n      - uses: owner/short@a1b2c3d\n      - uses: ./local\n      - uses: docker://alpine:3.20\n  call:\n    uses: owner/repo/.github/workflows/x.yml@main\n";

#[test]
fn a_branch_ref_is_flagged_once_on_its_own_line() {
    let found = codes(WF, None);
    assert_eq!(found, [("PC031".into(), 7), ("PC031".into(), 8), ("PC031".into(), 14)]);
}

#[test]
fn pc031_is_info_so_strict_runs_do_not_fail() { /* every PC031 issue has Severity::Info */ }

#[test]
fn pc032_is_off_until_asked_and_never_doubles_pc031() {
    let found = codes(WF, Some("rules:\n  PC032: info\n"));
    let pc032: Vec<usize> = found.iter().filter(|f| f.0 == "PC032").map(|f| f.1).collect();
    assert_eq!(pc032, [6, 10]);
    assert_eq!(found.iter().filter(|f| f.0 == "PC031").count(), 3);
}

#[test]
fn the_same_action_twice_gets_two_different_lines() {
    let wf = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: owner/tool@main\n      - run: echo hi\n      - uses: owner/tool@main\n";
    assert_eq!(codes(wf, None), [("PC031".into(), 6), ("PC031".into(), 8)]);
}

#[test]
fn no_pinning_switches_the_new_rules_off() { /* AuditOptions { check_docker_images: false, .. } gives no PC031 */ }

#[test]
fn an_action_without_any_version_is_still_pc009_only() {
    let wf = "on: push\njobs:\n  a:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/setup-node\n";
    let found = codes(wf, Some("rules:\n  PC032: info\n"));
    assert_eq!(found.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["PC009"]);
}
```

In `src/config.rs` tests: `rules:\n  PC032: info\n` parses, `PC033: off` is an unknown code and the message names `PC032`.

In `tests/real_user_test.rs`: a project whose workflow uses `owner/tool@main` and is otherwise clean exits 0 with `--strict`, and its text output names PC031.

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test --test pinning_refs_test 2>&1 | tail -15`
Expected: failures, no PC031 found.

- [ ] **Step 3: Implement** the codes, the helper, the two checks, the config and message changes, and the two `--explain` entries (same shape as the PC030 entry).

- [ ] **Step 4: Run the whole suite**

Run: `cargo test 2>&1 | grep -E "^test result|FAILED|panicked"`
Expected: every line `ok`. Where a test counts findings on a fixture that uses a branch ref, add the PC031 findings to the expected count and list the test in the report. No PC009 expectation changes.

- [ ] **Step 5: Measure the volume** as described above and write the numbers into the module comment.

- [ ] **Step 6: Update the documents**

README rule table and config example, the diagram label (`PC001 … PC032`), `docs/PACKAGE_README.md` and `docs/START_HERE.md` rule counts (31 rules; PC007, PC030 and PC032 off until turned on), the dashboard's `PH` map.

- [ ] **Step 7: Make this repository's own workflows pass PC031**

Run: `target/release/pipechecker .github/workflows --format json | grep -c PC031`
For each flagged action (expected: `dtolnay/rust-toolchain@stable`), pin its current full commit, give the toolchain as an input, and keep the branch name in a comment:

```yaml
      - uses: dtolnay/rust-toolchain@<40-character commit>   # master
        with:
          toolchain: stable
```

Look the commit up with `gh api repos/dtolnay/rust-toolchain/commits/master --jq .sha`. Use the identical line in every workflow, `ci.yml` and `release.yml` included, so the pull request's CI run proves the pin before a release depends on it. Re-run until the count is 0.

- [ ] **Step 8: Run the dashboard tests** (the page changed)

Run: the commands the `dashboard` job of `.github/workflows/ci.yml` runs.
Expected: all pass.

- [ ] **Step 9: Commit**

```bash
git add -A src tests README.md docs .github/workflows
git commit -m "feat: PC031 points out an action that follows a branch, PC032 (opt-in) one not pinned to a commit"
```

---

### Task 3: The Action installs its own version and checks it; releases carry checksums

**Files:**
- Create: `.github/actions/pipecheck/install.sh`
- Modify: `.github/actions/pipecheck/action.yml` (new `version` input, new `version` output; the install step calls the script)
- Modify: `.github/actions/pipecheck/README.md`
- Modify: `.github/workflows/release.yml` (`verify-assets` writes `SHA256SUMS`; `release` attaches it)
- Modify: `.github/workflows/ci.yml` (the `action` job: three systems, one more case)
- Create: `.github/workflows/action-smoke.yml` (run by hand after a release)
- Modify: `Cargo.toml` (`exclude` gains `/tests/action_install_test.rs`)
- Test: `tests/action_install_test.rs` (new, `#![cfg(unix)]`)

**Interfaces:**
- `install.sh` reads only environment variables: `OS_NAME`, `ARCH_NAME`, `RUNNER_TEMP`, `GITHUB_PATH`, `GITHUB_OUTPUT`, `ACTION_REF`, `IN_VERSION`, and `PIPECHECKER_RELEASE_BASE` (tests only: replaces `https://github.com/Ayyankhan101/PipeChecker/releases`).
- In `action.yml` the install step has `id: install` and passes, through `env:` and never inside the script text: `ACTION_REF: ${{ github.action_ref }}`, `ACTION_PATH: ${{ github.action_path }}`, `IN_VERSION: ${{ inputs.version }}`. It runs `bash "$ACTION_PATH/install.sh"`. GitHub's contexts page says of `github.action_ref`: "To make this context work with composite actions, reference it within the `env` context of the composite action."
- The Action's output `version` is `${{ steps.install.outputs.version }}`: the tag that was installed, or `latest`.

**Behaviour of `install.sh`:**

1. Version: `IN_VERSION` if set. It must match `^v?[0-9]+\.[0-9]+\.[0-9]+$`, else exit 1 with `pipecheck: version must look like v0.7.5, got '<value>'`. A missing `v` is added. Otherwise `ACTION_REF` if it matches `^v[0-9]+\.[0-9]+\.[0-9]+$`. Otherwise the latest release, with the line `pipecheck: not pinned to a release tag, installing the latest release`.
2. Download base: `<releases>/download/<tag>` for a version, `<releases>/latest/download` for latest.
3. Asset by `OS_NAME-ARCH_NAME`, as today, plus `Windows-ARM64` → `pipechecker-arm64.exe`.
4. After the binary downloads, fetch `<base>/SHA256SUMS`. If it downloads: the line for the asset must exist and its hash must equal the file's (`sha256sum`, or `shasum -a 256` where that is missing). Otherwise exit 1 with `pipecheck: checksum mismatch for <asset>` or `pipecheck: <asset> is not listed in SHA256SUMS`, and remove the file. If `SHA256SUMS` cannot be downloaded: print `pipecheck: this release has no SHA256SUMS (releases before 0.7.5), the download was not verified` and continue.
5. No asset for the platform, or the binary download fails: `cargo install pipechecker --locked`, with `--version <x.y.z>` when a version was resolved.
6. On success append the folder to `GITHUB_PATH`, write `version=<tag or latest>` to `GITHUB_OUTPUT`, and print `pipecheck: installed <asset> (<tag or latest>, verified|not verified)`.

- [ ] **Step 1: Write the failing tests** in `tests/action_install_test.rs`

Each test builds a fake release folder in a temp dir (`download/v9.9.9/<asset>` holding a small shell script, and optionally `SHA256SUMS`), runs `bash .github/actions/pipecheck/install.sh` with `PIPECHECKER_RELEASE_BASE=file://<dir>`, `OS_NAME` / `ARCH_NAME` set for the host (`Linux`/`macOS`, `X64`/`ARM64`), and temp files for `RUNNER_TEMP`, `GITHUB_PATH` and `GITHUB_OUTPUT`.

- `a_matching_checksum_installs_and_says_verified`: exit 0, output has `verified`, the `GITHUB_PATH` file names the folder, the `GITHUB_OUTPUT` file has `version=v9.9.9`, the installed file equals the asset.
- `a_wrong_checksum_fails_and_leaves_no_binary`: exit 1, output has `checksum mismatch`, the destination file does not exist.
- `an_asset_missing_from_the_list_fails`: exit 1, output has `is not listed in SHA256SUMS`.
- `a_release_without_sums_installs_and_says_not_verified`: exit 0, output has `not verified`.
- `the_version_input_wins_over_the_ref_and_accepts_no_v`: `IN_VERSION=9.9.9`, `ACTION_REF=v1.0.0` installs from `download/v9.9.9`.
- `a_tag_ref_is_used_when_no_version_is_given`: `ACTION_REF=v9.9.9`.
- `a_branch_or_commit_ref_means_latest`: `ACTION_REF=main`, asset under `latest/download/`, output has `not pinned to a release tag`, `GITHUB_OUTPUT` has `version=latest`.
- `a_bad_version_stops_with_a_clear_message`: `IN_VERSION=banana`, exit 1, output has `version must look like v0.7.5`.

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test --test action_install_test 2>&1 | tail -12`
Expected: fail, the script does not exist.

- [ ] **Step 3: Write `install.sh`, wire `action.yml`**

`set -euo pipefail`. Quote every variable. The script passes `bash -n` and, if installed, `shellcheck`.

- [ ] **Step 4: Run the tests**

Run: `cargo test --test action_install_test`
Expected: 8 passed.

- [ ] **Step 5: Checksums in `release.yml`, in the job that gates every publish**

`release`, `publish-npm` and `publish-crates` all need `verify-assets`, so a failure there stops all three. In `verify-assets`, right after the download step and before anything changes the files:

```yaml
      - name: Write SHA256SUMS
        shell: bash
        run: |
          set -euo pipefail
          cd npm
          sha256sum pipechecker-* > "$RUNNER_TEMP/SHA256SUMS"
          cat "$RUNNER_TEMP/SHA256SUMS"
          test "$(wc -l < "$RUNNER_TEMP/SHA256SUMS")" -eq 6
      - uses: actions/upload-artifact@v7
        with:
          name: checksums
          path: ${{ runner.temp }}/SHA256SUMS
          if-no-files-found: error
```

The file is written outside `npm/`, so it does not enter the npm package. In `release`, add a second download (`name: checksums`, `path: artifacts`) before "Create GitHub release"; `files: artifacts/*` then attaches it.

Dry run, locally: six dummy files named like the assets in a temp `npm/`, the script body run with `sha256sum` (or `shasum -a 256` aliased to it), expected six lines and exit 0; five files, expected exit 1.

- [ ] **Step 6: Extend the CI `action` job**

Run it on `ubuntu-latest`, `windows-latest` and `macos-15` (the checksum tool differs on each). Add a case that uses the local action with `version: v0.7.4`, then asserts `pipechecker --version` prints `0.7.4` and the action's `version` output is `v0.7.4`. That exercises the versioned download and the "no SHA256SUMS" path against a real release on all three systems.

- [ ] **Step 7: Add `action-smoke.yml`**

`on: workflow_dispatch` only, `permissions: contents: read`, a `timeout-minutes`, one job on the same three systems:

```yaml
      - uses: actions/checkout@v7
      - id: pc
        uses: Ayyankhan101/PipeChecker/.github/actions/pipecheck@v0.7.5
        with:
          path: tests/fixtures/github/valid.yml
      - shell: bash
        env:
          GOT: ${{ steps.pc.outputs.version }}
        run: test "$GOT" = "v0.7.5" && pipechecker --version | grep -F "0.7.5"
```

It is the only proof that a real tag-pinned use resolves its own tag, and it can run only once the tag exists (Task 5). `tests/docs_pin_test.rs` (Task 4) keeps its two version strings in step with the crate version.

- [ ] **Step 8: Check the workflows with the tool itself**

Run: `cargo run --quiet -- .github/workflows`
Expected: no error, no PC031.

- [ ] **Step 9: Commit**

```bash
git add .github Cargo.toml tests/action_install_test.rs
git commit -m "feat: the Action installs the release it is pinned to and checks its SHA-256; releases publish SHA256SUMS"
```

---

### Task 4: pre-commit entry, pinned install instructions, version 0.7.5

**Files:**
- Create: `.pre-commit-hooks.yaml`
- Modify: `README.md` (around line 300-316), `docs/START_HERE.md:90-98`, `.github/actions/pipecheck/README.md`
- Modify: `Cargo.toml` (version, `exclude` gains `/tests/docs_pin_test.rs` and `/.pre-commit-hooks.yaml`), `Cargo.lock`, `package.json`
- Test: `tests/docs_pin_test.rs` (new)

**`.pre-commit-hooks.yaml`:**

```yaml
- id: pipechecker
  name: PipeChecker
  description: Check CI/CD pipeline files (GitHub Actions, GitLab CI, CircleCI) before a commit
  entry: pipechecker
  args: [--all]
  language: rust
  pass_filenames: false
  files: '^(\.github/workflows/[^/]+\.ya?ml|\.gitlab-ci\.ya?ml|\.circleci/config\.ya?ml)$'
```

**Document changes:**

- Every `pipecheck@main` becomes `pipecheck@v0.7.5`. Next to the first one: the tag also decides which PipeChecker release is installed; for the strictest setup pin the full commit and set `version: v0.7.5`. One line for people already on `@main`: 0.7.5 shows them a PC031 note on that line, and it does not fail their run.
- The Action README's inputs table gains `version`, `format` and `baseline` (the last two exist and are missing there), lists the `version` output, and its `actions/checkout@v4` becomes `@v7` like the main README.
- README gains the pre-commit snippet:

```yaml
repos:
  - repo: https://github.com/Ayyankhan101/PipeChecker
    rev: v0.7.5
    hooks:
      - id: pipechecker
```

with one line saying the first run builds PipeChecker from source and needs Rust.

- [ ] **Step 1: Write the failing test** in `tests/docs_pin_test.rs`

```rust
const DOCS: &[&str] = &[
    "README.md",
    "docs/START_HERE.md",
    ".github/actions/pipecheck/README.md",
    ".github/workflows/action-smoke.yml",
];

#[test]
fn install_instructions_name_this_version_and_no_branch() {
    let tag = format!("v{}", env!("CARGO_PKG_VERSION"));
    for doc in DOCS {
        let text = std::fs::read_to_string(doc).unwrap();
        assert!(!text.contains("pipecheck@main"), "{doc} tells users to follow a branch");
        for (i, _) in text.match_indices("pipecheck@") {
            let rest = &text[i + "pipecheck@".len()..];
            assert!(rest.starts_with(&tag), "{doc}: Action pinned to something other than {tag}");
        }
    }
    let readme = std::fs::read_to_string("README.md").unwrap();
    assert!(readme.contains(&format!("rev: {tag}")), "README pre-commit snippet is not at {tag}");
    let smoke = std::fs::read_to_string(".github/workflows/action-smoke.yml").unwrap();
    assert!(smoke.contains(&format!("= \"{tag}\"")), "action-smoke.yml expects another version");
}

#[test]
fn the_pre_commit_entry_matches_the_files_pipechecker_reads() {
    let hooks = std::fs::read_to_string(".pre-commit-hooks.yaml").unwrap();
    let files = hooks.lines().find_map(|l| l.trim().strip_prefix("files: ")).unwrap().trim_matches('\'');
    let re = regex::Regex::new(files).unwrap();
    for hit in [".github/workflows/ci.yml", ".github/workflows/release.yaml", ".gitlab-ci.yml", ".circleci/config.yml"] {
        assert!(re.is_match(hit), "{hit}");
    }
    for miss in ["docs/ci.yml", ".github/dependabot.yml", "src/main.rs"] {
        assert!(!re.is_match(miss), "{miss}");
    }
}
```

- [ ] **Step 2: Run it and see it fail**

Run: `cargo test --test docs_pin_test 2>&1 | tail -8`
Expected: fails on `pipecheck@main` and on the missing hooks file.

- [ ] **Step 3: Make the changes**, including the version bump to `0.7.5` in `Cargo.toml` and `package.json`, then `cargo build` to refresh `Cargo.lock`.

- [ ] **Step 4: Run the test**

Run: `cargo test --test docs_pin_test`
Expected: 2 passed.

- [ ] **Step 5: Commit**

```bash
git add .pre-commit-hooks.yaml README.md docs/START_HERE.md .github/actions/pipecheck/README.md .github/workflows/action-smoke.yml Cargo.toml Cargo.lock package.json tests/docs_pin_test.rs
git commit -m "feat: pre-commit entry; install instructions pin the Action to this release; version 0.7.5"
```

- [ ] **Step 6: Try the hook for real** (pre-commit reads the repository's `HEAD`, so this comes after the commit)

In a scratch git repository holding a staged `.github/workflows/bad.yml` (a job that `needs:` a job that does not exist):

Run: `pre-commit try-repo /Users/mac/projects/PipeChecker pipechecker --all-files`
Expected: the hook fails and names the missing job. Replace the file with a valid workflow: the hook passes. In a repository with no pipeline file the hook is skipped. If the entry needs a change, fix it in a new commit.

---

### Task 5: A finding carries the line of its own step

**Files:**
- Create: `src/lines.rs` (pure functions over the source text; `pub mod lines;` in `src/lib.rs`, `#[doc(hidden)]`)
- Modify: `src/models.rs` (four `Pipeline` methods; remove `find_job_value_line` from Task 2)
- Modify: `src/auditors/pinning.rs`, `deprecated.rs`, `injection.rs`, `artifacts.rs`, `credentials.rs`, `secrets.rs` (location lookups only)
- Modify: `src/gui_report.rs` only if a test shows it still needs it
- Test: `src/lines.rs` unit tests; `tests/step_lines_test.rs` (new)

**Scope:** GitHub Actions only. GitLab CI and CircleCI findings keep exactly the lines they have today. For another provider each new method returns what its call site computes today: `step_line` returns `find_job_line(job_id, key)`, `step_entry_line` and `job_entry_line` return `find_job_line(job_id, parent)`, and `top_entry_line` returns `(0, 0)` (today's `find_line("  KEY")` never matches). If a check that runs for other providers passes a different hint today (`artifacts.rs` passes `"uses:"`), keep that exact call for the non-GitHub branch.

**Why the old lookup is wrong:** `find_job_line(job, "uses")` looks for a line whose text starts with `uses:`. A step written `- uses: x` starts with `- `, so it never matches, and every step of the job gets the same line. `find_line("  KEY")` for a workflow-level `env:` entry can never match (the line is trimmed first), so those findings have line 0 and the dashboard shows `L1`.

**Interfaces (`src/lines.rs`):**

```rust
/// 1-based (first, last) line of each item of the `steps:` list of job `job_id`, in order.
/// Empty when the job, or a block-style `steps:` list in it, cannot be found.
pub fn step_spans(source: &str, job_id: &str) -> Vec<(usize, usize)>;

/// 1-based (line, column) of the first line in `first..=last` that is the key `key`
/// (the line's text, after an optional `- `, starts with `key:`).
pub fn key_in(source: &str, first: usize, last: usize, key: &str) -> Option<(usize, usize)>;

/// Like `key_in`, for `key` nested one level under `parent:` inside `first..=last`
/// (an entry of `env:` or `with:`): more indented than `parent`, before the block of `parent` ends.
pub fn entry_in(source: &str, first: usize, last: usize, parent: &str, key: &str) -> Option<(usize, usize)>;
```

Rules for `step_spans`: the job's header line is found with `job_header` (added to `src/models.rs` by Task 2's fix round): under the top-level `jobs:` key, at the indent of its first child, never by the first matching line in the file (a trigger `on: release:`, an `outputs:` key or a `workflow_dispatch` input can carry the job's name). Move `job_header` into `src/lines.rs`. For GitHub Actions `find_job_line` uses it too, so job-level findings of such files land on the job; other providers keep today's search. Inside it, `steps:` is the first line at any deeper indent whose text is exactly `steps:` (a trailing comment is allowed). The list's items are the following lines whose first non-space text is `- ` (or a lone `-`) at one same indent, the indent of the first such line; an item ends on the line before the next item, and the list ends at the first non-blank, non-comment line indented less than the items. Blank and comment lines never start or end an item. Lines inside a block scalar are more indented than the items, so `- uses: fake` inside `run: |` is not an item. `steps: [...]` on one line gives an empty result.

**Interfaces (`Pipeline`, `src/models.rs`):**

```rust
/// Line of `key:` in step `step_index` (0-based) of job `job_id`; if the step has no such key, the step's first line.
/// Falls back to `find_job_line(job_id, key)` when the provider is not GitHub Actions or the number of step
/// spans differs from the number of parsed steps of that job.
pub fn step_line(&self, job_id: &str, step_index: usize, key: &str) -> (usize, usize);

/// Line of the entry `key` under `parent:` (`env` or `with`) in that step; falls back to `step_line(job_id, step_index, parent)`.
pub fn step_entry_line(&self, job_id: &str, step_index: usize, parent: &str, key: &str) -> (usize, usize);

/// Line of the entry `key` under the job's own `parent:` block (not inside its steps); falls back to `find_job_line(job_id, parent)`.
pub fn job_entry_line(&self, job_id: &str, parent: &str, key: &str) -> (usize, usize);

/// Line of the entry `key` under the top-level `parent:` block. GitHub Actions: falls back to the line of `parent:`.
/// Other providers: `(0, 0)`, as today.
pub fn top_entry_line(&self, parent: &str, key: &str) -> (usize, usize);
```

**Call sites to move** (each loop over `job.steps` becomes `.iter().enumerate()`):

| File | Today | Becomes |
|---|---|---|
| `pinning.rs` PC009 (both), PC031, PC032 for a step | `find_job_line(job, "uses")` / `find_job_value_line` | `step_line(job, i, "uses")` |
| `pinning.rs` PC031, PC032 for a job-level `uses:` | `find_job_value_line` | `find_job_line(job, "uses")` |
| `deprecated.rs:80,96` | `find_job_line(job, "run")` | `step_line(job, i, "run")` |
| `deprecated.rs:118`, `artifacts.rs:20,44`, `secrets.rs:998` (PC023) | `find_job_line(job, "uses")` or `"uses:"` | `step_line(job, i, "uses")` |
| `injection.rs:112` | `find_job_line(job, field)` | `step_line(job, i, field)` |
| `credentials.rs:120` (PC030) | `find_job_line(job, "steps")` | `step_line(job, i, "uses")` of the checkout step it reports |
| `secrets.rs:295` | `find_line("  KEY")` | `top_entry_line("env", key)` |
| `secrets.rs:334` | `find_job_line(job, "env")` | `job_entry_line(job, "env", key)` |
| `secrets.rs:363` | `find_job_line(job, "env")` | `step_entry_line(job, i, "env", key)` |
| `secrets.rs:389,404` | `find_job_line(job, "run")` | `step_line(job, i, "run")` |
| `secrets.rs:430` | `find_job_line(job, "with")` | `step_entry_line(job, i, "with", k)` |
| `secrets.rs:543,557` (nested `with` values) | `find_job_line(job, "with")` | `step_line(job, i, "with")` (pass the step index down) |

`find_job_value_line` has no caller left: delete it and its tests.

**`secrets.rs` is edited for locations only.** The diff there may touch nothing but the `let (line, col) = ...` lines, the loop headers that gain an index, and the parameter that carries the step index. `hardcoded_secret_verdict`, the filters and the thresholds are not touched. `tests/ml_secret_test.rs` and `tests/secrets_test.rs` prove the scores and the verdicts are the same.

- [ ] **Step 1: Write the failing tests**

`src/lines.rs` unit tests, one per rule above: a workflow with `on: release:` and a job named `release` (the job's steps, and a job-level PC011, are found on the job, not on the trigger); three plain steps; a step whose first key is `name:`; blank and comment lines between steps; a `run: |` block holding `- uses: fake`; `steps: [{uses: a/b}]` gives empty; a second job with its own steps; Windows line endings; a job id that is a prefix of another (`build` and `build-docs`); `entry_in` finds `KEY:` under `env:` and does not find the same key name under a later `with:`.

`tests/step_lines_test.rs`, with a helper `at(yaml, code) -> Vec<usize>` (lines of the findings with that code, sorted; default config applied):

```rust
const WF: &str = "\
on: push
env:
  TOP_PASSWORD: K7mQ2vX9pL4tR8wN3cB6hJfZs5dYa1Ge
jobs:
  build:
    runs-on: ubuntu-latest
    env:
      JOB_PASSWORD: K7mQ2vX9pL4tR8wN3cB6hJfZs5dYa1Ge
    steps:
      - uses: actions/checkout@v4
      # a comment between steps

      - name: second
        uses: owner/unpinned
        with:
          registry: ghcr.io
          password: K7mQ2vX9pL4tR8wN3cB6hJfZs5dYa1Ge
      - run: |
          echo one
          - uses: fake/step
        env:
          STEP_PASSWORD: K7mQ2vX9pL4tR8wN3cB6hJfZs5dYa1Ge
      - uses: owner/tool@main
";
```

(`K7mQ2vX9pL4tR8wN3cB6hJfZs5dYa1Ge` is the value `tests/ml_secret_test.rs` already uses. Checked with 0.7.4 on this exact file: all four are flagged, scores 0.95 to 0.96, and today's lines are 0, 7, 15 and 7.)

- `at(WF, "PC009") == [14]`
- `at(WF, "PC031") == [23]`
- `at(WF, "PC006") == [3, 8, 17, 22]`
- through the dashboard's report (`gui_report::build_report`, called the way its own tests call it): the PC006 finding for `TOP_PASSWORD` has line 3, where the dashboard showed `L1`
- the same file with `\r\n` endings gives the same lines
- a flow-style job (`steps: [{uses: owner/unpinned}]`) still reports PC009 with a line inside the file (`>= 1`), and does not panic
- a GitLab fixture and a CircleCI fixture from `tests/fixtures`: the full list of `(code, line)` is the same as on the commit before this task. Record the expected lists in the test from a run on the base commit.
- a property test (`proptest` is a dev-dependency): for 1 to 8 steps `- uses: owner/aN` (no version), the PC009 lines are strictly increasing and line `k` of the file holds `owner/a{k}`.
- a job-level `# pipechecker: ignore PC009` comment still silences every PC009 of that job, and a comment placed directly above the offending step now silences that step's finding.

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test --test step_lines_test 2>&1 | tail -20`
Expected: the line assertions fail (today: the job header line, or 0).

- [ ] **Step 3: Implement `src/lines.rs`, the four `Pipeline` methods, and move the call sites**

- [ ] **Step 4: Run the whole suite**

Run: `cargo test 2>&1 | grep -E "^test result|FAILED|panicked"`
Expected: every line `ok`. A test that expected the old line of a step-level finding gets the real line; list each one in the report with the old and the new value. No message, level or count changes.

- [ ] **Step 5: Compare against the base on real files**

With the release binary of the base commit and of this commit, dump `--format json` for every file under `tests/fixtures` and under `~/PipeChecker-Samples` (if it exists) into two scratch folders. Per file, take the findings without their `line` and `column`, sort both lists, and compare: they are identical (same findings, same text; the printed order may differ where it depends on the line). List how many findings changed line, and check 10 of them by eye against the file: the new line holds the thing the finding is about.

- [ ] **Step 6: Run the dashboard tests** (they read finding lines)

Run: the commands of the `dashboard` job in `.github/workflows/ci.yml`. Correct an expected line only if it was the old wrong one; list it.

- [ ] **Step 7: Commit**

```bash
git add -A src tests
git commit -m "fix: a finding about a step, or about one env or with entry, carries that line and not the job's"
```

---

### Task 6: One table for the rules and one for the checks

**Files:**
- Create: `src/rules.rs` (`pub mod rules;` in `src/lib.rs`)
- Modify: `src/lib.rs:95-235` (the if-chain becomes a loop), `src/auditors/mod.rs`
- Modify: `src/models.rs` (`rule_codes::ALL`), `src/config.rs` (`OFF_BY_DEFAULT`, the unknown-code message), `src/main.rs:250` (message)
- Test: `tests/rule_table_test.rs` (new)

**Interfaces:**

```rust
// src/rules.rs
pub struct RuleInfo {
    pub code: &'static str,
    /// The rule's short name, as `--explain` shows it.
    pub title: &'static str,
    /// Left out of the results until the config gives the code a level.
    pub off_by_default: bool,
}
/// Every rule a finding can carry, in code order. PC024 is retired and absent.
pub const RULES: &[RuleInfo];
pub fn rule(code: &str) -> Option<&'static RuleInfo>;
/// "PC001 to PC032, without PC024": built from RULES for error messages.
pub fn known_codes_text() -> String;

// src/auditors/mod.rs
pub struct Check {
    pub name: &'static str,
    /// Providers it runs for; empty means all.
    pub providers: &'static [Provider],
    pub enabled: fn(&AuditOptions) -> bool,
    pub run: fn(&Pipeline, &AuditOptions) -> Result<Vec<Issue>>,
}
/// The checks `audit_content` runs, in this order.
pub const CHECKS: &[Check];
```

- `CHECKS` lists today's checks in today's order with today's conditions, one row each: syntax, dag, secrets, timeout, permissions, include (GitLab), schema, concurrency, artifacts, injection (GitHub), credentials (GitHub), matrix (GitHub), pinning, deprecated, cost. `audit_content_and_suppressed` becomes a loop over it. The run-history path (PC025) stays as it is.
- `rule_codes::ALL` and `config::OFF_BY_DEFAULT` keep their names and types and are built from `RULES` (a `const` loop, or a `static` built once). The two "known codes" messages come from `known_codes_text()`.
- `title` is taken from the heading each rule has in `src/explain.rs` today.
- The two config styles (`timeout_validation: false` and `PC011: off`) both keep working exactly as today. This task does not merge them.

**Gate, fixed before the change:** the output is byte-identical. Before the first edit, build the release binary and dump, for every file under `tests/fixtures` and `~/PipeChecker-Samples` (if it exists): `--format json`, `--format sarif`, and `--format json --no-pinning`, plus `--format json` with a config that sets `timeout_validation: false`, `PC011: off` and `PC032: info`. Take the "before" dumps twice and `diff -r` them first: they must already be identical (checked on 0.7.4: JSON and SARIF carry no time). After the change, the same dumps are identical byte for byte (`diff -r` prints nothing).

- [ ] **Step 1: Write the failing tests** in `tests/rule_table_test.rs`

- `RULES` codes are unique, sorted, all of the form `PC` + three digits, and do not contain `PC024`.
- `rule_codes::ALL` equals the codes of `RULES`; `OFF_BY_DEFAULT` equals the codes with `off_by_default` (`PC007`, `PC030`, `PC032`).
- `known_codes_text() == "PC001 to PC032, without PC024"`.
- Every `RULES` code has an `--explain` entry, and its `title` is that entry's heading.
- Every `rule_code` on a finding from any file under `tests/fixtures` is in `RULES`.
- `CHECKS` names, in order, are exactly the fifteen above.
- A config with an unknown code is refused and the message contains `known_codes_text()`.

- [ ] **Step 2: Take the "before" dumps**, then run the tests and see them fail (no `rules` module).

- [ ] **Step 3: Implement.**

- [ ] **Step 4: Run the suite, then the gate**

Run: `cargo test 2>&1 | grep -E "^test result|FAILED|panicked"`, then the "after" dumps and `diff -r before after`.
Expected: all `ok`; `diff` prints nothing. If it prints anything, the task is not done.

- [ ] **Step 5: Commit**

```bash
git add -A src tests
git commit -m "refactor: one table lists the rules and one the checks; output unchanged"
```

---

### Task 7: The library builds without the apps; release profile

**Files:**
- Modify: `Cargo.toml` (`[features]`, optional dependencies, `[[bin]]` and `[[example]]` `required-features`, `[profile.release]`)
- Modify: `src/lib.rs` (module gates), `src/why/mod.rs` (`student` gate)
- Modify: `.github/workflows/ci.yml` (`lint` job: two more commands)
- Modify: `README.md` or `docs/PACKAGE_README.md` (one short "as a library" note), the crate docs at the top of `src/lib.rs`

**Design:**

- One feature, `app`, on by default: `default = ["app"]`, `app = ["dep:clap", "dep:ratatui", "dep:crossterm", "dep:notify"]`. Those four dependencies become `optional = true`.
- Behind `#[cfg(feature = "app")]`: the modules `gui`, `gui_ops`, `gui_proof`, `gui_report`, `hack`, `tui`, and `why::student` (its 2.1 MB weights serve only the dashboard's Try it tab). `artifact_trace` and `graph_dump` stay in the core (`why::model` uses `graph_dump::fnv1a`).
- `[[bin]] name = "pipechecker"` gets `required-features = ["app"]`; so does every example or test target that uses a gated module (`examples/values_report.rs`, `tests/tui_test.rs`, and any other the compiler names).
- With default features nothing changes for anyone: `cargo install pipechecker`, the npm binary and `cargo test` build exactly what they build today.
- A library user writes `pipechecker = { version = "0.7.5", default-features = false }` and compiles serde, serde_yaml_ng, serde_json, petgraph, thiserror and regex only.

**Release profile, decided by measurement fixed here:** measure the size of `target/release/pipechecker` on this Mac and the wall time of `pipechecker ~/PipeChecker-Samples --format json > /dev/null` (median of 5 runs) at three settings: (a) today, (b) `strip = true`, (c) `strip = true`, `lto = "thin"`, `codegen-units = 1`. Keep `strip = true` if (b) is at least 5% smaller than (a). Keep the `lto` and `codegen-units` pair only if (c) is at least 5% smaller than (b) and not slower than (a) by more than 5%. `panic` is not changed. Write the three sizes and times into the CHANGELOG entry.

- [ ] **Step 1: Write the failing check**

Run: `cargo check --lib --no-default-features 2>&1 | tail -5`
Expected today: it builds everything (there is no feature yet), so first add the feature list with nothing gated and see `cargo tree -e normal --no-default-features | grep -c -E "ratatui|crossterm|notify|clap"` print a number above 0.

- [ ] **Step 2: Implement the feature and the gates**

- [ ] **Step 3: Verify**

```bash
cargo check --lib --no-default-features
cargo clippy --lib --no-default-features -- -D warnings
cargo tree -e normal --no-default-features | grep -c -E "ratatui|crossterm|notify|clap"    # expected: 0
cargo test --lib --no-default-features 2>&1 | grep -E "^test result|FAILED"
cargo test 2>&1 | grep -E "^test result|FAILED|panicked"                                   # default features: as before
cargo doc --no-deps --document-private-items
```

- [ ] **Step 4: Measure and set the release profile** as described; then `node tests/release_smoke.mjs target/release/pipechecker <version in Cargo.toml>` passes.

- [ ] **Step 5: Check the package the registry will build**

Run: `cargo package --locked --allow-dirty 2>&1 | tail -5`
Expected: `Verifying pipechecker ...` then `Finished`. (It builds the packed crate with default features, so a missing file or a wrong gate shows here and not after the tag.)

- [ ] **Step 6: CI and the note.** Add the two `--no-default-features` commands (`cargo check --lib`, `cargo clippy --lib ... -D warnings`) to the `lint` job in `ci.yml`. Add `cargo build --release --locked` as a step of the `test` matrix job, so a release-profile or feature-gate failure shows on the pull request on all three systems and not after the tag. Write the library note.

- [ ] **Step 7: Commit**

```bash
git add -A Cargo.toml Cargo.lock src .github/workflows/ci.yml README.md docs/PACKAGE_README.md
git commit -m "build: the library builds without the terminal UI, dashboard and watcher (feature app, on by default); release profile"
```

---

### Task 8: The fixer leaves script text alone

**Files:**
- Modify: `src/fix.rs` (`fix_content`)
- Test: `src/fix.rs` unit tests

**Why:** `fix_content` treats every line whose text starts with `uses:`, `image:` or `container:` as a workflow key, also inside a `run: |` block. There it rewrites script text, or prints it in an "Unknown action" warning. Found by the Task 1 review; it is older than this plan.

**Behaviour:** a line that opens a block scalar is one whose text, after an optional `- `, is `key:` followed by `|` or `>`, then optional `+`, `-` and one digit in any order, then nothing but an optional comment. Its key column is the line's indent, plus 2 when the line starts with `- `. Every following line that is blank, or indented more than the key column, is the scalar's content, up to the first non-blank line that is not. `fix_content` copies content lines unchanged: no fix, no warning, not counted. A plain multi-line value with no `|` or `>` is not handled; say so in the doc comment.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn text_inside_a_block_scalar_is_never_fixed_or_reported() {
    let src = "jobs:\n  build:\n    steps:\n      - run: |\n          uses: actions/checkout\n          image: node:latest\n          uses: unknown-org/unknown-action\n\n          container: node:latest\n        env:\n          A: b\n      - uses: actions/checkout\n";
    let r = fix_content(src);
    assert_eq!(r.fixed, 1);
    assert!(r.warnings.is_empty());
    assert_eq!(changed_lines(src, &r).iter().map(|c| c.0).collect::<Vec<_>>(), [12]);
}

#[test]
fn block_scalar_forms_are_all_recognised() {
    for opener in ["run: |", "run: >", "run: |-", "run: >+", "run: |2", "run: |-2", "run: | # note", "script: |"] {
        let src = format!("job:\n  {opener}\n    uses: actions/checkout\n  image: node:latest\n");
        let r = fix_content(&src);
        assert_eq!(r.fixed, 1, "{opener}");
        assert_eq!(changed_lines(&src, &r).iter().map(|c| c.0).collect::<Vec<_>>(), [4], "{opener}");
    }
}

#[test]
fn a_value_that_only_contains_a_pipe_does_not_open_a_block() {
    let src = "steps:\n  - run: echo a | cat\n  - uses: actions/checkout\n";
    assert_eq!(changed_lines(src, &fix_content(src)).iter().map(|c| c.0).collect::<Vec<_>>(), [3]);
}
```

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test --lib fix:: 2>&1 | tail -12`
Expected: the first two fail (`fixed` is 3 or more, warnings not empty).

- [ ] **Step 3: Implement** in `fix_content`. `lines` keeps one entry per input line.

- [ ] **Step 4: Run the tests**

Run: `cargo test --lib fix:: && cargo test --test coverage_tests fix && cargo test --test real_user_test`
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add src/fix.rs
git commit -m "fix: --fix leaves text inside a block scalar alone (a script line that starts with uses: is not an action)"
```

---

### Task 9: Release 0.7.5

The controller runs this task. The user said on 2026-12-28: "Don't ask for my clarification for push, commit or release. Do it. You have the approval. Just make sure you have done checking and testing the right way." So the push, the pull request, the merge, the tag and the publish go ahead once Steps 2 and 3 are clean.

**Files:**
- Modify: `CHANGELOG.md`

- [ ] **Step 1: Write the CHANGELOG entry**

`## [0.7.5] - <release date>` with a two-line summary, then:

- A first paragraph, "If you already use PipeChecker", with what can look different after the update:
  - Findings about a step, or about one `env:` or `with:` entry, now carry that line. An ignore comment placed above a finding's old line no longer matches, so that finding comes back (a Warning then fails a `--strict` run). A comment on the job, or `ignore-file`, is not affected.
  - PC031 is new and on by default at Info level. It never fails a run. People on `pipecheck@main` see it on that line.
  - On `pipecheck@main` the new install script is in use as soon as this is merged.
  - Library users: `FixResult` has two more public fields (`lines`, `warnings`); code that builds it by hand needs them. The terminal UI, dashboard and file watcher are now behind the default feature `app`.
- Fixed: the fix preview (C1), the block-scalar fix (Task 8), the line of step-level findings and the dashboard's `L1` (C3).
- Added: PC031 with its measured volume, PC032, the Action's `version` input and output and its checksum check, `SHA256SUMS`, the pre-commit entry, the `app` feature.
- Changed: install instructions name a release; this repository's workflows pin `dtolnay/rust-toolchain` to a commit; the rule and check tables (no change in output); the release profile, with the three measured sizes and times.
- The Rattle note now under Unreleased moves into this section under a heading that says it is in the repository only, not in the program.
- Limits: a checksum published beside the binary shows a damaged or partly swapped download, not a compromised release; PC031 matches a fixed list of branch names; real step lines are for GitHub Actions only, GitLab CI and CircleCI findings keep the lines they had; `--fix` still prints the `uses:` value of an action it does not know.

- [ ] **Step 2: Full local check, one command at a time**

```bash
cargo fmt -- --check
cargo clippy --all-targets -- -D warnings
cargo clippy --lib --no-default-features -- -D warnings
cargo test
cargo doc --no-deps --document-private-items
cargo build --release --locked
cargo package --locked
```

Then the dashboard tests as CI runs them, `node tests/release_smoke.mjs target/release/pipechecker 0.7.5`, `target/release/pipechecker .github/workflows` (no error, no PC031), and `cargo package --list | grep -E "docs_pin|action_install|pre-commit"` (expected: no output).

- [ ] **Step 3: Independent review**

The whole-branch review reads `git diff origin/main...develop` together with the ledger's deferred items. Fix what is real in one wave; re-run Step 2. Then the checker agent's final read-only pass, then the advisor.

- [ ] **Step 4: Push and open the pull request**

`git push origin develop`, then `gh pr create --base main --head develop --title "Release 0.7.5: safer by default"`. Wait for every check, the three-system `action` job and the release build included. A red check is fixed on `develop` and pushed again; nothing is merged red.

- [ ] **Step 5: Merge**

`gh pr merge <number> --merge`. If the tool refuses the merge, do not retry and do not go around it: tell the user the pull request number and that it is ready.

- [ ] **Step 6: Tag and publish**

`git fetch origin`, annotated tag `v0.7.5` on the merge commit of `main`, `git push origin v0.7.5`. Watch the Release workflow to the end. If a job fails after the tag, report it with the log; do not move or delete the tag without the user.

- [ ] **Step 7: Verify what was published**

- `gh release view v0.7.5 --json assets --jq '.assets[].name'` lists 6 binaries and `SHA256SUMS`.
- `npm view pipechecker version` and `cargo search pipechecker --limit 1` show 0.7.5 (npm can lag a few minutes).
- `install.sh` run locally with `IN_VERSION=v0.7.5` against the real release prints `verified`, and the installed binary prints `pipechecker 0.7.5`.
- `gh workflow run action-smoke.yml --ref main`, then watch it: green on all three systems.
- `pre-commit try-repo https://github.com/Ayyankhan101/PipeChecker pipechecker --ref v0.7.5 --all-files` in the scratch repository behaves as in Task 4.

- [ ] **Step 8: Bring `develop` level with `main`** if the project's usual flow needs it, and update the memory notes (released version, what is stale on this Mac, what stayed out and why).
