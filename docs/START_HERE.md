# Getting started with PipeChecker

PipeChecker reads your CI/CD pipeline files and finds mistakes **before** you push: broken job graphs, missing time limits, risky permissions, unpinned actions and hardcoded secrets.

## Install

```bash
cargo install pipechecker        # crates.io
npm install -g pipechecker       # npm (ships prebuilt binaries)
```

## First run

```bash
pipechecker                      # auto-detect the pipeline in this folder
pipechecker --all                # every workflow file
pipechecker .github/workflows/ci.yml
pipechecker --explain PC005      # what a rule means and how to fix it
```

Exit code: `0` clean, `1` an error was found (or a warning, with `--strict`), `2` the tool could not do what you asked (broken config, no base branch for `--diff`).

## Three ways to see the result

| Command | What you get |
|---|---|
| `pipechecker` | A text report with line numbers and fixes |
| `pipechecker hack` | An animated terminal scan: job graph, check tiles, the secret detector's neurons firing |
| `pipechecker gui` | A browser control panel for your project: edit, check, fix, config, console, plus a Proof page |

## What it checks

Structure, the job graph, secrets, pinned versions, time limits, permissions and cost: 27 rules, `PC001` to `PC028`. The full table is in the [Complete guide](COMPLETE_GUIDE.md#rules); `pipechecker --explain PC006` explains any one of them.

## Everyday commands

```bash
pipechecker --all --strict       # warnings fail too
pipechecker --diff               # only workflow files changed on this branch
pipechecker --fix                # pin unversioned actions and :latest images (--fix-dry-run to preview)
pipechecker --init --template node
pipechecker --install-hook       # check before every commit
pipechecker --watch              # re-check on every save
pipechecker --ci                 # quiet, strict, JSON: for pipelines
```

## Configure

`.pipecheckerrc.yml` in your project root (copy `.pipecheckerrc.example.yml`):

```yaml
ignore:
  - .github/workflows/old-*.yml
rules:
  timeout_validation: false      # turn a check off
  ml_secret_detection: true      # the learned detector for PC006
  PC011: info                    # or set one rule by its code: off, info, warning or error
```

## Supported platforms

GitHub Actions (`.github/workflows/*.yml`), GitLab CI (`.gitlab-ci.yml`) and CircleCI (`.circleci/config.yml`).

More: [Complete guide](COMPLETE_GUIDE.md) · [Terminal UI](TUI_GUIDE.md) · [Secret detector](ML_SECRET_DETECTOR.md)
