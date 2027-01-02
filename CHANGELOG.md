# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.7.11] - 2027-01-02

Many findings on CircleCI and GitLab CI files were wrong, because these rules followed what is true on GitHub. Nothing
changes for GitHub Actions. On public files, the files with at least one warning or error:

| | 0.7.10 | 0.7.11 |
|---|---|---|
| CircleCI, 2,021 files | 1,681 (83%) | 295 (15%) |
| GitLab CI, 1,904 files | 1,035 (54%) | 839 (44%) |

**Quieter**

- PipeChecker applies YAML merge keys (`<<: *defaults`) in GitLab CI and CircleCI files, as both services do. It said
  that a job had no steps (PC003), no executor (PC027) or no timeout (PC011) when these came from an anchor.
- PC009 no longer asks for a version on a CircleCI step such as `save_cache`: 9,487 findings. A step has no version, and
  that of an orb is written once, under `orbs:`.
- PC001 accepts a GitLab CI file with an `include:`, and a CircleCI config whose workflows run only approvals and
  jobs of orbs that it names under `orbs:`. Their jobs are defined elsewhere.
- PC003 is Info, not a warning, for a GitLab CI job without a script in a file with an `include:`. The script can be in
  the included file, and the advice now says so.
- PC027 accepts `executor:` and `macos:` in a CircleCI job, and its advice names them.
- PC010 no longer takes the name in `executor: {name: win/default}` for a Docker image. In GitLab CI and CircleCI files
  it also leaves out an image with a variable or a parameter in the last part of its name, such as `app$TAG`, because
  the value can hold the tag. A plain `$CI_REGISTRY_IMAGE` never holds one and is still reported.

**Louder.** What a merge key brings in is now checked as well: images, variables, the `needs` of a GitLab CI job, and in
CircleCI the entries of a workflow and the inputs of a step. No baseline has these findings yet.

- A `needs` or `requires` in an anchor that names a job that does not exist is an Error (PC004), as is a circle
  (PC005), so a run that passed can now fail without any option. None of the saved files has one.
- The others are warnings, which fail a run with `--strict`. On the same files: 188 more on images without a fixed
  version (PC010), and 35 on credentials (PC006). Those are in 2 files that keep them in an anchor, and each job that
  uses it is reported.
- The finding is on the job that uses the anchor, so a comment that silences it goes above that job.
- A `<<` at the top level of a file brings in top-level keys, and an unknown one is listed (PC026, Info).

Known limit: a key that the job has itself always wins over a merged one. GitLab lets the merge win when the key is
written before the `<<`, which 7 of the 1,904 files do.

No message changes, so a baseline stays valid, and in the Rust library no function changes its signature. The pipeline
from `parsers::parse` now holds what the merge keys bring in, and `executor: {name: x}` gives the image `executor:x`, as
`executor: x` already did.

## [0.7.10] - 2027-01-02

Four rules reported things that were right, and a file that starts with a byte order mark could not be read. On 3,413
public GitHub workflows, the findings go from 12,025 to 11,280, and the files with at least one warning or error from
1,091 (32%) to 1,008 (30%).

**Quieter**

- PC017 accepts a cache key with an expression that reads one of these: the output of a step or a job, `github.run_id`,
  `github.run_number`, or a name whose last part, after a dot, `_` or `-`, is a word for a hash, such as `github.sha` or
  `env.TOOL_SHA256`. It also accepts `hashfiles` in lower case, as GitHub does. That was 421 of its 587 findings. A key
  with only a version or the name of the runner is still reported.
- PC011 accepts a `timeout-minutes` that is an expression, a fraction or a number in quotes, such as
  `${{ matrix.timeout }}`, `7.5` or `'30'`. It said that such a job had no timeout: 71 findings.
- PC021 leaves out a workflow whose one trigger is `workflow_call`: 243 findings. `github.workflow` is the name of the
  calling workflow there, so the group that PC021 suggests would be the caller's own.
- PC008 reports an undeclared variable once per step, not once for every place in the step that reads it.

**Louder.** A file that starts with a byte order mark, which some Windows editors write, was refused as invalid YAML
("more than one document"). It is now checked, so it can have findings. The same goes for `.pipecheckerrc.yml`. When
PipeChecker writes the file (`--fix`, or a comment that silences a finding), the mark stays in front.

### Fixed
- PC033 was slow on a workflow with many jobs that need each other: a chain of 1,000 jobs took 10 seconds and now takes
  0.3.

Results on 3,925 saved GitLab CI and CircleCI files are the same as with 0.7.9. No message changes, so a baseline stays
valid. In the Rust library no function changes its signature; the `source` of a pipeline from `parsers::parse` no longer
holds the mark.

## [0.7.9] - 2027-01-01

Two new checks for GitHub Actions, for mistakes that GitHub does not report, and one piece of wrong advice removed. On
3,412 public GitHub workflows, the files with at least one warning or error go from 1,110 (33%) to 1,091 (32%).

**Louder.** These are new warnings. No baseline has them yet, so they can fail a check with `--strict`. The pre-commit
hook runs with `--strict` on all workflows, so one finding in any of them stops the commit.

- PC033: an expression reads `steps.x`, `needs.x` or `inputs.x`, and there is no such step, needed job or input. GitHub
  puts an empty value there and says nothing. Found in 10 of the 3,412 workflows, and in 9 of 1,416 others that were not
  used to design it; every finding was read by hand. Names chosen while the workflow runs (`steps[matrix.id]`) and
  `matrix.x` are not checked.
- PC034: an `if:` with text outside its `${{ }}`, such as `if: ${{ a }} || ${{ b }}`, is always true. Found in 1 and 2
  files of the same two sets.
- PC026 also reports a job or step key that is one letter away from a real one, such as `timeout-minute:`. GitHub does
  not run such a file. No key in the 4,828 workflows sets it off.

To turn a rule off, set `PC033: off` or `PC034: off` under `rules:` in `.pipecheckerrc.yml`. 0.4.10 to 0.7.8 refuse a
config file that names these two codes (exit code 2, unknown rule code). If an older copy reads the same file (an Action
on an older tag, a cargo or npm copy, the git hook), update that copy first, or silence the one finding with
`# pipechecker: ignore PC033`, which older versions accept.

**Quieter**

- PC010 no longer says that an image has no tag when its name ends in an expression, such as `${{ matrix.image }}`: the
  value can hold the tag. That was 52 of its 128 findings.

GitHub's documentation says that a job can read only the jobs in its own `needs:`. Real runs show that an `if:` can also
read the jobs that those jobs need. PC033 accepts both, in every expression. So if GitHub does give an empty value for
such a job in a `run:` or `env:`, PC033 does not report it.

Nothing changes for GitLab CI and CircleCI files. The Rust library gains the two rule codes and the module
`auditors::expressions`; no function in it changes its signature. The title of PC026 is now "Unknown key".

### Changed
- This repository's own `retry.yml` no longer restarts a run that a newer run replaced. The two runs cancelled each
  other.

## [0.7.8] - 2027-01-01

PipeChecker 0.7.7 gave wrong advice on new GitHub Actions syntax, and one rule ignored a choice the author had made. On
3,412 public GitHub workflows, the files with at least one warning or error go from 1,543 (45%) to 1,110 (33%).

**Quieter**

- PC016 no longer reports a concurrency group that says `cancel-in-progress: false`: that is a choice, and the right
  one for a deploy. It no longer reports `queue: max` either, because GitHub rejects it together with
  `cancel-in-progress: true`. That was the advice in 502 of the 572 files it flagged.
- PC016 on a group that says nothing about it is now an Info note instead of a warning. It no longer fails a run with
  `--strict`, and a folder run and the GitHub annotations show it only with `--verbose`. `PC016: warning` under `rules:`
  in `.pipecheckerrc.yml` makes it a warning again. Its message has changed, so a baseline does not know it: write the
  baseline again if you raise it to a warning.
- PC009 no longer reports `uses: $/path`, GitHub's way to name an action in the same repository, which cannot have a
  version. `--fix` no longer lists it as an unknown action.
- PC026 knows the top-level key `cache-mode`.
- The advice of PC021 (no concurrency group) now says to use `false` if a run must finish, such as a deploy.

**Louder**

- PC019 also reports version 3 of `actions/upload-artifact` and `actions/download-artifact`, except the `-node20` builds
  for Enterprise Server. GitHub
  [shut them down](https://blog.github.com/changelog/2024-04-16-deprecation-notice-v3-of-the-artifact-actions/) on 30
  January 2025, so a run that uses them on github.com fails. The new warning is in no baseline yet, so it fails a check
  with `--strict`. On Enterprise Server they still work: `PC019: info` makes the rule a note, and a
  `# pipechecker: ignore PC019` comment silences one place.

Nothing changes for GitLab CI and CircleCI files, and the Rust library API is the same.

### Added
- `ml/rule_census.py` counts what each rule reports on a folder of real workflows and compares it with the last version.
  It is now a step before every release.

## [0.7.7] - 2026-12-31

An outside engineering review of 0.7.6 found wrong results for CircleCI and GitLab, SARIF that does not follow its
schema, and places where PipeChecker left something out without saying so. These are fixed here.

**If you already use PipeChecker, read this first.**

- CircleCI: each workflow is now checked on its own. A PC005 or PC004 error that came from mixing two workflows, an
  `approval` step, an orb job or a `name:` is gone. New: a `requires` name that is not in its workflow is reported as
  PC004, also when a job with that name exists in another workflow. Not checked any more: the `requires` names of a
  workflow that has a matrix, a `<< parameter >>`, a merge key, a job group or a job used twice, because CircleCI makes
  up names there that the file does not show. A misspelled name in such a workflow was an error and is now silent.
- GitLab: `extends` now works as GitLab does it. The last parent wins (it was the first), mappings are merged, lists are
  replaced, and a parent's own `extends` is followed. Findings about images, scripts and time limits can change.
- GitLab: a job named in `needs` that is not in the file is an Info note instead of an error when the file has an
  `include:`, because an included file may define it. Info notes are hidden in a folder run and in the GitHub format
  unless you add `--verbose`. `PC004: error` under `rules:` in `.pipecheckerrc.yml` makes it an error again.
- GitLab: variables that a job gets through `extends` are now checked too, so PC006 can report values it did not see
  before. With `--strict` such a warning fails the run.
- SARIF results no longer have `fixes`: what was there broke the schema. The advice is now the second line of the message.
- `--format sarif` prints nothing when no file could be checked. An empty report, uploaded, would close the
  repository's alerts. The upload step of your workflow then fails because it has no report. When only some files could
  not be checked, the report is written without results for them, and an upload can close their alerts.
- A circular dependency whose path was printed wrongly has a new message, so a baseline shows it once more.
- `pipechecker hack` and a save in the dashboard stop on a settings file with a mistake. `hack` ended with exit code 0
  and used the default settings; it now ends with 2.
- A report that cannot be written (a closed pipe, a full disk) ends with exit code 2 and one line on stderr.
- A file that is not YAML now says where it breaks. The text was `Unknown provider: Not a valid YAML file`.
- Rust library: text that is not YAML gives `PipecheckError::YamlError` (it was `UnknownProvider`), `audit_file` looks up
  local includes from the place of the file (it was the current folder), and `fix_file` replaces the file instead of
  writing into it. Building needs Rust 1.85 or newer.

`--format json` keeps its shape, and exit codes 0, 1 and 2 keep their meaning.

### Added

- `--format json-v2`: one object for one file or many, with `status` (`complete`, `partial` or `failed`),
  `policyResult`, the counts, and every file that could not be checked with the reason.
- The text report says how many files could not be checked, `--format github` annotates each of them, and SARIF lists
  them as notifications.
- SARIF carries the list of rules with their help text.
- The dashboard finds up to 10,000 YAML files and shows them 400 at a time with **Load more**. It names the files it
  could not read, and says when the settings file has a mistake. It used to stop at 400 files without a word.
- `/api/audit` takes the file's `path`, `/api/project` takes `after`, and `/api/save` takes `mtime`: a file that
  changed since it was read is not written over.
- PC028 has two new messages: a local include outside the project, and an include with a wildcard or a variable, which
  is not checked.

### Changed

- SARIF and JSON are written piece by piece. On 500 files with 10,500 findings the SARIF run needs about 22 MB of
  memory instead of 157 MB.
- `--fix`, `--write-baseline`, the dashboard and the terminal browser replace a file in one step, so a crash or a full
  disk does not leave half of it. Where that is not possible they write into the file as before: a folder nobody may
  add files to, a file with a second name (hard link) or another owner, and a single file mounted into a container.
  Links and permission bits stay as they are; an access list or an extended attribute of the old file is lost. `--fix`
  still makes no backup copy.
- The dashboard reads the same settings file as the command line, also one at the root of the repository, and saves to
  that file. It keeps `ml_user_weights`.
- `SECURITY.md` says which versions get fixes and how to report a problem privately.
- Builds from source need far less disk: dev builds keep only file and line numbers as debug data.

### Fixed

- A circular dependency could be printed with a step that is not in the file, for example `a -> b -> c -> b -> c -> a`.
- PC028 said that an existing `./file` or `/file` is missing. Local includes are now looked up from the root of the
  repository and from the folder of the CI file. `include:` with a single mapping is read too.
- The dashboard went on with a save when the backup could not be made.
- The dashboard drew the whole file list again after every checked file. With 400 files on a slow computer that took
  most of the time (40 seconds in a test with a slowed processor, now about 2).
- `--watch FILE` watches the folder of the file, so it goes on after an editor replaces the file.
- The README said that the dashboard's Apply fix keeps a copy. The dashboard has no such button any more.

## [0.7.6] - 2026-12-29

Six follow-ups to 0.7.5: a folder run and the GitHub format now say how many Info notes they held back, an ignore
comment above a step covers the whole step, and four smaller corrections.

**If you already use PipeChecker, read this first.**

- GitHub Actions: an ignore comment on the first line of a step, or in the unbroken run of comment lines directly
  above it (for example above `- name:`), now silences that code for every finding in that step. The notes for 0.7.5
  said a comment above `- name:` does not reach the `uses:` or `run:` line below it; that is reversed. This can
  silence more than before: a comment above `- uses: x` that was written for the `uses:` line now also covers a
  finding with the same code on that step's `with:` or `env:` entries. Every place that worked in 0.7.5 still works.
- The text report of several files (a folder, `--all`, `--diff`) prints one more line after `Total:` when Info notes
  were not shown, for example `ℹ️  2 info notes not shown. Add --verbose to see them.` With `--format github`, for
  one file or several, the same sentence goes to stderr, after the summary line: `pipechecker: 2 info notes not
  shown. Add --verbose to see them.` It is not printed with `--verbose`, with `--quiet` (so not with `--ci`), or
  when no Info note was held back.
  JSON, SARIF, the text report of a single file and every exit code are unchanged.

### Added

- The line that counts Info notes that were not shown (see above). In 0.7.5 a folder run or the Action held back
  every Info note, a PC031 note among them, without saying so.
- The GitHub Action prints the ref it is used at, as its first line: `pipecheck: Action ref 'v0.7.6'`, or
  `pipecheck: Action ref not set`. Only printable ASCII characters of the ref are printed. Which release is
  installed and how it is checked did not change.

### Changed

- An ignore comment on or directly above a step's first line now silences the codes it names in the whole step
  (see above; GitHub Actions only).
- The advice of PC032 no longer speaks of a tag only: "A tag or a branch can be moved to different code, and a short
  commit is not a fixed pin. Pin the full commit SHA and keep the ref in a comment". The message of the finding is
  unchanged, so a baseline keeps matching.
- The README, the start guide, the Action's README and `action.yml`, the smoke test, the crate page and the crate
  docs name `v0.7.6` or `0.7.6`.
- Nothing else in the output changed. 0.7.6 was compared with 0.7.5 on 3,398 files (16 test files, 80 samples, 3,302
  real workflows): 15,169 runs, each saved as stdout and as stderr with the exit code (30,338 files). 25,700 files
  are byte for byte the same, 3,397 SARIF outputs differ only in the version number, and 1,241 JSON outputs with
  PC032 turned on differ only in the advice text. Every file was checked alone four ways: as JSON, as SARIF, as
  JSON with `--no-pinning`, and as JSON with a config. The 96 test and sample files were also checked as text, as
  text with `--strict`, as JSON with `--no-permissions --no-schema`, and as JSON with 13 more configs. The other 41
  runs are 37 of `--explain` and 4 with a config that has an unknown code, an unknown option or a bad level. None
  of the 3,398 files has an ignore comment, and no run is a folder run or uses `--format github`, so the step rule
  and the count line are covered by their own tests, not by this comparison.

### Fixed

- The Python starter workflow (`--init --template python`) pins `pypa/gh-action-pypi-publish` to the commit of its
  release v1.14.3. It used `@release/v1`, a branch.
- The README said that findings appear as annotations on the pull request. Errors and warnings do; an Info note is
  annotated only with `--verbose`.

### Limits

- The count line is in the job log of the Action, not an annotation. pre-commit hides the output of a hook that
  passes, so the line is not seen there.
- A file that has only Info notes is still listed with "No issues found" in the text report of several files; the
  count line after `Total:` is what tells you.
- The step rule is for GitHub Actions files. In a job whose steps cannot be matched to the text (`steps: *name`, a
  flow-style list), the findings of its steps are reported on the job's line, as in 0.7.5, so only a comment on or
  directly above the job's line silences them.
- A `#` line that holds the ignore words counts as a comment line also when it is the last line of the script of
  the step before (`run: |`). It then silences the next step.
- The ignore words are found anywhere on a line, also inside a quoted value. A step whose first line holds them, for
  example `- name: "# pipechecker: ignore PC031 later"`, now has that code silenced in the whole step; in 0.7.5
  only a finding on that line was.
- A finding about a job that PipeChecker places on a line inside a step is silenced by a comment above that step.
  This happens to PC020, and to PC025 with `--run-history`, when a step written above the job's own
  `timeout-minutes:` has a line that starts with `timeout-minutes:` (the step's own key, or a `with:` input of that
  name).

## [0.7.5] - 2026-12-28

Safer by default: the GitHub Action checks what it downloads, the instructions name a release in place of a branch, a
new rule points at actions that follow a branch, findings about a step carry the step's own line, and the fix preview
prints only the lines it would change.

**If you already use PipeChecker, read this first.**

- In GitHub Actions files a finding about a step (an action, a script, a `with:` or `env:` entry) now carries the line
  it is about. On 3,302 real workflow files, 2,076 findings moved to another line; nothing else about them changed.
  An ignore comment silences a finding when it is on the finding's line, or in the unbroken run of comment
  lines directly above it, or the same for the job's key line. So a comment that sat above the old line may no longer
  match, and a Warning that was quiet can come back and fail a run under `--strict`. Move the comment directly above
  the line the finding now names. A comment above `- name:` does not silence a finding on the `uses:` or `run:` line
  below it: put it above that line. A comment above the job's key line keeps working for every finding in the job.
- GitHub Actions: when a job has the name of a trigger, an input or an `outputs` key, a comment above that other key
  no longer silences the job. Put it above the job.
- CircleCI: when an earlier key (`commands:`, `executors:`, `orbs:`, `parameters:`, a workflow) carries the name of a
  job, a comment above the real job now silences that job's findings. Those findings can still be reported on the
  earlier key's line (see Limits), and a comment there still silences them.
- PC031 is new and on by default. It is an Info, so it never fails a run, with or without `--strict`. A baseline made
  with 0.7.4 keeps working.
- **Where you see PC031.** It is in the JSON output, in SARIF as a `note` result, in the dashboard, and in the text
  report of a single file. Like every Info, it is not shown in the text report of several files (a folder, `--all`,
  the pre-commit hook), nor with `--format github`, which is the Action's default, unless you add `--verbose`; then it
  is a `notice` annotation. `--quiet` hides it in the text report and with `--format github`, not in JSON or SARIF.
  To see it in the text report of several files and in the Action's annotations, raise it: `PC031: warning` under
  `rules:` in `.pipecheckerrc.yml` (`--quiet` hides a Warning too). As a Warning it fails a run under `--strict`,
  and the pre-commit hook runs with `--strict`.
- If you upload SARIF to GitHub code scanning: findings that moved to another line can be closed and opened again
  as new alerts.
- A config file that names `PC031` or `PC032` is refused by 0.4.10 to 0.7.4 (exit code 2, unknown rule code); older
  releases ignore the entry. If the same `.pipecheckerrc.yml` is also read by an older copy (a `cargo install` or npm
  copy on another machine, or the git hook from `--install-hook`, which runs the installed `pipechecker`), update
  that copy first.
- If your workflow uses `Ayyankhan101/PipeChecker/.github/actions/pipecheck@main`, you get the new install script as
  soon as this release is merged. On `@main` it installs the latest release: 0.7.4 (no PC031, `verified=false`) until
  0.7.5 is published, then 0.7.5, which finds that `@main` line as PC031. With the Action's default `format: github`
  you see it only when you add `args: --verbose`. Name the release: `@v0.7.5`.

### Added

- **PC031, an action follows a branch** (Info, on by default). `uses: owner/repo@main` runs whatever that branch
  holds on the day of the run, with the job's token. Steps and reusable workflows at job level are covered. Not
  judged: local actions (`./x`), `docker://` images, references with `${{ ... }}`, and a `uses:` with no ref (that is
  PC009). On 3,301 real workflow files it reports 319 findings in 168 files (5.1%); one more file of the 3,302 is not
  valid YAML. Raise it with `PC031: warning` under `rules:` in `.pipecheckerrc.yml`, or turn it off with `PC031: off`.
- **PC032, an action is not pinned to a full commit** (Info, off by default; turn it on with `PC032: info`). It
  reports a `uses:` whose ref is not a 40-character commit: a tag, a short commit, or a branch that PC031 does not
  name. The same references as for PC031 are not judged. A branch that PC031 names is reported as PC031, never as
  both. On the same 3,301 files it would report 6,289 findings in 1,147 files (34.7%), which is why it is off.
- `--no-pinning`, and `docker_latest_tag: false` in the config file, switch off PC031 and PC032 together with the
  other pinning checks.
- The GitHub Action has a `version` input and two outputs, `version` and `verified`. Without the input it installs
  the release named by the tag it is pinned to (`pipecheck@v0.7.5` installs 0.7.5); pinned to a branch or a commit it
  installs the latest release and says so. `version: 0.7.5` without the `v` works; a value that is not a version
  stops the step with a message.
- The Action checks the SHA-256 of the binary it downloads against the release's `SHA256SUMS` file.
  - A wrong hash, or a binary the list does not name, fails the step. It does not fall back to building from source.
  - If `SHA256SUMS` cannot be downloaded for any reason other than "this release has none" (a network error, a
    server error), the step fails too.
  - Releases before 0.7.5 have no `SHA256SUMS`: the Action says the download was not verified and sets
    `verified=false`.
  - When there is no prebuilt binary for the runner, or the binary itself cannot be downloaded, the Action builds
    from source with `cargo install --locked`, as before, and sets `verified=false`.
  - A Windows ARM64 runner now gets the prebuilt `pipechecker-arm64.exe`. Before, the Action built from source
    there.
- Every release from this one on carries a `SHA256SUMS` file for its six binaries.
- A [pre-commit](https://pre-commit.com) entry (`.pre-commit-hooks.yaml`): add the repository with `rev: v0.7.5` and
  the hook `pipechecker`. It runs `pipechecker --all --strict` when a pipeline file is in the commit, so Warnings
  stop the commit too; `args: [--all]` in your own config makes it stop on errors only. pre-commit builds the tool
  from source on the first run. By pre-commit's own documentation it installs Rust for that if it is not there; that
  was not tried here.
- The crate has a feature, `app`, on by default. It holds the command line, the terminal UI, the dashboard and the
  file watcher. A program that only wants the checks writes
  `pipechecker = { version = "0.7.5", default-features = false }` and does not compile clap, ratatui, crossterm or
  notify. Without the feature the modules `gui`, `gui_ops`, `gui_proof`, `gui_report`, `hack` and `tui` and the
  `pipechecker` binary are not built. `cargo install pipechecker` and the npm package build what they built before.
- Library: new public items. The module `rules` (`RULES`, `RuleInfo`, `rule`, `known_codes_text`,
  `known_codes_short`); the module `lines` (hidden from the docs, no stability promise); `fix::fix_source` and
  `fix::changed_lines`; `Pipeline::step_line`, `step_entry_line`, `job_entry_line` and `top_entry_line`; the codes
  `rule_codes::MOVING_ACTION_REF` and `rule_codes::ACTION_NOT_SHA`; `auditors::Check` and `auditors::CHECKS`.

### Changed

- The README, the start guide and the Action's own README name a release (`pipecheck@v0.7.5`) where they named
  `@main`. A test fails when one of them falls behind the version in `Cargo.toml`.
- Library: `FixResult` has two more public fields. `lines` is the new text of every line of the input, and
  `warnings` is what could not be fixed. Code that builds a `FixResult` by hand, or destructures it without `..`,
  must add them. The changed lines with their numbers come from `fix::changed_lines`.
- Library: `rule_codes::ALL` holds the two new codes and `config::OFF_BY_DEFAULT` holds PC032, and
  `Pipeline::find_job_line` looks for a GitHub Actions job under the top-level `jobs:` key (see Fixed).
- Inside the program one table lists the rules (code, title, off by default) and one lists the checks and when each
  runs. This did not change the output: before and after were compared on 3,398 files (16 test files, 80 samples,
  3,302 real workflows), 3,394 of them byte for byte and 4 as sorted lines, because the order of their findings
  already differed from run to run (see Fixed). All of them were compared as JSON and SARIF, and as JSON also with
  `--no-pinning` and with a config file; the 96 test and sample files were compared as text too. `--format github`
  was not compared.
- The released binary is built with `strip = true`, `lto = "thin"` and `codegen-units = 1`. Measured on an Apple
  silicon Mac: 12,359,744 bytes before, 11,081,920 with `strip` alone (10.3% smaller), 9,224,064 with all three
  (25.4% smaller than before). Checking 80 sample workflow files as JSON took 167 ms before (two readings), 165 and
  167 ms with `strip` (two readings), and 168 to 174 ms with all three (three readings). Each reading is the median
  of 5 runs, and the same binary moves by about 3% between readings. So the binary is a quarter smaller and not
  faster.
- `cargo install pipechecker` can take longer to build than before, because of this release profile; the new
  pre-commit hook builds the same way. The downloads (npm, the GitHub Action, the release page) are not built on
  your machine.

### Fixed

- `--fix` and its preview, `--fix --fix-dry-run`, printed every indented line of the file, so a value in the file
  could land in a terminal or a CI log. They now print only the lines that change, with their line numbers, and the
  warnings. The name of an action PipeChecker does not know is still printed in its warning.
- `--fix` no longer rewrites, or warns about, a line inside a block scalar (`run: |`, `run: >`, and the forms with
  `-`, `+` or an indent number). A script line that starts with `uses:` or `image:` is script text.
- `--fix` no longer turns a bare `dtolnay/rust-toolchain` into `dtolnay/rust-toolchain@stable`: `stable` is a branch,
  which PC031 reports. The line is left alone, with a warning. The Rust starter workflow (`--init --template rust`)
  pins that action to a commit.
- `--fix` that changes nothing now lists the actions without a ref that it does not know. Before, it said that all
  actions were already pinned. It still says so when every action has a ref, even a branch such as `@main` that
  PC031 reports.
- GitHub Actions: findings about a step are placed on the step's line (see the note at the top). Of the 99 PC009
  findings on the 3,302 real files, 12 sat on the action's own line before and all 99 do now; of the 12 hard-coded
  secrets (PC006), none before and all 12 now. Apart from the new PC031 findings, message, code, level and count of
  every finding are unchanged on those files.
- In GitHub Actions files a job is found under the top-level `jobs:` key. Before, another line that carried the
  job's name could be taken for it: on the real files, 75 job-level findings (PC011 48, PC014 16, PC020 7, PC016 4)
  sat on an `outputs:` entry named like the job. They are on the job's own lines now.
- The findings for a workflow-level `env:`, and its values in the dashboard, come in the same order on every run, by
  name. Before, the order could change from run to run: on four sample files the old binary gave 2, 2, 2 and 13
  different outputs in 20 runs, and the new one gives 1 each.
- A secret in a workflow-level `env:` had no line in 0.7.4, so only a file-wide ignore reached it. It is now on its
  entry's line, and a comment above that entry silences it.
- The dashboard showed `L1` for a secret in a workflow-level `env:`, because the finding had no line. It now shows
  the entry's line.

### Limits

- The checksum sits beside the binary in the same release. It shows a damaged or partly replaced download. It does
  not protect against a release that was itself replaced by someone with write access.
- PC031 knows a fixed list of branch names: `main`, `master`, `develop`, `dev`, `trunk`, `head`, `latest`,
  `nightly`, `stable`, `beta`, `canary`, `next`, `edge` (in any letter case). A branch with another name, such as
  `release/v1`, is not reported as PC031; a tag named like one of these is.
- The PC032 advice speaks of a tag, also when the ref is a short commit or a branch.
- The Python starter workflow keeps `pypa/gh-action-pypi-publish@release/v1`, a branch that PC031 does not name.
  PC032 reports it when turned on.
- PC031 is an Info, and an Info is not shown in every kind of run (see "Where you see PC031" at the top). The
  Action's default output and the pre-commit hook do not show it.
- An action with an empty ref (`uses: owner/repo@`) gets no finding from PC009, PC031 or PC032.
- Real step lines are for GitHub Actions only. GitLab and CircleCI findings keep the lines they had: a secret in
  GitLab's top-level `variables:` still has no line, and a CircleCI job-level finding can sit on an earlier key that
  carries the job's name.
- A job whose steps are a YAML alias (`steps: *name`) or a flow-style list (`steps: [...]`) cannot be matched to the
  text step by step, so its step findings are on the job's header line (58 of 8,449 jobs on the real files, in 15
  files, all of them `steps: *name`). In 0.7.4 some of these sat on a key line inside the job.
- A comment above `- name:` does not silence a finding that sits on a later `uses:` or `run:` line of that step.
- `--fix` still does not recognise these as block scalars, as before: a multi-line value written without `|` or `>`,
  an anchor or a tag before the `|` (`run: &a |`), a key with the `|` on the next line, a quoted key that contains
  an escaped quote, and a quoted key with a space before the colon (`"run" : |`).
- pre-commit builds the hook with freshly resolved dependencies, not the ones in this repository's `Cargo.lock`.

### Repository only

- This repository's own workflows pin `dtolnay/rust-toolchain` to a commit. Every pull request that changes code now
  builds the release profile and runs the release smoke test on it on Linux (x64, ARM64) and Windows (x64, ARM64).
  Pull requests into `main` also build both Mac targets and smoke-test the Apple silicon one.
- **Experimental, not in the program:** `experimental/rattle/` holds the secret score (the network and the forest of
  PC006) as two dependency-free Rust files, and the result of building them with Rattle, a research compiler that
  checks proofs. Rattle compiled them unchanged with proofs on, and the scores match the shipped detector on 635 cases
  (to the six decimals it prints; bar 1e-5). Limits: the verdict is about memory safety, not about the scores being
  right; only the score is there, not the exact rules; Rattle runs on x86-64 Linux only and is not maintained. The
  released program is still built with Rust, and the crate excludes the folder. See `experimental/rattle/README.md`.

## [0.7.4] - 2026-12-26

The secret check (PC006) flags a bare UUID or hex value when its name says credential, raises fewer false alarms on
database addresses, and the dashboard's experiment dialog has a Try it tab.

### Added

- The dashboard's experiment dialog has a second tab, **Try it**, with two modes.
  - **Run it** runs the experiment's small model on a line you type, through `POST /api/student` (at most 4,000
    characters; the text is not stored), and draws its hashed features, its 128 hidden units and its eight answers.
    Limits: both models missed their quality gates, an answer under the confidence bar from validation is marked unsure,
    and the big model cannot read new text (its fine-tuned weights were not saved), so its recorded answer appears only
    for the five recorded log excerpts.
  - **Teach it** shows how distillation works. A big-model answer, recorded or set with sliders, is softened by a
    temperature, and a toy learns it step by step, together with a label. Limits: the toy is 8 adjustable scores, not
    the small model; its loss is the training loss without the class weights; nothing it learns changes any model. It
    runs in the page.

### Changed

- The small model's int8 weights are now in the binary (they add 2.1 MB), only for the **Try it** tab. `pipechecker why`
  does not use them. The big model is still not in the program.
- The dashboard has a calmer look: a neutral background, white cards with soft shadows, an indigo accent, underlined
  tabs and more space, in light and in dark. The experiment dialog also uses plain words in place of machine-learning
  terms ("learned numbers" for parameters, "mismatch score" for loss, "expected answer" for label). The proof of how
  the model was trained keeps its exact terms, and every number and limit is unchanged.

### Fixed

- The secret check (PC006) now flags a value that is only a UUID, or only 32 or more hex characters, when its name
  says credential (`CODECOV_TOKEN`, `HEROKU_API_KEY`, `DB_PASSWORD`). The learned models cannot tell such a value
  from an identifier and caught 54% of them in a new test; the name now decides, and the message says so. Names such
  as `TENANT_ID`, `COMMIT_SHA` or `CACHE_KEY` are not affected. On 4,064 real GitLab and CircleCI files this adds
  three real tokens and no false alarm; on 31,667 real GitHub values nothing changes. The rule was written after
  reading those files, so it was then tried on 4,224 files from repositories not seen before: it adds 20 alarms, and
  a masked reading by a separate AI reader calls 17 of them credentials, 3 test values in a credential's place and
  none wrong (16 of the 20 are Codecov or SonarQube tokens; none is in a GitHub Actions file). Limits: on generated
  test data it also flags 125
  commit hashes and run IDs that the generator put under credential names; names such as `ACCESS_KEY`,
  `ENCRYPTION_KEY` and `GOOGLE_REFRESH_TOKEN` are not covered, and a public ID under `OAUTH_CLIENT` is flagged
  (`docs/ML_SECRET_DETECTOR.md`, Limits). Such a finding has no score in the SARIF and JSON output. The learned models did not change: a retrain and a hand edit of the weights were both tried and
  both failed their tests (`ml/README.md`).
- A finding kept quiet by a baseline file no longer comes back when its score changes, for alarms whose message gives
  a reason before the score (found inside a wrapped value, or raised by the rule above). Baseline files written by
  older versions still match.
- A long key that starts like a version number (a Cloudflare Origin CA key, `v1.0-` followed by 150 characters) is no
  longer skipped as a version. A hex value under a name such as `SHARED_SECRET` is no longer skipped as a checksum
  because the name starts with `sha`.
- With the learned detector on (the default), the secret check (PC006) no longer flags a database address whose
  password is only a variable, such as `mysql://app:$DB_PASSWORD@db/app`. A variable is `${name}`, or `$NAME` in
  capitals. A literal password, a long token as the username, a literal secret parameter (`?password=`, `;password=`)
  or a second address in the same value is judged as before. On 4,064 real CI files this removed 5 of 11 false alarms
  and kept all 10 real credentials. The rule was written after reading those files, so it has not been measured on new
  ones. The learned models did not change.

## [0.7.3] - 2026-12-24

The dashboard shows a recorded teacher and student experiment that did not ship, and PC023 now warns about the dangerous
checkout instead of the safe one.

### Added

- The dashboard (`pipechecker gui`) has an **Experiment: big model → small model** button. It opens a recorded research
  run for `pipechecker why`: a CodeBERT teacher of about 125M parameters used to train a student of about 2.1M, with log
  excerpts, both models' answers, the training loss, the training code and the test scores. Both models missed their
  quality gates and neither ships; `pipechecker why` still uses rules and linear models. Nothing in the dialog runs
  live. The student never reads the teacher's output: the teacher's probabilities entered the training loss only. This
  big model never fed the secret detector (PC006).

### Changed

- serde moved to 1.0.230 because 1.0.229 was yanked from crates.io.

### Fixed

- PC023 (`pull_request_target`) had the check backwards. It warned about a plain `actions/checkout`, which gets the
  base branch and is trusted code, and it accepted a checkout of the pull request's own code. That is the
  dangerous form: the job has the base repository's secrets and a token that can write, and a later step can run
  what the pull request wrote. Its advice even told the reader to add `ref: ${{ github.event.pull_request.head.sha }}`.
  PC023 now warns when a checkout's `ref:` or `repository:` names the pull request's head commit or branch
  (`github.event.pull_request.head.*`, `github.head_ref`), its merge commit, a `refs/pull/...` ref or the head
  repository, and leaves base-branch and fixed-ref checkouts alone. The warning and `pipechecker --explain PC023`
  now say to use the `pull_request` trigger for pull request code. A ref that reaches the checkout through `env:`
  or another indirection is not recognised, and neither is a checkout made inside a `run:` step (`gh pr checkout`,
  a `git fetch` of a pull ref); 2 of the 244 corpus files do that. The general reminder for a `pull_request_target` workflow with no
  checkout at all is unchanged. On the 244 workflows in the local corpus that mention `pull_request_target`, the 71
  plain-checkout warnings are gone and 11 warnings for checkouts of the pull request's code in 5 files are new
  (each checked against its source file); the 163 general reminders stay.

### Documentation

- The write-up of `pipechecker why` now describes the shipped command: rule diagnostics plus a learned linear
  model that reads the first failed step, not only the plain linear classifier of 0.7.0. On a fourth set of 120 failed
  jobs it answered 88 correctly (73.3%) against a gate of 84 (70%). The labels are AI-assigned (see
  [ml/results/why_hybrid_fourth.txt](ml/results/why_hybrid_fourth.txt)).

## [0.7.2] - 2026-12-20

`pipechecker why` reads logs from `gh`, and the dashboard can explain a pasted log.

### Added

- The dashboard (`pipechecker gui`) has an **Explain a log** button: paste the log of a failed CI run, or open a log
  file, and see what `pipechecker why` says about it. `/log` opens it from the terminal, and so does `/why` with no
  arguments.

### Fixed

- `pipechecker why` reads logs from `gh run view --log-failed`, which writes colour codes as the text `^[[1m`. It used
  to keep that text and show cargo lines such as `Compiling thiserror v1.0.69` as failing lines because the package
  name contains "error". Package manager lines that only name a package are no longer picked. The shipped classifier
  gives the same answers on all six labelled log sets (856 logs).
- The dashboard's `/labels` command names `pipechecker train-feedback` instead of a script that is not in the npm
  package.

## [0.7.1] - 2026-12-20

Fixes for five problems found by testing the published 0.7.0.

### Fixed

- `--write-baseline` no longer overwrites an existing baseline when a workflow fails to load or parse. It now exits
  with status 1 and leaves the saved file unchanged.
- A minimal `.gitlab-ci.yml` with a single `script` job is recognised as GitLab CI, both when audited by name and
  with `--all`. It used to fail with `Unknown provider`.
- `pipechecker why` now reports the first real error when cleanup steps print noisy errors after it, gives no
  failure diagnosis for a build that succeeded on retry, and recognises Maven's `BUILD SUCCESS` footer.
- Stopping `pipechecker gui` through the npm launcher with `SIGTERM` now stops the dashboard server and frees its
  port. The launcher used to exit and leave the server running.
- The npm package now ships a native Windows ARM64 executable (`pipechecker-arm64.exe`). npm accepted Windows ARM64
  installs, but 0.7.0 had no binary for them.

## [0.7.0] - 2026-12-20

### Added

- `pipechecker why <log|->` highlights likely failure lines in a build log and suggests a next step. It accepts
  files or stdin, supports text and JSON output, and shows two likely categories when unsure.
- The command bundles an offline linear classifier. It scored 0.438 macro-F1 on 256 held-out GitHub Actions logs,
  compared with 0.345 for keywords, 0.378 for CodeBERT, and 0.420 for the distilled student. The labels and the
  blind agreement audit were AI-generated. See the [evaluation](ml/results/why_eval.txt).

## [0.6.9] - 2026-12-17

The dashboard's Evidence figures now describe the detector that ships. 0.6.8 was published with figures for the network alone. No change to what `pipechecker` reports: detection is the same as 0.6.8.

### Fixed
- The Evidence window of `pipechecker gui` shows the network and forest together: F1 0.958 (was 0.943), precision 0.967 (was 0.937), 17.6 false alarms per 1,000 (was 35.2), and 9 real values flagged (was 10). The rule with exact filters reads F1 0.692 (was 0.689) and leaves 690 real values flagged (was 701).
- The calibration chart and the five-run table there are labelled as the network alone.
- The README and its charts carry the same figures.

## [0.6.8] - 2026-12-17

The secret check (PC006) looks inside disguised values, says when it is unsure and explains its score more precisely. It can report secrets it used to miss.

### Added
- PC006 reads inside a value that raises nothing as written: quotes, `Bearer`/`Basic`/`token=` prefixes, percent, base64 and hex encoding, URL passwords and query values, connection strings and JSON, up to three layers. The message says "found inside an encoded or wrapped value". On the disguises it was attacked with it catches 76.5%, against 0% before; on the test data and 8,067 GitLab and 3,552 CircleCI values no new flags.
- An unsure band from split conformal prediction (scores 0.048 to 0.320), shown in the `x` view of `pipechecker tui`, the dashboard and the live page. It changes no alarm.
- The `x` view draws which positions of the value pushed the score up, without showing the characters.

### Changed
- The score explanation hides four characters at a time instead of fixed pieces, and covers 128 characters instead of 48.
- The dashboard's "unsure: your call" tag now means the score is in the unsure band, not within 0.15 of the alarm bar.

## [0.6.7] - 2026-12-16

One new rule, off by default. Nothing that ran before changes unless you turn it on.

### Added
- PC030 checkout keeps the job token (GitHub Actions, **off by default**; turn it on with `PC030: info` under `rules:`). Flags a job whose `actions/checkout` step does not set `persist-credentials: false` when nothing in the job needs the credentials: it skips jobs that run `git push`, `commit`, `tag`, `merge`, `rebase`, `cherry-pick` or `am`, or read from the remote later (`git fetch`, `pull`, `submodule`, `ls-remote`, `lfs`; a private repository needs the token), run `gh pr create` or `gh release`, use an action that commits or opens a pull request, give the checkout a `token:` or `ssh-key:` or `persist-credentials: true`, or have `contents: write` permission. Info level, so it never changes an exit code. It is opt-in because about a third of public workflows would be flagged (31% of 3,409 files, 2,269 jobs in 1,041 files) and, unlike PC006, it has no precision review behind it; the folder-comparison version failed its review (`ml/README.md`).
  In the findings browser, the `H` list shows it as `[rule off]` and the count includes it, as for PC007.

## [0.6.6] - 2026-12-16

This release makes the findings browser (`pipechecker tui`) easier to trust and undo: it explains a finding, shows what the detector made of a secret, puts an earlier copy of a file back, lists the findings that are hidden and acts on a whole rule at once. It also fixes backups that could overwrite each other.

### Added
- `x` explains the selected finding: what the rule checks and what it found. On a hardcoded-secret finding (PC006) it shows the network's probability, the forest's, the two together, the team head's shift when there is one, and the forest's five strongest reasons, from the same trace the dashboard shows.
- `u` previews putting an earlier copy of the file back from `.pipechecker-backups/` (`[` and `]` choose the copy) as the lines that differ, and `y` restores it after keeping the current file as a copy, so a restore can be undone with another `u`. It covers `f`, `s`, `S` and the dashboard's saves, not `b`, `B` or `v`.
- `H` lists, after the others and tagged, the findings that a `# pipechecker: ignore` comment, the baseline or an `off` rule keeps out (`[comment]`, `[baseline]`, `[rule off]`). The plain list still matches the command line. `b` on a baselined finding previews taking it out of the baseline file again.
- `S` and `B` silence or baseline every finding of the selected rule in the current file with one preview. `S` only offers its comments when auditing the new text shows exactly those findings gone and nothing else changed.

### Fixed
- Two backups made in the same second had the same name, so the second replaced the first and the original could be lost. Later ones now get `-1`, `-2` after the time, and an existing copy is never overwritten (this also applies to the dashboard's saves).

### Changed
- The text behind `pipechecker explain RULE` moved into the library (`pipechecker::explain`); the command's output is the same.

## [0.6.5] - 2026-12-16

This release adds `pipechecker tui`, a terminal browser for findings that can also fix, silence and record them, and fixes three ways `--fix` could damage a file.

### Added
- `pipechecker tui [FILE or FOLDER]` browses files, findings and the source around each finding, with severity filters and search. It audits with the same options as the command line and shows the same findings. It rescans on `r` and on its own when a listed file changes, keeping the cursor on the same finding. `?` lists the keys; see [docs/TUI_GUIDE.md](docs/TUI_GUIDE.md).
- In the browser, `f` previews a fix as a diff, `s` previews the `# pipechecker: ignore PCnnn` comment that silences a finding, `b` previews recording a finding in the baseline file, and `v` keeps your verdict on a hardcoded-secret finding for `train-feedback`. Each shows exactly what it will do first and writes nothing until you answer (`y`; for `v`, `y` or `h`). Fixes and comments are written after a copy of the old file in `.pipechecker-backups/`, and nothing is written if the file changed since the preview. `e` opens the file at the finding in `$VISUAL` or `$EDITOR`.
- `pipechecker tui --baseline FILE` hides the findings a baseline records; without it the browser uses `.pipechecker-baseline.json` in the current folder when that file exists. (The plain command line still never loads a baseline unless you pass `--baseline`.)

### Fixed
- `--fix` deleted every step whose action it does not know (for example `uses: some/unknown`) whenever it changed any other line. Those steps are now kept, with the existing warning.
- `--fix` rewrote files with Windows (CRLF) line endings using LF, and dropped a blank line at the end of a file. Every line now keeps its own ending.
- Findings came out in a different order from run to run, because the GitHub Actions parser kept jobs in a hash map; the job-cycle finding (PC005) also started at a different job each time, so a baselined cycle could come back as new. Jobs are now sorted by ID and a cycle starts at its smallest job ID.
- Baseline files treat an absolute path under the current folder and the relative path as the same file, so a baseline matches however the file is named. Baselines written by 0.6.4 keep working.

## [0.6.4] - 2026-12-13

This release adds artifact tracing for GitHub Actions and completes the GitLab CI and CircleCI false-alarm work for the secret check (PC006).

### Added
- `pipechecker artifact-trace` traces named GitHub Actions downloads to declared uploads and suggests possible intended uploads when the names differ.
- The [interactive artifact demo](https://ayyankhan101.github.io/PipeChecker/artifact-trace.html) shows real CLI results for four workflows and compares word matching with the experimental neural ranker.
- `pipechecker timing --history runs-v1.json` is an opt-in pilot that reports sustained GitHub Actions slowdowns from local run history.

### Changed
- PC006 skips more values that are not credentials, found by reading false alarms on 2,000 GitLab CI and 2,064 CircleCI files: regular expressions anchored with `^`; an Ethereum address, a Windows path, or a plain link under a `*_URL`/`*_LINK`/`*_DOWNLOAD` key with no token-sized chunk (a webhook URL is still judged by the model); and values under keys that say they are public (`NEXT_PUBLIC_*`, `*_PUBLISHABLE_KEY`, `JWT_PUBLIC_KEY`) or name a UUID or address. New skip codes `pattern` and `public`. GitHub held-out results are unchanged within a row (F1 0.958 against 0.959). On the larger GitLab and CircleCI sample the model now flags 14 and 3 values, 5 and 0 of them false alarms (0.6 and 0 per 1,000).
- `ml/scrape_other.py` can fetch a larger sample (80 more search words), and `ml/secrets/crossprovider.py` takes `--only new|original`.
- Updated `serde_json` to a patched version.

## [0.6.3] - 2026-12-05

This release closes most of the GitLab CI and CircleCI false-alarm gap for the secret check (PC006): an exact filter for descriptive keys, and a false-alarm budget in the cross-provider measurement.

### Changed
- PC006 skips values under keys that name a branch, repository, licence, algorithm, platform or architecture (`MOODLE_BRANCH`, `GITHUB_REPOSITORY`, `LICENSE_FILE`, `X_AMZ_ALGORITHM`) when the value is a name rather than a token; a key that also names a secret (`LICENSE_KEY`, `BRANCH_TOKEN`) is judged as before. New skip code `descriptive`. On 1,800 GitLab CI and CircleCI files the model now flags 9 values (it flagged 37 before the forest), 2 of them false alarms; GitHub results are unchanged. Details: `ml/README.md`, `docs/ML_ROADMAP.md` (M1b).

## [0.6.2] - 2026-12-05

This release makes the team head work on confident false alarms (and tested it on simulated teams), shows what the forest added in the dashboard and on the live page, and runs the full CI on pull requests to `main`.

### Added
- `examples/head_sim.rs` and `ml/results/head_simulation.json`: five simulated teams for the team head. Simulated only; no real person has used it.
- CI (`ci.yml`) also runs for pull requests to `main`.
- `docs/ML_ROADMAP.md`: M1b, a proposal for closing the GitLab CI and CircleCI secret-detection gap.

### Changed
- The team head (`train-feedback`) now picks its pull towards zero by cross-validation on your own verdicts (three strengths) and refuses to write a head that does not cut held-out log-loss by at least 5%. With the old fixed strength a simulated team's false alarms mostly survived (5 of 48 removed); now 40 of 48 are, with no other key changed. Checked on simulated users only (`examples/head_sim.rs`, `ml/results/head_simulation.json`).
- The dashboard's Test-a-value panel and terminal (`/test`, `/why`), and the live page, now show what the forest added to a score: the network's, the forest's and the combined percentage, plus the five inputs that moved the forest most (and your team head's shift when one is in use). Before, they explained an ensemble score with the network's neurons alone.
- Test fixtures that expect `DEPLOY_PASSWORD` to be flagged use a value that scores 0.95 instead of 0.204 against a 0.2 bar, so a retrain does not break them.
- The dashboard terminal test that failed intermittently on CI is fixed: the cause was a dropped regex flag in the test helper, not the product.

## [0.6.1] - 2026-12-04

This release adds script-injection detection (PC029), makes the secret detector (PC006) an ensemble of the network and a tree forest, lets a team tune the detector from its own dashboard verdicts, and records an ML experiment that did not ship.

### Added
- PC029 script injection (GitHub Actions): warns when a value an outsider controls (pull request or issue title or body, branch name, commit message, comment) is written with `${{ }}` straight into a `run:` script or an `actions/github-script` `script:`, and suggests passing it through an environment variable. An exact rule (`src/auditors/injection.rs`, `tests/injection_test.rs`); `PC029: off` switches it off. Branch and tag names (`github.ref_name`), `workflow_dispatch` inputs (`github.event.inputs.*`) and `repository_dispatch` payloads (`github.event.client_payload.*`) are reported at Info level, because setting them needs push, dispatch or write access; the list comes from the fix-commit study in `ml/README.md`. It is also the baseline a learned script-risk model has to beat (ML roadmap M4). On 3,413 public workflows it fires on 2, both real (`git push origin HEAD:${{ github.head_ref }}`).
- `pipechecker train-feedback` and the `ml_user_weights:` config key (ML roadmap stage M5): fit a small team head (one logit shift per exact key name you labelled; no other key moves) from your dashboard verdicts, commit it, and PC006 applies it for everyone on that config. Opt-in; refuses to write a head that does not beat the shipped detector on held-out folds of your labels or that moves a built-in test value across a threshold; a head that does not match the shipped model is ignored with a warning. `src/auditors/user_head.rs`, `tests/ml_user_head_test.rs`. Not validated on real users.
- `ml/secrets/feedback.py` now recomputes the shipped verdict from each record's features instead of trusting the verdict stored when it was saved.
- `src/auditors/trees.rs`: a dependency-free tree-ensemble evaluator with Saabas path attribution, and `src/ml/secret_trees.json` (the forest and the policy thresholds). Training and evaluation: `ml/secrets/ensemble.py`, `export_forest.py`, `evaluate_ensemble.py`.
- `secret_model::network_score`, the network's score without the forest.
- ML roadmap write-up: the M4 fix-commit study (1,500 public fix commits, 2,536 labelled expressions; `ml/script_risk/`), with its gate fixed before the data was looked at. No script-risk model ships. Results in `ml/README.md` and `docs/ML_ROADMAP.md`.

### Changed
- PC006 now scores each value with the 64-neuron network **and** a 200-tree gradient-boosted forest and uses the average of their logits. Same features (`FEATURE_VERSION` is still 1, so saved dashboard verdicts stay usable) and the same policy thresholds (0.2 / 0.5). On the held-out test the policy scores F1 0.959 against 0.943, precision 0.967 against 0.937, the same recall on unseen providers (0.934), and 18 against 35 false alarms per 1,000 look-alike values; 9 against 10 real held-out values flagged (of 5,707). It drops three real false alarms in the sample set (`ini-values: disable_functions=""`). Results and caveats: `ml/README.md`, `docs/ML_ROADMAP.md` (M2).
- `ml_score` is now the ensemble's score; the trace API adds `network_score`, `forest_z`, `forest_bias` and `forest_top` (the five inputs that moved the forest most).
- The release binary grows by about 0.4 MB (5.96 to 6.34 MB).

## [0.6.0] - 2026-12-04

This release makes the README visual and adds a live page, shows the secret model's score on findings, makes PC014 say what a job needs, and records what the machine-learning experiments found, including two that did not pass their gates. `models::Issue` gained a public field, which is a breaking change for library users and the reason this is 0.6.0 rather than 0.5.2.

### Added
- PC014 now says what a job needs at least instead of only "add permissions": for example `contents: write (softprops/action-gh-release)`, with the action or shell command behind each scope, and the generic advice when nothing in the table matches. It comes from a lookup table of what well-known actions need (`src/ml/permissions_table.json`), not a model: a learned model was tried on 4,212 human-written blocks and missed the margin set in advance (0.483 against 0.449 exact match, needed 0.05; see `ml/README.md`). Only the suggestion text changed; which jobs get PC014 is the same.
- A measurement of the secret model on 900 public GitLab CI and 900 CircleCI files (`ml/scrape_other.py`, `ml/secrets/crossprovider.py`, `examples/values_report.rs`, results in `ml/results/secret_crossprovider.json`) with GitLab and CircleCI fixtures and tests that the model path runs on them. Against the 1.75 flagged per 1,000 GitHub values the model never trained on: GitLab 33 of 3,825 values (4.9x, 95% interval 2.4 to 11.2), CircleCI 4 of 1,253 (1.8x, 0.4 to 6.3). Both are inconclusive against the planned "within 3x" gate. Nothing was retrained; see `ml/README.md`.
- Findings decided by the learned secret detector (PC006) now carry its score as a field: `ml_score` in JSON, and `rank` plus `properties.mlScore` in SARIF. The `(learned detector score 0.91)` text in the message is unchanged, so text output, annotations and baselines behave as before. Rule-based findings have no score.
- A visual README: three animated job graphs, charts of the secret detector's results (false alarms, funnel on 3,300 real workflows, baselines including the trees that beat the network, training curves, calibration, fix rates), Mermaid diagrams and real dashboard screenshots. The charts are written by `docs/assets/make_charts.py` from `src/gui/proof.json` and `ml/results/*.json`, and CI fails if the committed pictures are out of date. `tests/ui/screenshots.mjs` regenerates the screenshots from synthetic workflows.
- A live page (`site/`, published to GitHub Pages by `.github/workflows/pages.yml` after a one-time repository setting): click through the real findings of four sample pipelines as a job graph, see which values the old rule and the network flag, score any value in the browser with the shipped weights (a JavaScript port of the Rust featurizer, with the 64 neuron votes and a remove-and-rescore explanation), and hover the evidence charts. Tests: `tests/ui/site.test.mjs`, and `tests/ui/site-model.test.mjs` with `tests/data/site_golden.json` (made by `examples/dump_site_golden.rs`, checked against Rust by `tests/site_golden_test.rs`) pin the JavaScript scorer to the Rust one.
- `docs/PACKAGE_README.md`, the short page shown on crates.io (`readme` in `Cargo.toml` now points to it).
- `docs/ML_ROADMAP.md`: where more machine learning could help, ranked, with the baseline and ship gate for each stage.
- Browser and API tests for the dashboard in `tests/ui` (46 checks: every endpoint, the guards, the flow graph, the secret check, verdicts, the evidence panel and the terminal), run in CI as the "Dashboard" job.

### Changed
- `models::Issue` has a new public field, `ml_score: Option<f32>`. Code that builds an `Issue` with a struct literal outside this crate needs `ml_score: None` (or use the constructors, which are unchanged). Under Cargo's version rules this is a breaking change for the library API, so the next release number should account for it.

### Fixed
- PC006 no longer flags a key fingerprint: a hex value under a key named like `fingerprint` or `GPG_FINGERPRINT`, with or without colons (`89:9b:ce:...`, as SSH shows them). It names a key, it does not open anything. Found by the GitLab and CircleCI check; re-running `ml/secrets/evaluate.py` gives the same numbers as before on the GitHub corpus, and the shipped weights and thresholds are unchanged.
- Documentation gaps- Documentation gaps in the doc index, the layout list and `ml/README.md`.

## [0.5.1] - 2026-12-03

This release rebuilds the dashboard around the essentials and adds the machine-learning work behind it: a feedback loop, an explanation of a score, and five training runs with their spread. It also records two experiments that did not pass their ship gate. No rule or command-line behaviour changes except the `--library` help text.

### Changed

- The dashboard is rewritten around the essentials: a folder, its pipelines with live results, the YAML with the
  problems highlighted, and for every value that could be a password the old rule's verdict next to the brain's. The
  four themes (light and dark follow the system, with one toggle), the story tabs, the training curves, the Workbench
  (editor, fixes, rules and config, watch, git hook, templates) and the 3,302-file library window are gone; ask for any
  of them back. `--library` currently does nothing.

### Removed

- `ml/dashboard/build_gui.py`, the build of the hosted replay copy of the dashboard, and the replay page itself.

### Added

- A terminal strip along the bottom of the dashboard. Every `$` line really runs `pipechecker` in your folder (file
  clicks, the Check button, anything you type); `/` commands drive the dashboard (`/open`, `/file`, `/problems`,
  `/secrets`, `/job`, `/test`, `/why`, `/explain`, `/labels`, `/unsure`, ...), with autocomplete. Rule codes, line numbers
  and job names in the output are clickable. Commands that write files ask first.
- A Flow view of each pipeline: its jobs as an animated graph in phases, with missing jobs, circular waits and the
  problems on the jobs they belong to; click a job to filter its problems.
- "Why this score?" in Test a value: what changes if each piece of a typed value is removed.
- Real secret / Not a secret buttons on every value, stored as model features (never the value) in
  `~/.pipechecker/feedback.jsonl`, and `ml/secrets/feedback.py` to measure the brain against them.
- The Evidence panel shows five training runs of the shipped recipe (mean, range, bootstrap interval) and a
  calibration chart; `ml/secrets/seeds.py` produces them.
- Two roadmap experiments, run with a ship gate fixed in advance, did not pass it and ship no runtime code: predicting
  job time from the config (`ml/jobs/`; ranks well, but half the jobs are off by more than 2x) and ranking findings by how
  often people fix them (`ml/fixes/`; no better than the severity order). Both are written up in `ml/README.md` and shown
  in the Evidence panel.

## [0.5.0] - 2026-12-03

This release adds dashboard themes and removes a few things nothing used. Two of the removals are command-line surface (`completions`, `--tui`), so it is a minor version.

### Added
- **Dashboard themes.** A picker in the top bar switches between Hacker (the default, green with rain and scanlines), Amber terminal, Projector (light, for a bright room) and Night. The choice is remembered in the browser. The light and dark themes were already in the stylesheet but could never show, because the hacker rules always won.
- `ml/secrets/baselines.py` trains entropy-only, logistic-regression and gradient-boosted-tree models on the same data as the network and scores them the same way (`ml/results/secret_baselines.json`). The result is in `docs/ML_SECRET_DETECTOR.md`: a linear model is close on F1 but has about twice the false alarms on look-alikes, and trees match or beat the network.

### Changed
- `docs/START_HERE.md` is now a plain-words guide to what PipeChecker does, how it works and how to use it, with real output from a small example file. It replaces the shorter quick start, and the README links to it.
- `Provider` (GitHub Actions first), `Pipeline` and `Step` implement `Default`, and about 280 lines of fields that only repeated a default value are gone from the tests. No behaviour change.

### Fixed
- The selected sub-tab on the dashboard's Proof page was unreadable, because a later rule overrode its highlight.

### Removed
- **The `completions` subcommand** and the `clap_complete` dependency. It was undocumented. To keep shell completion, stay on 0.4.10 or write the script from `pipechecker --help`.
- **The hidden `--tui` flag.** It only printed a note and ran `pipechecker hack`; use `pipechecker hack`.
- `hack::snapshot` and `examples/hack_snapshot.rs`, a helper that printed one terminal frame as text.
- The standalone data dashboard builder under `ml/dashboard/` (`template.html`, `build.py`, `engine.js`, `check_engine.mjs`) and the data only it used (`ml/make_dashboard_data.py`, `ml/results/dashboard/`). The dashboard in `pipechecker gui` replaced that page.
- `docs/COMPLETE_GUIDE.md`. What it had that the README lacked is now in the README's "Details worth knowing".

## [0.4.10] - 2026-12-02

Found by running the tool the way a project really uses it: a full folder, in CI, on a branch called `master`, with a config file. Several of these change exit codes, so read **Fixed** before upgrading CI.

### Fixed
- **`--ci --all` (and any `--all --format json`) could never fail.** The error count was only kept for the text output, so a workflow with errors still exited 0. `--all` now fails exactly when a single-file run would. If you used `--ci --all` and it was always green, expect it to turn red where there are real findings: on 3,302 public workflows, 46% have at least one warning and `--ci` fails on warnings (mostly PC014 no `permissions:` and PC016 no `cancel-in-progress`). Use `--baseline` (below) or a per-rule level to adopt it gradually.
- **`--diff` passed silently when it could not look.** On a repository whose default branch is `master` or `trunk`, or on the shallow clone `actions/checkout` makes by default, it printed "No workflow files changed since main" and exited 0. It now finds the base branch (see Changed), counts changes you have not committed yet, ignores workflow files that were deleted, works from a subfolder, and exits 2 with a fix hint when no base can be found.
- **`--strict` failed on info findings** such as "uses secret: TOKEN". Only warnings and errors count now.
- **A broken config file or a misspelled key was ignored without a word**, so you believed a setting was on when it was not. Both now stop the run with exit code 2 and name the file and the key. A `--config` file that does not exist is an error too. Library users keep the forgiving `load()` and get `try_load()` for the strict one.
- **`ignore:` patterns with `*` never matched** the paths the tool prints (they begin with `./` internally). Matching now uses the path as printed.
- **`pipechecker` with no argument checked an arbitrary single workflow**: the "prefer `ci.yml`" list could never match, and the order came from the file system, so a project with several workflows was only partly checked and never knew it. It now checks every workflow (see Changed).
- **The bundled GitHub Action failed with its own default.** The default `path` is `.github/workflows`, a folder, and the CLI answered "Is a directory". A folder argument now checks every workflow in it.
- **`--all --format sarif` printed plain text, and `--all --format json` printed several JSON documents back to back.** Each now prints one valid document, and nothing else goes to stdout (banners moved to stderr).
- **`--watch` printed nothing** (the results were thrown away), and `--watch --diff` checked once and stopped watching.
- **`--config FILE --all` took its rules from FILE but its `ignore:` list from the default file.** The config is read once.
- **PC008 ("undeclared env var") reported variables the workflow sets itself** with `echo "NAME=value" >> $GITHUB_ENV`. It now reads those writes (including `printf` and the multi-line `NAME<<EOF` form). If a step writes names it cannot read (`cat file >> $GITHUB_ENV`), PC008 stays quiet for the rest of that job rather than guess. On 3,302 real workflows, 582 of 721 PC008 findings disappeared (files with one: 147 to 38); the ones left are variables defined nowhere in the file. Nothing else changed in any workflow's findings.
- **GitLab `timeout: 15 minutes` (and `1h 30m`, `3600 seconds`) counted as no timeout**, so PC011 fired on a job that had one. Human-readable durations are understood. A bare number still means minutes, as before.
- **The dashboard and `pipechecker hack` ignored per-rule levels**, so `PC011: info` in the config changed the command line but not what they showed. They now apply the config's levels, so all three agree.
- **`pipechecker --watch` with no argument** waited for the first file change before printing anything. It now checks the whole project first, like a bare run.
- **The GitLab starter template** (`--init --template gitlab-node`) now audits clean; in 0.4.9 it tripped the PC011 false positive above.
- **76 findings had no rule code** (PC000 in SARIF): the unknown-key, missing-key and GitLab-include checks. They now carry PC026, PC027 and PC028, which also makes them configurable.

### Added
- **Set a rule's level by its code.** In `.pipecheckerrc.yml`, `rules:` takes the codes you see in the output: `PC011: info` (or `off`, `warning`, `error`). The old names (`timeout_validation: false`) keep working.
- **Silence a finding where it happens.** `# pipechecker: ignore PC011` on a job's line, or in the comment lines directly above it, silences that code for the job. `# pipechecker: ignore-file PC011` silences it for the file. Only named codes work; there is no ignore-everything form.
- **`--write-baseline FILE` and `--baseline FILE`** let a project that already has findings fail CI only on new ones. Findings are matched by file, code, job and message (not line numbers, not the model's score).
- **`--format github`** prints `::error file=…,line=…,title=PC011::` annotations, so findings appear on the pull request. The bundled Action uses it by default (`format:` input) and takes a `baseline:` input.
- **The config file is found from a subfolder**, up to the git root (never above it, so a stray file in your home folder is not picked up).
- **JSON output names the file** (`"file"`), and says how many findings a baseline hid (`"baselined"`).
- **PC026 unknown top-level key, PC027 expected key missing, PC028 GitLab include needs a look**, explained by `--explain`.

### Changed
- **`pipechecker` with no argument checks every workflow in the project**, the same as `--all`, instead of one file. So `pipechecker --format json` with no argument now prints an array, like `--all`. `--fix` with no file still picks one file (preferring `ci.yml`) and says so.
- **PC011 ("no timeout") is Info, not Warning.** It is advice, it was reported for 73% of real workflows, and as a warning it made `--strict` and `--ci` fail on most of them. Set `PC011: warning` to make it count again.
- **PC011 is no longer reported for CircleCI.** It told users to add `max_time`, which is not a CircleCI key (a `config.yml` has no job-level timeout: only `no_output_timeout` on a `run` step, and a fixed 5-hour limit), so there was nothing valid to add.
- **PC007 ("uses a secret") is off by default.** It was Info and true of about a quarter of real workflows. Set `PC007: info` to see it again. The dashboard follows the same defaults and levels; the library's `audit_file` still returns everything and leaves levels to the caller (`Config::apply_levels`).
- **JSON for a folder, `--all` or `--diff` is one array** of `{file, provider, issues, summary}` objects (one file still gives one object). Before, it was several objects printed one after another.
- **`--diff-branch` no longer defaults to `main`.** The base is the name you give, else the pull or merge request target (`GITHUB_BASE_REF`, `CI_MERGE_REQUEST_TARGET_BRANCH_NAME`), else the remote's default branch, else `main`, else `master`. The Action's `diff-branch` input is empty by default for the same reason.
- **`--ci` no longer overrides `--format`**: `--ci --format sarif` gives SARIF.
- **Library:** `Config` has a new `codes` field (code-literal construction needs `..Default::default()`), and the dashboard, terminal-animation and ML-export modules are hidden from the docs (`#[doc(hidden)]`): they are part of the command-line program, not a stable API.
- **The dashboard keeps rule levels you wrote by hand.** Its "Save config" panel only shows the on/off switches; it used to rewrite the whole file, so `PC011: info` lines would have been erased. It now keeps them, and shows a chip when the config file has a mistake instead of quietly showing defaults.
- A repeated option (`--format json --format github`) takes the last one instead of failing, so the Action's default `--format github` never clashes with your own `args`.
- The rule codes PC026 to PC028 and the config grammar are covered by `tests/real_user_test.rs`, which runs the real binary in throwaway projects and git repositories.

### Removed
- `templates/pre-commit-hook.sh`: unused, and still named `pipecheck`.

## [0.4.9] - 2026-12-01

### Changed
- **The dashboard is easier to present.** Technical material is folded behind one click instead of shown at once: the library of 3,302 pipelines, extra examples, the job map and safety checks (Try it), the sums behind a score (Brain), F1 and ROC-AUC (Proof), and settings, console and secondary buttons (Workbench). Results show two plain charts (wrong alarms, keys caught). The file sits directly under the picker. Left and right arrow keys move between screens.
- **Version data brought up to date.** `--fix` now pins current majors (for example `actions/checkout@v7`, `actions/setup-node@v7`) and supported images (node 24, nginx 1.30, mysql 8.4, ubuntu 24.04, alpine 3.23, go 1.26, rust 1.100, ruby 3.4, gradle 9). PC019 now flags `node:18` and `node:20` containers as end of life (Node 20 ended on 2026-04-30) and suggests node 22 or 24. The sample pipelines, docs and generated templates use current versions; the Python template no longer tests on 3.10 (end of life).
- **Dependencies and CI.** `serde_yaml` is deprecated upstream, so its drop-in fork `serde_yaml_ng` (last updated September 2025) replaces it (same API; identical results on all 3,302 real workflows in the training corpus). The unused `colored` crate is gone. CI and release workflows use `actions/checkout@v7`, `upload-artifact@v7`, `download-artifact@v8`, `softprops/action-gh-release@v3` and Node 24, off the deprecated Node 20 runtime.

### Fixed
- **`--init --template node|rust|docker|gitlab-node` wrote a 7-line `echo test` placeholder**, and a test rewrote those files in the source tree on every run. They are now real, current pipelines, and a test keeps every GitHub template clean under PipeChecker's own checks. (The GitLab template reads clean except for a known false PC011: the GitLab parser only understands a numeric `timeout`, not the standard `15 minutes` form.)
- `--fix` had five entries for actions that do not exist (`actions/delete-artifact`, `actions/download-pages-artifact`, `actions/configure-aws-credentials`, `aws-actions/configure-credentials`, `cloudposse/github-action-setup-tf`); they are removed and the real `aws-actions/configure-aws-credentials` is added.
- PC019's upgrade hint named `@v4`; it now reads the version from the `--fix` table. An unused regex and three non-existent actions are removed from that check.
- The pre-commit hook text, `CONTRIBUTING.md` and the package authors said "Pipecheck" (the old name).

### Removed
- `docs/QUICK_REFERENCE.md`: its rule table was wrong (PC001 is "empty pipeline", not "circular dependency"; PC019 to PC025 were missing) and it duplicated the Complete guide. The rule table lives in the README and the Complete guide only.

## [0.4.8] - 2026-12-01

### Added
- **Choose a folder or a file from the dashboard.** *Try it* and the Workbench have a folder window: a built-in browser (breadcrumbs, quick links to Home, Desktop, Documents and Downloads, a path box that also accepts a single `.yml` path) and, on macOS, a button that opens the normal system window. Choosing a folder finds **every YAML file under it** (up to 400, 8 levels deep, skipping `node_modules`, `.git`, `target` and similar), not only `.github/workflows`; each file is tagged with its kind (GitHub Actions, GitLab CI, CircleCI) or "not a pipeline". New `GET /api/browse` and `POST /api/pick`; `POST /api/open` accepts a folder or a single YAML file. Symbolic links are never followed.
- **`pipechecker gui` picks the next free port** when the default is busy (an older dashboard is often still running) and says which one it chose.

### Changed
- **The dashboard follows one story: 1 Why, 2 Try it, 3 Brain, 4 Proof, plus a Workbench.** Every screen starts with a short "in plain words" box; *Why* shows what a leak looks like, the old alarm (1,349) against the brain (10) and how it decides; *Try it* puts choosing what to scan first and the findings and the brain's verdict before the technical details; the Proof page is Training, Results, Exam and Code.
- **CI no longer waits for macOS.** GitHub's Apple Silicon runners are scarce (GitHub notes "longer queue times due to capacity constraints"); a macOS job could wait 15 minutes and be cancelled, holding up every push and release. macOS tests now run in their own workflow (`macos.yml`): on pull requests into `main`, nightly, and on demand, on the older `macos-15` image (a less crowded pool than `macos-latest`, which is macOS 26) instead of on every push. Release builds use `macos-15` too, which also makes the binaries run on more Macs.
- **Automatic retry for runner-queue cancellations** (`retry.yml`): when a CI, macOS or Release run has some jobs succeeded, none failed and at least one cancelled, only the cancelled jobs are re-run, at most twice. Real failures are never retried.

## [0.4.7] - 2026-12-01

### Changed
- **The browser dashboard now has the same hacker theme as `pipechecker hack`:** black screen, phosphor green, matrix rain, scanlines, a glitching logo, boxed panels with corner brackets, glowing meters and a short boot sequence (shown once per tab; any key or click skips it). The button in the top right turns the rain and scanlines off (it also stays off with reduced-motion settings). Nothing else about the dashboard changed.

### Added
- `docs/DEMO.md`: a 10-minute demo script with the exact clicks and the questions a professor is likely to ask.

## [0.4.6] - 2026-12-01

### Changed
- **npm install is quieter.** The package no longer has a `postinstall` script (newer npm versions warned that it had not been approved). It only downloaded a binary, and every platform binary already ships inside the package, so `scripts/install.js` is removed. The launcher now prints a clear message (`cargo install pipechecker`) on a platform without a prebuilt binary, reports a binary that cannot start, and passes termination signals through.

## [0.4.5] - 2026-12-01

### Removed
- **The old `--tui` file browser** (`src/tui.rs`). `pipechecker hack` replaces it, and `--tui` stays as a hidden alias that opens it, so existing scripts keep working.

## [0.4.4] - 2026-12-01

### Fixed
- **`--fix` corrupted workflow files.** Pinning an unversioned action rewrote `- uses: actions/checkout` as `uses: actions/checkout@v4`, dropping the list dash and leaving invalid YAML. The dash is kept now, and the one-line form `container: node:latest` is pinned as well. New tests check the fixed file still parses and keeps its steps as a list.

### Changed
- Docs brought up to date: `START_HERE.md` rewritten (the rule codes were wrong and the dashboard, terminal scan and learned detector were missing), the rules, flags, config and release sections of `COMPLETE_GUIDE.md`, the stale version and repository URL in `QUICK_REFERENCE.md`, and the GitHub Action README, whose usage path did not exist.
- CI now has an `Action` job that runs the GitHub Action exactly as a user's workflow would, including a file that must fail it.

## [0.4.3] - 2026-12-01

### Removed
- **The `network` feature and the `reqwest` dependency.** The "network" feature only gated the pinning auditor, which does static text checks and never touched the network; `reqwest` was used solely to define an error type nothing created. The dependency tree drops from 336 to 139 lines, and the old `--no-default-features` build failure is gone with the feature. **Breaking for library users:** `PipecheckError::NetworkError` and the `network` / `wasm` Cargo features no longer exist; the pinning auditor is always built in.
- **Unused `tokio` dependency.**
- **Rule code PC024** ("reusable workflow missing inputs"): it was listed by `--explain` but no check ever raised it. `rule_codes::REUSABLE_WORKFLOW_MISSING_INPUTS` is gone.
- Stale repository files: the old project-plan `.docx`, `quickstart.sh`, `setup-npm.sh`, nine version-by-version feature notes and four outdated maintainer notes under `docs/`. `docs/RELEASING.md` replaces the publishing notes.

### Changed
- The published crate no longer includes `ml/`, `docs/`, `.github/` and the npm wrapper (179 files / 658 KB compressed down to 92 files / 405 KB).
- `.pipecheckrc.example.yml` is now `.pipecheckerrc.example.yml` (the name PipeChecker actually reads) and lists all 11 rule toggles.
- `ml/make_dashboard_data.py` works with the current evaluation output.
- `.pipechecker-backups/` (written by the dashboard before it edits a file) is gitignored.

## [0.4.2] - 2026-12-01

### Added
- **Project view in `pipechecker gui`** — operate the whole package from the browser on a real project folder: pick or switch the folder, see every workflow with its status, edit and save files (timestamped backup in `.pipechecker-backups/` first), check with strict / skip-pinning / skip-permissions / skip-schema, preview and apply `--fix`, audit all, changed-files-only (`--diff`), create a workflow from a template, install the git hook, explain any rule, export JSON or SARIF, toggle rules and ignore patterns into `.pipecheckerrc.yml`, watch for changes on disk, and a console that runs the real CLI (no shell; interactive modes and paths outside the project are refused).

### Changed
- **Faster CI.** All jobs now start at once (tests no longer wait for lint, security and docs); one `Swatinem/rust-cache` replaces four hand-rolled caches plus sccache; `cargo test` no longer follows a redundant `cargo build`; lint and docs share one job; cargo-audit, cargo-deny and tarpaulin install as prebuilt binaries; aarch64 Linux tests run on a native ARM runner instead of `cross` and Docker; docs-only changes (`*.md`, `docs/`, `ml/`) skip CI. `Cargo.lock` is now tracked, so builds are reproducible and cache keys are real.
- **Faster release.** Both macOS targets build in one job (one scarce-runner wait instead of two), aarch64 Linux builds natively, and npm packaging no longer needs a flatten step.
- **GitHub Action** downloads the prebuilt binary (seconds) instead of installing Rust and compiling PipeChecker (minutes); it falls back to `cargo install` only when no binary exists for the runner. Inputs are passed through environment variables instead of being pasted into the shell script.

## [0.4.1] - 2026-11-30

### Fixed
- **Release packaging.** GitHub release assets had colliding file names (only `pipechecker` and `pipechecker.exe` were kept); every binary now has a unique name. The npm package now ships each platform binary at the path its launcher expects, and the installer no longer saves an HTTP error page as the binary when a download fails; its fallback is now `cargo install pipechecker`.

## [0.4.0] - 2026-11-30

### Added
- **`pipechecker hack`** — an animated, hacker-style terminal dashboard: a beam sweeps the source, the job graph builds (dependency loops in red), check tiles flip one by one, and the secret detector's 64 neurons fire for each value, with a live event log. `space` pause, `←/→` file, `r` replay, `s` skip, `+/-` speed, `[ ]` value. Needs a 100x34 terminal. `cargo run --example hack_snapshot` prints any frame as text.
- README rewritten: shorter, with diagrams that render on GitHub, crates.io and npm.
- **`pipechecker gui --library DIR`** — a clickable library of the workflows the detector was trained and tested on (`ml/dashboard/make_library.py` builds the folder, with train/val/test marking per repository and per-file alarms of the old rule vs the brain). Only files listed in the folder's INDEX.json are served.
- **Proof page is now a six-step walk-through** (problem, brain, training, results, exam, code). The brain step shows the network's real internals for any value (`secret_model::trace`: the 64 neurons, each one's vote, the sum and the score); the training step plots the real per-epoch history (`ml/secrets/training_curve.py`, which reproduces the shipped weights to 5e-5) and the training-data mix; the code step shows the actual Rust forward pass and Python training code.
- **Proof page in `pipechecker gui`** — held-out and real-workflow results (read from `ml/results/secret_policies.json` via `ml/dashboard/make_proof.py`), a live 31-case exam where the original rule and the learned detector judge the same labelled values (22/31 vs 30/31 at release; the brain's one miss is a 64-character hex key), a speed measurement (~20 µs per value), and a box to judge any value. The exam is a small demonstration, not the evaluation.
- **`pipechecker gui`** — a local dashboard (std-only server on 127.0.0.1, no new dependencies). Pick or paste any workflow and watch the real auditors run: a scan beam over the file, the job graph, which groups of checks ran / do not apply / are switched off, findings explained in plain words with a fix, and every `env:` / `with:` value with the secret-detector's reasoning (values shown masked). Safety: Host and Origin checks, 1 MB body cap, only discovered workflow files are served (symlinks and `..` cannot escape). `ml/dashboard/build_gui.py` builds a replay-only hosted copy.

### Changed
- PC006 no longer flags `${{ github.token }}`-style references, hashes under hash keys, versions or numbers, and now also inspects `with:` inputs (set `ml_secret_detection: false` for the previous behaviour).

### Fixed
- **Number and boolean variables reached the checks as Rust debug text** (`NODE_VERSION: 20` became `Number(20)`), so the secret check's number and boolean rules never applied. `variables` / `env` values are now plain text in the GitHub, GitLab and CircleCI parsers. Found by the dashboard's value table.
- **"Unknown top-level key" false alarms** — `permissions` is a valid GitHub Actions key, GitLab job names are not unknown settings (any top-level mapping is a job), and CircleCI `setup` / `parameters` are valid. Found by running the new dashboard on sample files.
- **Reusable workflow calls no longer raise false positives** — GitHub Actions jobs that call a reusable workflow with a job-level `uses:` have no `steps`, `runs-on` or `timeout-minutes` by design. They were wrongly flagged PC003, PC011 and PC013. Found while training a neural network on PipeChecker's output (see `ml/README.md`).

- **Local actions are no longer flagged PC009** — `uses: ./path` refers to an action in the same repository and cannot carry a version.
- **PC008 no longer depends on job order** — environment variables declared in one job were treated as declared in every job visited after it, so results changed between runs. Each job now starts from the workflow-level `env` only.

### Added
- **Better learned secret detector (PC006).** Wider network (64 units, 115,713 weights) trained on credential formats sampled from 214 community rules of gitleaks (MIT licence, 125 providers, 31 held out entirely), identifier-shaped hard negatives and hard-negative mining. On the same held-out data F1 rose from 0.81 to 0.94 and recall on unseen providers from 0.88 to 0.93; hand-labelled real flags: 6 credential-looking test keys, 2 false alarms, 2 unclear (previous model: 3, 2, 1). The two policy thresholds now live in the model file. The exact pre-filter also skips flags, globs and other text with whitespace or a leading dash.
- **Learned secret detector for PC006.** A small neural network (multilayer perceptron over hashed character n-grams, embedded in the binary, forward pass in plain Rust) scores `env:` values and, new, `with:` action inputs; exact rules first skip references, numbers, versions and hashes under hash-like keys. Checked against Python for identical scores (`tests/data/secret_golden.json`). On 31,667 real values the heuristic flagged 1,349 and the new policy 6. Disable with `ml_secret_detection: false`. See docs/ML_SECRET_DETECTOR.md.
- **PC025: timeout far longer than observed run times** (opt-in). `--run-history <file.json>` supplies recent run durations; a job is flagged when its `timeout-minutes` (15 or more) is at least 10x the workflow's 95th-percentile run time (single unconditional job) or its longest observed run (otherwise), and no run reached half the timeout. On 2,152 public workflows with 20+ runs it flags 100 jobs. New library functions `audit_file_with_history` and `audit_content_with_history`.
- `graph_dump` module and `dump_graph` example: export a workflow as a labelled job graph (JSON lines) for machine-learning experiments.

## [0.3.2] - 2026-07-05

### Added
- **GitLab CI `extends:` support** — Parser now resolves `extends:` chains (single string or list) before processing jobs, enabling most real-world GitLab configs
- **GitLab CI hidden jobs filtering** — Jobs prefixed with `.` (e.g., `.base_template`) are now excluded from validation
- **GitLab CI `rules:` parsing** — Modern `rules:` keyword is now parsed into `RuleCondition` structs on each job
- **GitLab CI `workflow:rules`** — Top-level `workflow:rules:` block is now parsed
- **GitHub Actions reusable workflows** — `on: workflow_call` trigger is detected and `inputs:`/`secrets:` definitions are parsed
- **Matrix strategy auditor** (PC022) — Warns when matrix has >9 combinations without `fail-fast: false`
- **Deprecated features auditor** (PC019) — Detects `set-output`, `save-state`, EOL Node.js versions, and old action versions
- **Cost/efficiency auditor** (PC020-PC021) — Warns on excessive timeouts (>60 min) and missing concurrency groups
- **`pull_request_target` security check** (PC023) — Warns about insecure `pull_request_target` + `actions/checkout` pattern
- **`--fix-dry-run` flag** — Preview auto-fixes without modifying files
- **Shell completions** — `pipechecker completions --shell bash|zsh|fish` for tab completion
- **SARIF output format** — `--format sarif` for GitHub Code Scanning integration
- **`--config` flag** — Specify custom config file path instead of auto-discovery
- **4 new templates** — `python`, `go`, `java`, `circleci` added to `--init`
- **Expanded auto-fix mappings** — KNOWN_ACTIONS expanded from 16 to 42 entries

### Changed
- Version bumped to 0.3.2
- Coverage threshold increased from 54% to 65%
- 6 new rule codes: PC019-PC024
- 2 new config toggles: `deprecated_feature_check`, `cost_efficiency_check`
- Test count increased from 134 to 257

[0.3.2]: https://github.com/Ayyankhan101/PipeChecker/compare/v0.3.1...v0.3.2

## [0.3.1] - 2026-07-02

### Changed
- Updated templates (rust, node, docker, gitlab-node) with real multi-job workflows
- Rewrote START_HERE.md, COMPLETE_GUIDE.md, QUICK_REFERENCE.md for v0.3.x accuracy
- Updated `.pipecheckrc.example.yml` with all 8 rule fields
- Cleaned up IMPROVEMENTS.md — removed stale "new!" markers, accurate status
- Fixed binary name references (`pipecheck` → `pipechecker`) in docs
- Added missing flags to documentation (--ci, --diff, --fix, --explain, --init, --no-permissions, --no-schema, --verbose, --quiet)

### Fixed
- npm publish: requires Automation token with 2FA bypass

[0.3.1]: https://github.com/Ayyankhan101/PipeChecker/compare/v0.3.0...v0.3.1

## [0.3.0] - 2026-06-27

### Added
- **Rule codes** — every issue now carries a machine-readable code (`PC001`–`PC018`) shown in output and JSON.
- **`--explain <CODE>`** — print a detailed explanation, rationale, and fix guidance for any rule code (e.g. `pipechecker --explain PC005`).
- **Permissions auditor** (`PC014`) — warns when GitHub Actions jobs have no explicit `permissions:` block, preventing silent inheritance of write-all token permissions.
- **`--ci` flag** — convenience flag that implies `--quiet --strict --format json`. Ideal for CI automation without having to remember three separate flags.
- **`--no-permissions` flag** — skip the new permissions auditor independently of other checks.
- **`permissions_check` config rule** — disable the permissions auditor in `.pipecheckerrc.yml`.
- **Embedded templates** — `--init` templates are now embedded at compile time via `include_str!()`, fixing path resolution when the binary is run from any directory.
- **Improved watch mode** — Replaced CPU-heavy 2-second polling with kernel-level file watching using the `notify` crate, making `--watch` instant and battery-friendly.

### Changed
- Refactored duplicated audit-loop in `main.rs` into a single `run_audits_on_files()` helper (eliminated ~80 lines of copy-paste).
- `print_issue()` helper now also displays the rule code in brackets (e.g. `[PC005]`) when present.
- Verbose mode now lists all 9 auditors instead of 6.
- Wired up all 18 rule codes — every auditor now assigns its designated code to issues.
- Verbose mode auditor list updated to reflect all active auditors.

### Fixed
- `--init --template <name>` no longer fails when run from a directory other than the project root.
- Fixed compile errors in `artifacts.rs` (`serde_yaml::Value` type mismatches).
- `--explain` error message now correctly shows `PC001-PC018` instead of `PC001-PC015`.

[0.3.0]: https://github.com/Ayyankhan101/PipeChecker/compare/v0.2.10...v0.3.0

## [0.2.10] - 2026-04-23

### Added
- **Template Library** — New `--init --template` flag to initialize workflows from pre-built templates.
- Templates: `node`, `rust`, `docker`, `gitlab-node`
- Usage: `pipechecker --init --template rust`
- **Self-loop detection** — DAG auditor now correctly detects and reports jobs that depend on themselves.
- **Enhanced Secret Detection** — Secrets auditor now analyzes environment variable keys (e.g., `API_KEY`, `PASSWORD`) in addition to values.

### Changed
- Bumped version to 0.2.10
- Improved cycle detection path reporting for complex dependency graphs.

[0.2.10]: https://github.com/Ayyankhan101/PipeChecker/compare/v0.2.9...v0.2.10

## [0.2.9] - 2026-04-22

### Fixed
- **NPM wrapper binary path fix** — Fixed npm package to correctly locate the binary inside platform-specific folders. Users can now run `npm install pipechecker` and use it immediately without errors.

### Changed
- Updated `bin/pipechecker.js` to append `/pipechecker` suffix to binary path

[0.2.8]: https://github.com/Ayyankhan101/PipeChecker/compare/v0.2.7...v0.2.8

## [0.2.7] - 2026-04-16

### Fixed
- **CircleCI global env vars now parsed** — secrets auditor now detects hardcoded secrets in CircleCI `environment:` top-level config
- **CircleCI service images now parsed** — Docker `:latest` tag checks now work for CircleCI services defined in job `docker:` entries

### Changed
- CircleCI parser now correctly extracts service images from multiple docker entries (2nd, 3rd, etc. images treated as services)

[0.2.7]: https://github.com/Ayyankhan101/PipeChecker/compare/v0.2.6...v0.2.7

## [0.2.6] - 2026-04-15

### Added
- **Timing metrics** — every audit now shows `⏱️ Checked in Xms` so you can see how fast PipeChecker is
- **`--quiet` / `-q` flag** — only output errors, suppress warnings and info. Perfect for CI pipelines
- **`--verbose` flag** — show diagnostic info including which auditors ran and per-severity counts
- **Timeout auditor** — warns when jobs lack `timeout-minutes` (GitHub), `timeout` (GitLab), or `max_time` (CircleCI). Prevents runaway CI jobs that waste money
- **`--fix` now pins Docker `:latest` tags** — auto-replaces `node:latest` → `node:20-alpine`, `postgres:latest` → `postgres:16-alpine`, and 11 other common images
- **Config file `rules:` toggles are now wired up** — `.pipecheckerrc.yml` can disable `circular_dependencies`, `missing_secrets`, or `docker_latest_tag` checks individually

### Changed
- `AuditOptions` now carries an optional `Rules` struct to control which auditors run
- All parsers (GitHub Actions, GitLab CI, CircleCI) now extract job timeout fields

[0.2.4]: https://github.com/Ayyankhan101/PipeChecker/compare/v0.2.3...v0.2.4

## [0.2.3] - 2026-04-12

### Fixed
- Eliminated clippy warnings (unused imports, needless borrows)
- Fixed false positive in secrets auditor: `${{ secrets.* }}` references no longer flagged as hardcoded secrets
- Added `#[cfg(test)]` to DAG test module (tests were compiling in release builds)
- Downgraded cargo-deny-action from v2 to v1 for CI compatibility
- Added `--all-features` flag to cargo-deny CI step
- Updated deny.toml with missing fields and additional allowed licenses (CC0-1.0, MPL-2.0, Unicode-3.0)
- Fixed job name matching in `find_job_line` to avoid partial prefix matches

## [0.2.2] - 2024-05-21

### Added
- GitHub Actions parser and validator (Full Support)
- Circular dependency detection for GitHub Actions
- Secrets auditing for environment variables
- Docker image validation for GitHub Actions
- Text and JSON output formats
- CLI with `--strict` and `--no-docker` flags
- Cross-platform support (Linux, macOS, Windows)
- Auto-detection of workflow files
- `--all` flag to check all workflows at once
- Pre-commit hook installer (`--install-hook`)
- Watch mode (`--watch`)
- Interactive TUI mode (`--tui`)
- Configuration file support (`.pipecheckrc.yml`)
- Better error messages with line numbers
- Ignore patterns

### Fixed
- Updated package name to `pipechecker` for consistency
- Improved provider detection using YAML structure inspection
- Corrected `--fix` flag behavior to exit gracefully
- Added proper error handling for unimplemented providers

### Changed
- GitLab CI and CircleCI support marked as **Coming Soon**
- Defaulted `check_docker_images` to `true` in `AuditOptions`

## [0.0.1] - 2024-04-07

### Added
- Initial project structure and concept
- Basic GitHub Actions parsing logic

[0.2.2]: https://github.com/Ayyankhan101/PipeChecker/compare/v0.0.1...v0.2.2
[0.0.1]: https://github.com/Ayyankhan101/PipeChecker/releases/tag/v0.0.1
