# Safer by Default (0.7.5) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** PipeChecker 0.7.5 stops printing file contents in the fix preview, points out actions that follow a branch, and makes its own GitHub Action and install paths follow the advice the tool gives.

**Architecture:** Four independent changes on `develop`, each with its own tests, then one release. No new dependency, no change to the secret detector, and no change to any finding an existing rule produces (text, level or line).

**Tech Stack:** Rust 2021 (clap, serde_yaml_ng, regex), bash for the composite Action, GitHub Actions workflows, pre-commit's `rust` hook language.

**Spec:** the "Findings" section below. It records the architecture review given in chat on 2026-12-28 and the user's request: "plan them, and then make a new version and release it in sequentially manner ... implement your findings in a very proper manner."

## Findings (the spec)

| # | Finding | Evidence | Release |
|---|---|---|---|
| C1 | `--fix --fix-dry-run` prints every indented line of the file, hardcoded values included | `src/main.rs:724-727` prints each entry of `FixResult.changes` that starts with two spaces; `fix_content` pushes every line of the file | 0.7.5 |
| C2 | The project's own Action is installed from a moving branch and fetches an unverified, unversioned binary | `README.md:309` says `pipecheck@main`; `action.yml` downloads `releases/latest` with no checksum; no Windows ARM64 mapping | 0.7.5 |
| A1 | An action that follows a branch passes every rule | PC009 fires only when there is no `@` at all (`src/auditors/pinning.rs:107`); 0.7.4 on the README snippet reports no pinning finding | 0.7.5 |
| A3 | No entry for the pre-commit framework | no `.pre-commit-hooks.yaml`; `--install-hook` covers one local repository | 0.7.5 |
| C3 | Findings get their line by text search, so several point at the wrong line | `find_job_line(job, "uses")` returns the job's first `uses:` for every step; `.max(1)` in `src/gui_report.rs:349` shows `L1` | 0.7.6 |
| C4 | Rules are wired by a hand-written if-chain with two switch styles | `src/lib.rs:100-235` | 0.7.7 |
| C5 | Library users compile the terminal UI, dashboard and file watcher; no release profile | `Cargo.toml` has no `[features]` and no `[profile.release]` | 0.7.7 |

## Release sequence

Version numbers are sequential from the published 0.7.4. Each release is one pull request `develop` → `main`, merged only after the user names it, then an annotated tag. 0.7.5 carries four of the seven findings; the work is not finished until 0.7.7.

- **0.7.5, this plan:** C1, C2, A1, A3.
- **0.7.6, own plan written when 0.7.5 is out:** C3. Findings carry the line of their own step (PC009 included); the dashboard's `L1` bug goes away. The line change is announced, because an ignore comment placed above a finding's old line stops matching.
- **0.7.7, own plan written when 0.7.6 is out:** C4 and C5. Gate: the JSON output for every file under `tests/fixtures` is byte-identical before and after.

Held out, with the reason:

- **Trusted publishing** (no stored `NPM_TOKEN` / `CARGO_TOKEN`): the user has to register the repository as a publisher on npmjs.com and crates.io first. A mistake breaks publishing. Offered after 0.7.5.
- **Fresh real-file exam for the secret detector:** needs the user's yes for a crawl.
- **More CI providers, editor integration:** only if asked.

## Global Constraints

- Work on `develop`. Never commit to `main`. Do not push, open a pull request, merge or tag without the step in Task 5 that says so.
- No new crate dependency. `cargo deny` and `cargo audit` stay clean.
- `src/ml/*`, `src/auditors/secret_model.rs`, `src/auditors/trees.rs` and `src/auditors/secrets.rs` are not edited. PC006 scores do not change.
- Existing findings do not move: PC009 keeps its text, level and line. Only the new rules use the new line lookup.
- No existing test is deleted or loosened. A test that counts findings, or embedded sample data that lists them, may gain the new PC031 findings; the report names each such change.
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

### Task 5: Release 0.7.5

**Files:**
- Modify: `CHANGELOG.md`

- [ ] **Step 1: Write the CHANGELOG entry**

`## [0.7.5] - <release date>` with a two-line summary, then:

- A first paragraph for people already using the Action: on `pipecheck@main` they get the new install script as soon as this is merged, and a PC031 note on that line once 0.7.5 is out; nothing fails because of it.
- Fixed (C1). Added (PC031 with its measured volume, PC032, the Action's `version` input and output and its checksum check, `SHA256SUMS`, the pre-commit entry). Changed (install instructions name a release; this repository's own workflows pin `dtolnay/rust-toolchain` to a commit).
- The Rattle note now under Unreleased moves into this section under a heading that says it is in the repository only, not in the program.
- Limits: a checksum published beside the binary shows a damaged or partly swapped download, not a compromised release; PC031 matches a fixed list of branch names; PC009 still reports the job's first `uses:` line (fixed in 0.7.6).

- [ ] **Step 2: Full local check, one command at a time**

```bash
cargo fmt -- --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo doc --no-deps --document-private-items
```

Then the dashboard tests as CI runs them, and `cargo package --list | grep -E "docs_pin|action_install|pre-commit"` (expected: no output).

- [ ] **Step 3: Independent review**

The reviewer agent reads `git diff origin/main...develop`. Fix what it finds that is real; re-run Step 2. Then the checker agent does the final read-only pass.

- [ ] **Step 4: Push and open the pull request**

`git push origin develop`, then `gh pr create --base main --head develop --title "Release 0.7.5: safer by default"`. Wait for every check, the three-system `action` job included.

- [ ] **Step 5: Ask the user once, for the merge and the tag together**

Name the pull request by number. Say that the tag publishes 0.7.5 to npm and crates.io, and that a crates.io version cannot be removed or replaced afterwards. Do not merge or tag without the answer.

- [ ] **Step 6: Tag and publish**

After the merge: `git fetch origin`, annotated tag `v0.7.5` on the merge commit, `git push origin v0.7.5`. Watch the Release workflow to the end.

- [ ] **Step 7: Verify what was published**

- `gh release view v0.7.5 --json assets --jq '.assets[].name'` lists 6 binaries and `SHA256SUMS`.
- `npm view pipechecker version` and `cargo search pipechecker --limit 1` show 0.7.5 (npm can lag a few minutes).
- `install.sh` run locally with `IN_VERSION=v0.7.5` against the real release prints `verified`, and the installed binary prints `pipechecker 0.7.5`.
- `gh workflow run action-smoke.yml --ref main`, then watch it: green on all three systems.
- `pre-commit try-repo https://github.com/Ayyankhan101/PipeChecker pipechecker --ref v0.7.5 --all-files` in the scratch repository behaves as in Task 4.

- [ ] **Step 8: Bring `develop` level with `main`** if the project's usual flow needs it, update the memory notes (released version, what is stale on this Mac), and write the 0.7.6 plan.
