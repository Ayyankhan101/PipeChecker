# Pipechecker User Guide

## Overview

Pipechecker is a CLI tool that validates CI/CD pipeline configurations locally. It catches errors before you push — saving CI minutes and developer frustration.

### Supported Platforms

- **GitHub Actions** — `.github/workflows/*.yml`
- **GitLab CI** — `.gitlab-ci.yml`
- **CircleCI** — `.circleci/config.yml`

## Installation

### From Source (Cargo)

```bash
cargo install pipechecker
```

### From npm

```bash
npm install -g pipechecker
```

## Usage

### Basic

```bash
pipechecker
```

Auto-detects the first workflow file in your project and runs all auditors.

### Check All Workflows

```bash
pipechecker --all
```

Discovers all workflow files and audits every one.

### Check Specific File

```bash
pipechecker .github/workflows/deploy.yml
```

### Diff Mode

Check only files changed since a base branch:

```bash
pipechecker --diff --diff-branch main
```

## Flags

| Flag | Description |
|------|-------------|
| `--all` | Check all discovered workflows |
| `--strict` | Treat warnings as errors |
| `--ci` | CI mode: `--quiet --strict --format json` |
| `--quiet` | Only show errors |
| `--verbose` | Show diagnostic info & auditor list |
| `--format json` | JSON output |
| `--diff` | Only check changed files |
| `--diff-branch <name>` | Base branch for diff (default: main) |
| `--watch` | Watch for changes and re-check |
| `--tui` | Plain terminal file browser |
| `hack` (subcommand) | Animated terminal scan |
| `gui` (subcommand) | Browser control panel (`--port`, `--dir`, `--library`, `--no-open`) |
| `--fix-dry-run` | With `--fix`, show the changes without writing |
| `--run-history <file>` | Run durations for PC025 |
| `--format sarif` | SARIF output for code scanning |
| `--fix` | Auto-fix unpinned actions / Docker images |
| `--no-pinning` | Skip action pinning checks |
| `--no-permissions` | Skip permissions checks |
| `--no-schema` | Skip schema validation |
| `--explain <CODE>` | Show detailed explanation for a rule |
| `--init --template <name>` | Scaffold a workflow from template |
| `--install-hook` | Install git pre-commit hook |

## Rules

Run `pipechecker --explain PCxxx` for any rule. GitHub Actions has the full set; GitLab CI and CircleCI get the structure, graph, secret and timeout checks.

| Group | Rules |
|---|---|
| Structure | PC001 empty pipeline, PC002 duplicate job id, PC003 job without steps, PC012 no trigger, PC013 no `runs-on`, PC015 invalid YAML |
| Job graph | PC004 missing dependency, PC005 circular dependency (Tarjan's algorithm, reports the exact cycle) |
| Secrets | PC006 hardcoded secret, PC007 secret reference, PC008 undeclared `${{ env.* }}`, PC023 insecure `pull_request_target` |
| Reproducibility | PC009 action without a version, PC010 Docker `:latest`, PC019 deprecated action or command |
| Time and cost | PC011 no timeout, PC020 timeout over 60 minutes, PC021 no concurrency group, PC022 large matrix without `fail-fast`, PC025 timeout far above real run times |
| Safety | PC014 no `permissions:` block, PC016 no `cancel-in-progress`, PC017 static cache key, PC018 artifact without retention |

### The learned secret detector (PC006)
PC006 combines exact rules (skip references, numbers, versions, hashes) with a small neural network (64 neurons) that scores every other `env:` and `with:` value. See [ML_SECRET_DETECTOR.md](ML_SECRET_DETECTOR.md). Switch it off with `ml_secret_detection: false`.

### Run-history rule (PC025)
`--run-history runs.json` supplies recent run durations; PC025 warns when a job's time limit is at least 10 times longer than the workflow ever runs. It is off without that file.

## Auto-Fix

`--fix` adds a version to a known action that has none, and pins a `:latest` Docker image (`image:` lines and the one-line `container: node:latest`) to a known version:

- `uses: actions/checkout` → `uses: actions/checkout@v4`
- `node:latest` → `node:20-alpine`
- `postgres:latest` → `postgres:16-alpine`
- and about 50 more actions and images

It only touches those lines, keeps list dashes and indentation, and warns about actions it does not know. Preview first with `--fix --fix-dry-run`. `--fix` edits the file in place without a backup, so commit first; the dashboard's Apply fix keeps a copy in `.pipechecker-backups/`.

## Pre-commit Hook

```bash
pipechecker --install-hook
```

Installs a hook that runs `pipechecker --all --strict` on staged workflow files before every commit.

## Releasing

See [RELEASING.md](RELEASING.md).

## Troubleshooting

**`pipechecker` not found after npm install?**
Ensure the npm global bin directory is in your `$PATH`.

**Build fails?**
```bash
cargo clean
cargo build --release
```

**Permission denied on pre-commit hook?**
The hook is automatically made executable on Unix. On Windows, manually set permissions.

---

## Further Reading

- `QUICK_REFERENCE.md` — Cheat sheet
- `TUI_GUIDE.md` — Terminal UI usage
- `docs/` — Full documentation
- `pipechecker --help` — CLI reference
