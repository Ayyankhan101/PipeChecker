# PipeChecker

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/hero-dark.svg">
    <img alt="Three job graphs: build, test, deploy is fine; build and deploy waiting on each other is PC005, a circular dependency; lint needing a missing job is PC004" src="docs/assets/hero-light.svg" width="720">
  </picture>
</p>

**Catch CI/CD pipeline mistakes on your laptop, before you push.** PipeChecker reads GitHub Actions, GitLab CI and CircleCI files, finds broken job graphs, missing time limits, risky permissions and hardcoded secrets, and tells you how to fix them. Its secret check is backed by a small neural network trained on real workflows.

[![CI](https://github.com/Ayyankhan101/PipeChecker/actions/workflows/ci.yml/badge.svg?branch=develop)](https://github.com/Ayyankhan101/PipeChecker/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/pipechecker.svg)](https://crates.io/crates/pipechecker)
[![npm](https://img.shields.io/npm/v/pipechecker.svg)](https://www.npmjs.com/package/pipechecker)
[![License](https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-blue)](LICENSE-MIT)

## Install

```bash
cargo install pipechecker        # crates.io
npm install -g pipechecker       # npm (downloads the prebuilt binary)
```

Prebuilt binaries for Linux, macOS and Windows, each on x64 and ARM64, are on the [Releases](https://github.com/Ayyankhan101/PipeChecker/releases) page. The npm package includes all six, Windows ARM64 included since 0.7.1. From source: `cargo install --path .`

New to CI/CD pipelines? [Start here](docs/START_HERE.md) explains what PipeChecker does, how it works and how to use it in plain words.

### Use it as a library

The checks are also a Rust crate. The command-line program, the dashboard, the animated terminal screen and the file watcher sit behind the `app` feature, which is on by default. A project that only wants the checks turns it off and builds just serde, serde_yaml_ng, serde_json, petgraph, thiserror and regex:

```toml
pipechecker = { version = "0.7.11", default-features = false }
```

## Use it

```bash
pipechecker                      # every workflow in the project (same as --all)
pipechecker ci.yml               # one file
pipechecker .github/workflows    # every workflow in a folder
pipechecker --diff               # only workflow files changed on this branch
pipechecker --fix                # apply safe fixes (--fix-dry-run to preview)
pipechecker --explain PC006      # what a rule means and how to fix it
pipechecker --ci                 # strict, quiet, JSON: for pipelines
```

Output formats (`--format`): `text`, `json`, `json-v2`, `sarif`, and `github` (annotations on the pull request). A machine format puts one document on stdout, so you can pipe it. A finding the learned detector decided carries its score: `ml_score` (0 to 1) in JSON, `rank` (0 to 100) and `properties.mlScore` in SARIF. Rule-based findings have none, because they are exact.

For a program, use `json-v2`: one object, for one file or many. `status` is `complete`, `partial` (some files could not be checked) or `failed` (none could), `errors` lists those files with the reason, and `policyResult` is `pass`, `fail` or `unknown`. Plain `json` leaves a file that could not be checked out of its list and says so only on stderr. Whatever the format, read the exit code too, and in `json-v2` read `status`: a report with no findings is not a clean result when files are missing from it.

Exit code: `0` clean, `1` an error was found (or a warning, with `--strict`; info never fails a run) or a file could not be checked, `2` the tool could not do what you asked (broken config, no base branch for `--diff`, unreadable baseline, a report that could not be written).

Use `pipechecker artifact-trace WORKFLOW.yml` to investigate where a GitHub Actions workflow declares the upload for a named artifact. [Artifact tracing guide](docs/ARTIFACT_TRACE.md)

Try `pipechecker timing --history runs-v1.json` to surface sustained slowdowns in GitHub Actions. [Timing pilot and input format](docs/TIMING.md)

### Explain a failed build

```bash
pipechecker why build.log
gh run view 123 --log-failed | pipechecker why - --format json
```

`why` shows likely failure lines with their original line numbers, a failure category, and a suggested next step.
Rules for specific error messages and a small bundled learned classifier (a linear model over the failed step) run
offline. When the score is low or the excerpt has little evidence of a failure,
`why` shows two likely categories and marks the result `unsure`. Use the log lines to confirm the cause.
`why` puts the first real error ahead of noise from later cleanup steps. A log that ends in a successful build, for
example a retry that passed or Maven's `BUILD SUCCESS`, gets no failure diagnosis.
See the [held-out evaluation](ml/README.md#what-should-classify-build-failures-in-pipechecker-why).

## See it

The dashboard (`pipechecker gui`) draws every pipeline's jobs as a graph, lists the problems with a fix for each, and shows, for every value that could be a password, the old rule's verdict next to the neural network's.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/dashboard-flow-dark.png">
    <img alt="Dashboard Flow view: a pipeline drawn as a job graph with problem badges on the jobs" src="docs/assets/dashboard-flow-light.png" width="720">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/dashboard-secrets-dark.png">
    <img alt="Dashboard Secret check: each value with the old rule verdict, the learned detector score and a reason" src="docs/assets/dashboard-secrets-light.png" width="720">
  </picture>
</p>

**Try it in the browser:** the [live page](https://ayyankhan101.github.io/PipeChecker/) shows CLI findings on sample pipelines and lets you score a value with the browser port of the network and forest. The [artifact demo](https://ayyankhan101.github.io/PipeChecker/artifact-trace.html) shows four traces, including a name mismatch, and lets you inspect the CLI JSON for each one. The demos and screenshots use synthetic workflows.

## Four ways to look at it

| | Command | What you get |
|---|---|---|
| **Terminal report** | `pipechecker` | Findings with line numbers and a suggested fix |
| **Findings browser** | `pipechecker tui` | Files, findings and the source around each one in your terminal. `f` previews a fix, `s` silences a finding with a comment (`S` every one of its rule in the file), `b` records it in a baseline (`B` likewise), `u` puts an earlier copy of the file back, `x` explains a finding and what each part of the secret detector made of it, `H` lists what comments and the baseline hide, `v` keeps your verdict on a secret finding, `e` opens your editor at the line. Each shows what it will do and writes only after you answer it |
| **Hacker TUI** | `pipechecker hack` | Animated scan: beam over the source, job graph, check tiles, the neural core firing |
| **Web dashboard** | `pipechecker gui` | Pick a folder: every pipeline with its problems, the jobs as an animated graph, a terminal that runs the real command, and for every value that could be a password the old rule next to the neural network |

`pipechecker tui` needs a terminal of at least 30x8 (it uses three columns from 100 wide). `?` lists the keys. See the [guide](docs/TUI_GUIDE.md).

Use the CLI or the local dashboard's terminal for artifact tracing and the timing pilot. In the dashboard's terminal, type `artifact-trace WORKFLOW.yml` or `timing --history runs-v1.json` with files inside the selected folder. The animated TUI shows audit findings, the job graph and the secret detector.

`pipechecker hack` needs a terminal of at least 100x34. Keys: `space` pause, `←/→` next file, `r` replay, `s` skip, `+/-` speed, `[ ]` choose which value the neural core shows, `q` quit. With no file it scans the workflows in the current folder, then six built-in demos.

<details>
<summary>What <code>pipechecker hack</code> looks like (a captured frame)</summary>

```
┌╡ SOURCE · demo:risky ╞───────────────────┐┌╡ JOB GRAPH ╞─────────────────────────────────────────────┐
│  1   name: Deploy                        ││ ┌──────────────┐                                         │
│  2   on:                                 ││ │ deploy    ●6 │                                         │
│  3     push:                             ││ └──────────────┘                                         │
│  4       branches: [main]                ││  ▪▪▪                                                     │
│  5                                       ││                                                          │
│  6   env:                                ││                                                          │
│  7     NODE_VERSION: 20                  ││                                                          │
│  8                                       ││                                                          │
│  9   jobs:                               │└──────────────────────────────────────────────────────────┘
│ 10 ●   deploy:                           │┌╡ CHECKS ╞──────────────────┐┌╡ NEURAL CORE · 64 neurons ╞┐
│ 11 ●     runs-on: ubuntu-latest          ││[✓] STRUCTURE ········ clear││ DEPLOY_PASSWORD            │
│ 12 ●     env:                            ││[✓] JOB ORDER ········ clear││ = Zx9Q•••••••••••• (24)    │
│ 13         GITHUB_TOKEN: ${{ github.token││[!] SECRETS ·········· 3 HIT││                            │
│ 14         RELEASE_COMMIT: 3f2a9c1d4e5b6a││[!] VERSIONS ········· 1 HIT││ ·  ●  ·  ●  ·  ·  ·  ·     │
│ 15         DEPLOY_PASSWORD: Zx9Qm2LkP7vR4││[!] TIME LIMITS ······ 1 HIT││ ·  ·  ·  ●  ·  ·  ·  ·     │
│ 16         DATABASE_URL: postgres://admin││[!] PERMISSIONS ······ 1 HIT││ ·  ·  ·  ·  ·  ·  ·  ●     │
│ 17         BUILD_NAME: release-candidate-││[✓] DUPLICATES ······· clear││ ·  ·  ·  ·  ·  ·  ·  ·     │
└──────────────────────────────────────────┘│[✓] CACHES ··········· clear││ ●  ·  ●  ·  ·  ·  ·  ·     │
┌╡ EVENT LOG ╞─────────────────────────────┐│[✓] MATRIX ··········· clear││ ·  ·  ·  ·  ·  ·  ·  ·     │
│[00:03.51] check cost :: 1 HIT            ││[✓] OUTDATED ········· clear││ ·  ·  ·  ·  ·  ·  ·  ·     │
│[00:03.68] check run history :: n/a       ││[!] COST ············· 1 HIT││ ·  ·  ·  ·  ·  ·  ·  ·     │
│[00:04.05] brain DEPLOY_PASSWORD :: 37% ::││[-] RUN HISTORY ········ n/a││                            │
│[00:04.70] brain DATABASE_URL :: 100% :: A││                            ││ [█████░░░┃░░░░░░░]  37%    │
│[00:05.35] brain BUILD_NAME :: 0% :: quiet││                            ││ ▲ ALARM   old rule: alarm  │
│[00:06.00] brain server :: 0% :: quiet    ││                            ││ Σ -0.7  b +0.2  = -0.5     │
│[00:06.65] brain password :: 45% :: ALARM ││                            ││ 3 other values skipped by e│
│[00:07.30] done :: 0 fix / 6 warn / 1 tip ││                            ││                            │
└──────────────────────────────────────────┘└────────────────────────────┘└────────────────────────────┘
 q quit · space pause · ←/→ file · r replay · s skip · +/- speed · [ ] value · ↑↓ scroll    LIVE 4/8 x1
```

</details>

`pipechecker gui` listens on `127.0.0.1` only (default port 7878; if it is busy it uses the next free one). **Change…** next to the folder name opens a system window (macOS) or takes a pasted path, and the dashboard finds every YAML file under the folder and checks them all. The left list is sorted worst first, the middle panel shows the pipeline's jobs as an animated **Flow** graph (or the **Code**), and the right panel lists the **Problems** and a **Secret check**: for every value that could be a password, the old rule's verdict next to the brain's, with a score and a reason. **Test a value** lets you type one and watch the 64 neurons, and **Why this score?** shows which characters moved it. **Evidence** has the held-out numbers, five training runs and a calibration chart. **Explain a log** takes a pasted CI log, or a log file, and shows what `pipechecker why` makes of it. **Experiment: big model → small model** shows a recorded research run that `why` does not use: a large CodeBERT model helped train a small one. Both missed their quality gates, and nothing in the recorded run runs live. From 0.7.4 on, that dialog has a **Try it** tab: **Run it** runs the small model on a line you type, and **Teach it** is a toy that shows how the big model's answer teaches a small one. The big model is not in the program; the small one is in the program from 0.7.4 on, only for that tab. The **terminal** along the bottom really runs `pipechecker` for every file you click and for anything you type; start a line with `/` for dashboard commands (`/help` lists them). **Real secret** and **Not a secret** buttons keep your verdicts as model features, never the values, in `~/.pipechecker/feedback.jsonl`. Light and dark follow your system. `--no-open` skips opening the browser.

## How it works

Files go through a parser into one common `Pipeline` model; every auditor reads that model, and every value that could be a password also goes to the learned detector. The report comes out as text, JSON, SARIF, GitHub annotations, the terminal UI or the dashboard.

```mermaid
flowchart LR
  A[".github/workflows/*.yml<br/>.gitlab-ci.yml<br/>.circleci/config.yml"] --> B[parser]
  B --> C["Pipeline<br/>jobs · steps · env"]
  C --> D["auditors PC001 … PC034<br/>syntax · job graph · pins · timeouts<br/>permissions · cost · secrets"]
  C -- "every env: / with: value" --> E["learned secret<br/>detector (PC006)"]
  E --> D
  D --> F["report<br/>text · JSON · SARIF · annotations<br/>terminal UI · dashboard"]
```

**Job graph checks** work on the `needs:` edges. The picture at the top of this page shows the three cases: a fine order, a loop that never starts (PC005) and a dependency on a job that does not exist (PC004).

## The learned secret detector (PC006)

A name-based rule flags `TOKEN_URL: https://…/token` and misses a random-looking `PASSWORD`. PipeChecker keeps the exact rules for obvious cases and hands the rest to a 64-neuron network and a 200-tree forest that read the value itself (the verdict is the average of their scores).

```mermaid
flowchart TD
  V["env: / with: value"] --> F{"exact filters match?<br/>empty · reference · number · version · path · text · hash"}
  F -- yes --> U
  F -- no --> N["character pieces + 14 numbers<br/>64 neurons + 200 trees, score 0 to 1"]
  N --> R{"name looks secret AND score ≥ 0.2<br/>OR score ≥ 0.5"}
  R -- yes --> A["PC006 alarm"]
  R -- no --> U{"anything inside?<br/>base64 · hex · percent · quotes · URL · connection string · JSON"}
  U -- "yes: judge it the same way" --> F
  U -- no --> Q["quiet"]
```

A score in the unsure band (4.8% to 32%) is marked as worth a person's look. Disguised credentials went from 0% to 76.5% caught in 0.6.8 on the disguises it was attacked with ([details](docs/ML_SECRET_DETECTOR.md#attacking-it-disguised-values-068)).

What it changes on 3,300 real public workflows (31,667 values):

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/funnel-dark.svg">
    <img alt="Bar chart: the original rule flags 1,349 real values, exact filters 690, the shipped model 9, of which 6 look like real keys" src="docs/assets/funnel-light.svg" width="720">
  </picture>
</p>

And on the held-out test, where the right answers are known:

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/false-alarms-dark.svg">
    <img alt="Bar chart of false alarms per 1,000 look-alike values: original rule 457.7, rule plus exact filters 328.7, previous model 137.4, shipped model 17.6" src="docs/assets/false-alarms-light.svg" width="720">
  </picture>
</p>

| Measured | Original rule | This detector |
|---|---|---|
| Real values flagged (31,667 values, 3,300 public workflows) | 1,349 | 9 (6 look like real keys) |
| False alarms per 1,000 look-alikes (held-out test) | 458 | 18 |
| F1 on the held-out test | 0.63 | 0.96 |
| Cost | | about 50 µs per value, 1.2 MB of model files inside the binary |

**A neural network is not obviously the right tool here, and the repo says so.** Trained alone on the same data, gradient-boosted trees score a little higher than the network, and logistic regression is close. That is why a forest of trees now votes beside the network:

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/baselines-dark.svg">
    <img alt="Bar chart of F1: entropy only 0.622, logistic regression 0.940, gradient-boosted trees 0.969, the neural network half of the shipped detector 0.953" src="docs/assets/baselines-light.svg" width="720">
  </picture>
</p>

The positives are generated from community credential formats, not leaked secrets, so precision on real data rests on a handful of values. Details, data and limits: [docs/ML_SECRET_DETECTOR.md](docs/ML_SECRET_DETECTOR.md). Turn it off with `ml_secret_detection: false`. The dashboard's Evidence page shows the same numbers.

<details>
<summary>More evidence: training curves and calibration</summary>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/training-dark.svg">
    <img alt="Two line charts of the network's training, loss and validation average precision per epoch, for two stages; the shipped stage 2 peaks at epoch 6" src="docs/assets/training-light.svg" width="720">
  </picture>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/calibration-dark.svg">
    <img alt="Reliability diagram of the network without the forest: mean predicted score against the fraction that were secrets, in ten bins, close to the diagonal" src="docs/assets/calibration-light.svg" width="720">
  </picture>
</p>

</details>

## Where ML goes next

PC006 combines a 64-neuron network with a 200-tree forest. The experiments in [`ml/`](ml/README.md) compare learned approaches against simpler baselines on held-out repositories. The artifact ranker and word matching each ranked the declared producer first in 47 of 49 held-out cases when visible word overlap was required. The shipped artifact tracer uses exact declarations and word matching.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/fix-rates-dark.svg">
    <img alt="Bar chart of how often each rule's findings get fixed, from PC014 at 18.1 percent to PC016 at 0 percent, against an overall rate of 5.8 percent" src="docs/assets/fix-rates-light.svg" width="720">
  </picture>
</p>

The ranked plan is in [docs/ML_ROADMAP.md](docs/ML_ROADMAP.md). The first two stages are done: findings the model decides now carry its score (`ml_score` in JSON, `rank` in SARIF), and the model was measured on 250 GitLab CI and 250 CircleCI files. On 900 files of each, the network alone flagged 4 of 1,253 CircleCI values and 33 of 3,825 GitLab values, about 2 and 5 times its rate on GitHub values it never trained on, with intervals too wide to pass or fail the planned 3x gate (half the GitLab flags come from one file). The write-up says what the flags were, and a gap it exposed in the exact filters (key fingerprints) is fixed; the model was not retrained. After the forest and further exact filters (v0.6.4), a review of 2,000 GitLab CI and 2,064 CircleCI files found five false alarms among 8,067 GitLab values and none among 3,552 CircleCI values. The `permissions:` suggester was tried next: a learned model did not clear its gate against a plain table (0.483 against 0.449 exact match, 0.05 needed), so PC014 now names the permissions a job needs at least from a lookup table, and says it is not ML. After that, the tree forest added to the network for the secret check beat the network alone on held-out data and shipped. A per-team head fitted from your own verdicts is built and opt-in (`pipechecker train-feedback`), but has only been checked on simulated users. A script-risk model and a graph model failed their gates, so the exact rule PC029 stays. Flagging a workflow that differs from the rest of its folder failed a blind review; its one useful piece, a checkout without `persist-credentials: false`, shipped in 0.6.7 as the plain, off-by-default rule PC030, with no model behind it. In 0.6.8 the secret check was attacked with disguised values: retraining did not help and a plain unwrapping rule did, and a character network added as a third voter failed its gate.

## What it checks

```mermaid
pie showData title 33 rules by group
  "Structure" : 11
  "Job graph" : 2
  "Secrets" : 5
  "Reproducibility" : 3
  "Time and cost" : 5
  "Safety" : 7
```

| Group | Rules |
|---|---|
| Structure | PC001 empty pipeline · PC002 duplicate job · PC003 job without steps · PC012 no trigger · PC013 no `runs-on` · PC015 invalid YAML · PC026 unknown top-level key, or a job or step key one letter off · PC027 expected key missing · PC028 GitLab include needs a look · PC033 `steps.x`, `needs.x` or `inputs.x` that does not exist · PC034 `if:` that is always true |
| Job graph | PC004 missing dependency · PC005 circular dependency |
| Secrets | PC006 hardcoded secret (learned) · PC007 secret reference (off unless you set `PC007: info`) · PC008 undeclared env var · PC023 insecure `pull_request_target` · PC029 script injection (`${{ github.event… }}` written into a `run:` script) |
| Reproducibility | PC009 unpinned action · PC010 Docker `:latest` · PC019 deprecated action or command |
| Time and cost | PC011 no timeout (info; not checked on CircleCI, which has no job timeout) · PC020 timeout over 60 min · PC025 timeout far above real run times (`--run-history`) · PC021 no concurrency · PC022 large matrix without `fail-fast` |
| Safety | PC014 no `permissions:` · PC016 `cancel-in-progress` not set (info) · PC017 static cache key · PC018 artifact without retention · PC030 checkout keeps the job token (off unless you set `PC030: info`) · PC031 action follows a branch such as `@main` (info) · PC032 action not pinned to a full commit: a tag, a short commit or a branch that PC031 does not name (off unless you set `PC032: info`) |

GitHub Actions has the full set; GitLab CI gets the structure checks (without PC033 and PC034) and the graph, secret and timeout checks, and CircleCI the same without the timeout one. Run `pipechecker --explain PCxxx` for any rule.

## Configure

`.pipecheckerrc.yml` (also `.pipecheckerrc.yaml`, `.pipechecker.yml`, or `--config PATH`):

```yaml
ignore:
  - .github/workflows/experimental-*.yml
rules:
  ml_secret_detection: true     # switch a whole check on or off by name
  timeout_validation: true
  PC011: warning               # set one rule by its code: off, info, warning or error
  PC007: info                  # off until you ask for it
  PC030: info                  # also off until you ask for it
  PC032: info                  # also off until you ask for it
```

The file is found in the current folder or any parent folder up to the git root. A broken file or a misspelled key stops the run (exit code 2) instead of being ignored. To silence one finding where it happens, comment the job:

```yaml
jobs:
  # pipechecker: ignore PC011      # on the job's line, or the comment lines directly above it
  build:
```

In a GitHub Actions file, a comment on the first line of a step, or in the comment lines directly above it (for example above `- name:`), silences that code for the whole step. `# pipechecker: ignore-file PC011` silences a code for the whole file. There is no "ignore everything" form on purpose.

### Adopt it on a project that already has findings

Most real projects have some (on 3,413 public workflows, 30% have at least one warning or error, mostly PC014). Record what is there now, then fail only on what is new:

```bash
pipechecker --all --write-baseline .pipechecker-baseline.json   # commit this file
pipechecker --all --strict --baseline .pipechecker-baseline.json
```

A finding is matched by file, rule code, job and message, not by line number, so editing a file does not wake up old findings. If any workflow fails to load or parse, `--write-baseline` exits with status 1 and leaves the existing baseline file unchanged, so a broken file never wipes your saved findings.

## In CI and git

```yaml
# .github/workflows/pipecheck.yml
on: [push, pull_request]
jobs:
  pipecheck:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - uses: Ayyankhan101/PipeChecker/.github/actions/pipecheck@v0.7.11
        with: { strict: "true" }      # path (file or folder), strict, format, baseline, diff, diff-branch, version
```

The tag after the `@` also decides which PipeChecker release the Action installs: `@v0.7.11` installs PipeChecker 0.7.11, and checks the download against the release's `SHA256SUMS` list. For the strictest setup, pin the Action to the full commit of the release (40 characters) and name the release yourself on the `with:` line, because a commit does not tell the Action which release you mean: `with: { strict: "true", version: v0.7.11 }`. You find the commit on the release's tag page on GitHub, or with `git rev-list -n 1 v0.7.11` in a clone. If you already use `@main`: PipeChecker 0.7.11 finds that line as PC031, an Info note. It does not fail your run. The Action's default output (`format: github`) shows Info notes only when you add `args: --verbose`. Change `@main` to `@v0.7.11` and the note goes away.

Errors and warnings appear as annotations on the pull request (`format: github`, the default). Info notes are annotated only when you add `args: --verbose`; without it (and without `--quiet`), the job log says how many were not shown. For `diff: "true"`, check out with `fetch-depth: 0` so the base branch is there; the pull request's target is used automatically.

To run PipeChecker through the [pre-commit](https://pre-commit.com) tool, add this to `.pre-commit-config.yaml`:

```yaml
repos:
  - repo: https://github.com/Ayyankhan101/PipeChecker
    rev: v0.7.11
    hooks:
      - id: pipechecker
```

The hook stops a commit on errors and on warnings, like `--install-hook` does (a value that could be a password is a warning). Info notes never stop a commit. To stop on errors only, set the arguments yourself under the hook in your own `.pre-commit-config.yaml`:

```yaml
    hooks:
      - id: pipechecker
        args: [--all]
```

Many existing workflows have at least one warning, most often a missing `permissions:` block (PC014), so the first commit that touches a workflow may be stopped. Fix the warning, give the rule another level in `.pipecheckerrc.yml` (see [Configure](#configure)), or use the `args: [--all]` override above.

The first run builds PipeChecker from source, which takes a few minutes (pre-commit installs Rust for this if it is not there). It builds with freshly resolved dependencies, not the ones pinned in the repository's `Cargo.lock`.

`pipechecker --install-hook` adds a pre-commit hook. `pipechecker --watch` re-checks on every save. `pipechecker --init --template node` writes a starter workflow (`node`, `rust`, `docker`, `gitlab-node`).

### Details worth knowing

- **`--diff` base.** `--diff-branch NAME`, else the pull or merge request target a CI system announces (`GITHUB_BASE_REF`, `CI_MERGE_REQUEST_TARGET_BRANCH_NAME`), else the remote's default branch, else `main` or `master`. Changes you have not committed yet count. If no base can be found the run stops with exit code 2 and says how to fix it; it never reports "nothing changed" because it could not look.
- **`--fix`** adds a version to a known action that has none and pins a `:latest` Docker image to a known version (about 50 actions and images, for example `actions/checkout` to `@v7` and `node:latest` to `node:24-alpine`). It touches only those lines and edits the file in place without a backup, so commit first; `--fix --fix-dry-run` previews. In the terminal browser, `f` makes the same fix and keeps a copy in `.pipechecker-backups/`.
- **Pre-commit hook.** `--install-hook` runs `pipechecker --all --strict` before a commit that stages workflow files. Info-only findings never block a commit.
- **PC025** is off unless you pass `--run-history runs.json` (recent run durations). It warns when a job's time limit is at least 10 times longer than the workflow ever runs.
- **Dashboard flags.** `pipechecker gui` takes `--port`, `--dir` and `--no-open`. `--library` is still accepted but the current dashboard does not show it.
- If `pipechecker` is not found after `npm install -g`, put npm's global bin directory on your `PATH`.

## Project layout

```
src/parsers/      GitHub, GitLab and CircleCI parsers      src/auditors/     one module per rule family
src/auditors/secrets.rs, secret_model.rs, trees.rs   exact filters + the network and the tree forest (weights: src/ml/)
src/gui*.rs, src/gui/   web dashboard           src/hack.rs   animated terminal UI
site/             the live page (plain JS, built into GitHub Pages)       docs/assets/   README charts, made by make_charts.py
ml/               training code, experiments, results and the numbers behind the dashboard's Evidence panel (see ml/README.md)
```

More: [docs/](docs/index.md) · [CHANGELOG](CHANGELOG.md) · [Contributing](docs/CONTRIBUTING.md)

## License

MIT or Apache-2.0, at your option.
