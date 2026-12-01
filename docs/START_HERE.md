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

Exit code is non-zero when errors are found (or warnings, with `--strict`).

## Three ways to see the result

| Command | What you get |
|---|---|
| `pipechecker` | A text report with line numbers and fixes |
| `pipechecker hack` | An animated terminal scan: job graph, check tiles, the secret detector's neurons firing |
| `pipechecker gui` | A browser control panel for your project: edit, check, fix, config, console, plus a Proof page |

## What it checks

| Group | Rules |
|---|---|
| Structure | PC001 empty pipeline, PC002 duplicate job, PC003 job without steps, PC012 no trigger, PC013 no `runs-on`, PC015 invalid YAML |
| Job graph | PC004 missing dependency, PC005 circular dependency |
| Secrets | PC006 hardcoded secret (learned detector), PC007 secret reference, PC008 undeclared env var, PC023 insecure `pull_request_target` |
| Reproducibility | PC009 unpinned action, PC010 Docker `:latest`, PC019 deprecated action or command |
| Time and cost | PC011 no timeout, PC020 timeout over 60 min, PC021 no concurrency, PC022 large matrix without `fail-fast`, PC025 timeout far above real run times (`--run-history`) |
| Safety | PC014 no `permissions:`, PC016 no `cancel-in-progress`, PC017 static cache key, PC018 artifact without retention |

## Everyday commands

```bash
pipechecker --all --strict       # warnings fail too
pipechecker --diff               # only files changed since main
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
```

## Supported platforms

GitHub Actions (`.github/workflows/*.yml`), GitLab CI (`.gitlab-ci.yml`) and CircleCI (`.circleci/config.yml`).

More: [Complete guide](COMPLETE_GUIDE.md) · [Quick reference](QUICK_REFERENCE.md) · [Terminal UI](TUI_GUIDE.md) · [Secret detector](ML_SECRET_DETECTOR.md)
