# PipeChecker

**Catch CI/CD pipeline mistakes on your laptop, before you push.** PipeChecker reads GitHub Actions, GitLab CI and CircleCI files, finds broken job graphs, missing time limits, risky permissions and hardcoded secrets, and tells you how to fix them. Its secret check is backed by a small neural network trained on real workflows.

[![CI](https://github.com/Ayyankhan101/PipeChecker/actions/workflows/ci.yml/badge.svg)](https://github.com/Ayyankhan101/PipeChecker/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/pipechecker.svg)](https://crates.io/crates/pipechecker)
[![npm](https://img.shields.io/npm/v/pipechecker.svg)](https://www.npmjs.com/package/pipechecker)
[![License](https://img.shields.io/badge/license-MIT%20%2F%20Apache--2.0-blue)](LICENSE-MIT)

## Install

```bash
cargo install pipechecker        # crates.io
npm install -g pipechecker       # npm (downloads the prebuilt binary)
```

Prebuilt binaries for Linux, macOS and Windows are on the [Releases](https://github.com/Ayyankhan101/PipeChecker/releases) page. From source: `cargo install --path .`

New to CI/CD pipelines? [Start here](docs/START_HERE.md) explains what PipeChecker does, how it works and how to use it in plain words.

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

Output formats (`--format`): `text`, `json`, `sarif`, and `github` (annotations on the pull request). A machine format puts one document on stdout, so you can pipe it.

Exit code: `0` clean, `1` an error was found (or a warning, with `--strict`; info never fails a run), `2` the tool could not do what you asked (broken config, no base branch for `--diff`, unreadable baseline).

## Three ways to look at it

| | Command | What you get |
|---|---|---|
| **Terminal report** | `pipechecker` | Findings with line numbers and a suggested fix |
| **Hacker TUI** | `pipechecker hack` | Animated scan: beam over the source, job graph, check tiles, the neural core firing |
| **Web dashboard** | `pipechecker gui` | Pick a folder: every pipeline with its problems, the jobs as an animated graph, a terminal that runs the real command, and for every value that could be a password the old rule next to the neural network |

`pipechecker hack` needs a terminal of at least 100x34. Keys: `space` pause, `←/→` next file, `r` replay, `s` skip, `+/-` speed, `[ ]` choose which value the neural core shows, `q` quit. With no file it scans the workflows in the current folder, then six built-in demos.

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

`pipechecker gui` listens on `127.0.0.1` only (default port 7878; if it is busy it uses the next free one). **Change…** next to the folder name opens a system window (macOS) or takes a pasted path, and the dashboard finds every YAML file under the folder and checks them all. The left list is sorted worst first, the middle panel shows the pipeline's jobs as an animated **Flow** graph (or the **Code**), and the right panel lists the **Problems** and a **Secret check**: for every value that could be a password, the old rule's verdict next to the brain's, with a score and a reason. **Test a value** lets you type one and watch the 64 neurons, and **Why this score?** shows which characters moved it. **Evidence** has the held-out numbers, five training runs and a calibration chart. The **terminal** along the bottom really runs `pipechecker` for every file you click and for anything you type; start a line with `/` for dashboard commands (`/help` lists them). **Real secret** and **Not a secret** buttons keep your verdicts as model features, never the values, in `~/.pipechecker/feedback.jsonl`. Light and dark follow your system. `--no-open` skips opening the browser.

## How it works

```
 .github/workflows/*.yml                                      ┌──────────────────────────────┐
 .gitlab-ci.yml          ┌────────┐   ┌──────────┐            │ auditors  PC001 … PC028      │   ┌─────────────┐
 .circleci/config.yml ──▶│ parser │──▶│ Pipeline │──────────▶ │  syntax · job graph · pins · │──▶│   report    │
                         └────────┘   │ jobs     │            │  timeouts · permissions ·    │   │ text · JSON │
                                      │ steps    │            │  cost · secrets (PC006)      │   │ SARIF · TUI │
                                      │ env      │            └──────────────┬───────────────┘   │ dashboard   │
                                      └──────────┘                           │ every env:/with:  └─────────────┘
                                                                             ▼ value
                                                                  learned secret detector
```

**Job graph checks** work on the `needs:` edges:

```
  build ──▶ test ──▶ deploy              build ◀──▶ deploy              lint ──▶ ??? (no such job)
  fine                                   PC005  loop, never starts      PC004  missing dependency
```

## The learned secret detector (PC006)

A name-based rule flags `TOKEN_URL: https://…/token` and misses a random-looking `PASSWORD`. PipeChecker keeps the exact rules for obvious cases and hands the rest to a 64-neuron network that reads the value itself.

```
 env:/with: value ─▶ exact filters ──── empty · ${{ ref }} · number · version · path · text · hash ──▶ skip
                          │ anything else
                          ▼
              character pieces + 14 numbers ─▶ 64 neurons ─▶ score 0…1
                          │
                          ▼
        (name looks secret AND score ≥ 0.2)  OR  score ≥ 0.5  ──▶ PC006 alarm
```

| Measured | Original rule | This detector |
|---|---|---|
| Real values flagged (31,667 values, 3,300 public workflows) | 1,349 | 10 (6 look like real keys) |
| False alarms per 1,000 look-alikes (held-out test) | 458 | 35 |
| F1 on the held-out test | 0.63 | 0.94 |
| Cost | | about 20 µs per value, 855 KB inside the binary |

The positives are generated from community credential formats, not leaked secrets, so precision on real data rests on a handful of values. Details, data and limits: [docs/ML_SECRET_DETECTOR.md](docs/ML_SECRET_DETECTOR.md). Turn it off with `ml_secret_detection: false`. The dashboard's Proof page shows the evidence, the training curve and the code.

## What it checks

| Group | Rules |
|---|---|
| Structure | PC001 empty pipeline · PC002 duplicate job · PC003 job without steps · PC012 no trigger · PC013 no `runs-on` · PC015 invalid YAML · PC026 unknown top-level key · PC027 expected key missing · PC028 GitLab include needs a look |
| Job graph | PC004 missing dependency · PC005 circular dependency |
| Secrets | PC006 hardcoded secret (learned) · PC007 secret reference (off unless you set `PC007: info`) · PC008 undeclared env var · PC023 insecure `pull_request_target` |
| Reproducibility | PC009 unpinned action · PC010 Docker `:latest` · PC019 deprecated action or command |
| Time and cost | PC011 no timeout (info; not checked on CircleCI, which has no job timeout) · PC020 timeout over 60 min · PC025 timeout far above real run times (`--run-history`) · PC021 no concurrency · PC022 large matrix without `fail-fast` |
| Safety | PC014 no `permissions:` · PC016 no `cancel-in-progress` · PC017 static cache key · PC018 artifact without retention |

GitHub Actions has the full set; GitLab CI gets the structure, graph, secret and timeout checks, and CircleCI the same without the timeout one. Run `pipechecker --explain PCxxx` for any rule.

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
```

The file is found in the current folder or any parent folder up to the git root. A broken file or a misspelled key stops the run (exit code 2) instead of being ignored. To silence one finding where it happens, comment the job:

```yaml
jobs:
  # pipechecker: ignore PC011      # on the job's line, or the comment lines directly above it
  build:
```

`# pipechecker: ignore-file PC011` silences a code for the whole file. There is no "ignore everything" form on purpose.

### Adopt it on a project that already has findings

Most real projects have some (on 3,302 public workflows, 46% have at least one warning, mostly PC014 and PC016). Record what is there now, then fail only on what is new:

```bash
pipechecker --all --write-baseline .pipechecker-baseline.json   # commit this file
pipechecker --all --strict --baseline .pipechecker-baseline.json
```

A finding is matched by file, rule code, job and message, not by line number, so editing a file does not wake up old findings.

## In CI and git

```yaml
# .github/workflows/pipecheck.yml
on: [push, pull_request]
jobs:
  pipecheck:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - uses: Ayyankhan101/PipeChecker/.github/actions/pipecheck@main
        with: { strict: "true" }      # path (file or folder), strict, format, baseline, diff, diff-branch
```

Findings appear as annotations on the pull request (`format: github`, the default). For `diff: "true"`, check out with `fetch-depth: 0` so the base branch is there; the pull request's target is used automatically.

`pipechecker --install-hook` adds a pre-commit hook. `pipechecker --watch` re-checks on every save. `pipechecker --init --template node` writes a starter workflow (`node`, `rust`, `docker`, `gitlab-node`).

### Details worth knowing

- **`--diff` base.** `--diff-branch NAME`, else the pull or merge request target a CI system announces (`GITHUB_BASE_REF`, `CI_MERGE_REQUEST_TARGET_BRANCH_NAME`), else the remote's default branch, else `main` or `master`. Changes you have not committed yet count. If no base can be found the run stops with exit code 2 and says how to fix it; it never reports "nothing changed" because it could not look.
- **`--fix`** adds a version to a known action that has none and pins a `:latest` Docker image to a known version (about 50 actions and images, for example `actions/checkout` to `@v7` and `node:latest` to `node:24-alpine`). It touches only those lines and edits the file in place without a backup, so commit first; `--fix --fix-dry-run` previews. The dashboard's Apply fix keeps a copy in `.pipechecker-backups/`.
- **Pre-commit hook.** `--install-hook` runs `pipechecker --all --strict` before a commit that stages workflow files. Info-only findings never block a commit.
- **PC025** is off unless you pass `--run-history runs.json` (recent run durations). It warns when a job's time limit is at least 10 times longer than the workflow ever runs.
- **Dashboard flags.** `pipechecker gui` takes `--port`, `--dir` and `--no-open`. `--library` is still accepted but the current dashboard does not show it.
- If `pipechecker` is not found after `npm install -g`, put npm's global bin directory on your `PATH`.

## Project layout

```
src/parsers/      GitHub, GitLab and CircleCI parsers      src/auditors/     one module per rule family
src/auditors/secrets.rs, secret_model.rs   exact filters + the neural network (weights: src/ml/secret_model.json)
src/gui*.rs, src/gui/   web dashboard           src/hack.rs   animated terminal UI
ml/               training code, experiments, results and the numbers behind the dashboard's Evidence panel (see ml/README.md)
```

More: [docs/](docs/index.md) · [CHANGELOG](CHANGELOG.md) · [Contributing](docs/CONTRIBUTING.md)

## License

MIT or Apache-2.0, at your option.
