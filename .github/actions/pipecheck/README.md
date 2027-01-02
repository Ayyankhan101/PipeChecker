# PipeChecker GitHub Action

Check your CI/CD pipelines for mistakes in your own pipeline.

The action downloads the prebuilt `pipechecker` binary for the runner (seconds, not minutes) and checks it against the release's `SHA256SUMS`. Only if no binary exists for the platform, or the download fails, does it build from source with `cargo install`.

## Usage

```yaml
name: Pipeline check
on: [push, pull_request]

jobs:
  pipechecker:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v7
      - uses: Ayyankhan101/PipeChecker/.github/actions/pipecheck@v0.7.11
```

The tag after the `@` also decides which PipeChecker release is installed: `@v0.7.11` installs PipeChecker 0.7.11. You get a new release only when you change the tag. For the strictest setup, pin the Action to the full commit of the release and add `with: { version: v0.7.11 }` too (see [Which release is installed](#which-release-is-installed)).

If you already use `@main`: PipeChecker 0.7.11 finds that line as PC031, an Info note. It does not fail your run. The Action's default output (`format: github`) shows Info notes only when you add `args: --verbose`. Change `@main` to `@v0.7.11` and the note goes away.

## Inputs

| Input | Default | Description |
|-------|---------|-------------|
| `path` | `.github/workflows` | File or folder to check |
| `strict` | `false` | Fail on warnings too |
| `fail-on-warning` | `false` | Same as `strict` |
| `format` | `github` | How the findings are shown: `github` (errors and warnings as annotations on the pull request; Info notes only with `--verbose` in `args`), `text`, `json`, `json-v2` or `sarif`. A `--format` (or `-f`) in `args` wins |
| `baseline` | `''` | A baseline file made with `--write-baseline`: fail only on findings that are not in it |
| `diff` | `false` | Check only files changed in this pull request (check out with `fetch-depth: 0`) |
| `diff-branch` | `''` | Base branch for `diff`. Empty: the target of the pull request; on a push there is no pull request, so the remote's default branch is used |
| `args` | `''` | Extra arguments, for example `--quiet` |
| `version` | the tag the action is used at, else the latest release | Release to install, for example `v0.7.11` (a missing `v` is added) |

## Outputs

| Output | Description |
|--------|-------------|
| `version` | The release that was installed: a tag such as `v0.7.11`, or `latest` |
| `verified` | `true` if the download was checked against the release's `SHA256SUMS`, `false` if it was not (a release without that file, or built from source) |

The Action puts `pipechecker` on the `PATH` for the steps after it. To stop the job before one of them uses a binary that was not checked, give the Action an `id` and add a step like this right after it. The step runs only when `verified` is not `true`, and `exit 1` then fails the job:

```yaml
- id: pc
  uses: Ayyankhan101/PipeChecker/.github/actions/pipecheck@v0.7.11
- name: Stop if the download was not verified
  if: steps.pc.outputs.verified != 'true'
  run: exit 1
```

By the time this step runs, the Action has already run `pipechecker` once on your pipeline files. The guard stops the steps that come after it, not that first run.

## Which release is installed

1. The `version` input, if you give one. It must look like `v0.7.11` or `0.7.11`; anything else stops the step with a message.
2. Otherwise the tag the action is used at: `uses: ...pipecheck@v0.7.11` installs release `v0.7.11`.
3. Otherwise (a branch or a commit) the latest release. The log says so: `not pinned to a release tag, installing the latest release`.

If you pin the action to a full commit (`@<40 characters>`), also set `version`, for example `with: { version: v0.7.11 }`. Otherwise the commit tells the action nothing about a release, and the latest release is installed. You find a release's commit on its tag page on GitHub, or with `git rev-list -n 1 v0.7.11` in a clone.

## Checksums

Releases from 0.7.5 on carry a `SHA256SUMS` file. The action downloads it with the binary and compares the SHA-256 of the binary with the line for that file.

- The list is there and the hash matches: the binary is installed and the log says `verified` (and which tool checked it, `sha256sum` or `shasum`). The `verified` output is `true`.
- The release has no `SHA256SUMS` (the server answers "not found", as for releases before 0.7.5): the step goes on, the log says `the download was not verified`, and the `verified` output is `false`.
- The hash differs, or the file is not listed: the step fails, the binary is removed, and nothing is built from source in its place.
- The list cannot be fetched for any other reason (no network, a time-out, a server error, an empty or cut-off reply): the step fails with `could not download SHA256SUMS`, and nothing is installed or built. Run the job again.

The list comes from the same release, so it catches a damaged or incomplete download and a file that does not belong to the release. It is not a signature.

The last log line says what happened, for example `installed pipechecker-linux-x64 (v0.7.11, verified)`.

## Examples

```yaml
# strict, only changed files
- uses: Ayyankhan101/PipeChecker/.github/actions/pipecheck@v0.7.11
  with:
    strict: true
    diff: true

# one GitLab file
- uses: Ayyankhan101/PipeChecker/.github/actions/pipecheck@v0.7.11
  with:
    path: .gitlab-ci.yml

# extra arguments
- uses: Ayyankhan101/PipeChecker/.github/actions/pipecheck@v0.7.11
  with:
    args: '--quiet --format json'
```

Inputs are passed to the shell through environment variables, never pasted into the script.

## License

MIT OR Apache-2.0
