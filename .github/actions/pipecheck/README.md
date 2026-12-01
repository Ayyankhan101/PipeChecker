# PipeChecker GitHub Action

Check your CI/CD pipelines for mistakes in your own pipeline.

The action downloads the prebuilt `pipechecker` binary for the runner (seconds, not minutes). Only if no binary exists for the platform does it build from source with `cargo install`.

## Usage

```yaml
name: Pipeline check
on: [push, pull_request]

jobs:
  pipechecker:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: Ayyankhan101/PipeChecker/.github/actions/pipecheck@main
```

Pin to a release tag (for example `@v0.4.3`) instead of `@main` if you want updates only when you choose.

## Inputs

| Input | Default | Description |
|-------|---------|-------------|
| `path` | `.github/workflows` | File or folder to check |
| `strict` | `false` | Fail on warnings too |
| `fail-on-warning` | `false` | Same as `strict` |
| `diff` | `false` | Check only files changed since the base branch |
| `diff-branch` | `main` | Base branch for `diff` |
| `args` | `''` | Extra arguments, for example `--format sarif` |

## Examples

```yaml
# strict, only changed files
- uses: Ayyankhan101/PipeChecker/.github/actions/pipecheck@main
  with:
    strict: true
    diff: true

# one GitLab file
- uses: Ayyankhan101/PipeChecker/.github/actions/pipecheck@main
  with:
    path: .gitlab-ci.yml

# extra arguments
- uses: Ayyankhan101/PipeChecker/.github/actions/pipecheck@main
  with:
    args: '--quiet --format json'
```

Inputs are passed to the shell through environment variables, never pasted into the script.

## License

MIT OR Apache-2.0
