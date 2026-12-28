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
      - uses: actions/checkout@v4
      - uses: Ayyankhan101/PipeChecker/.github/actions/pipecheck@main
```

Pin to a release tag (for example `@v0.6.9`) instead of `@main` if you want updates only when you choose.

## Inputs

| Input | Default | Description |
|-------|---------|-------------|
| `path` | `.github/workflows` | File or folder to check |
| `strict` | `false` | Fail on warnings too |
| `fail-on-warning` | `false` | Same as `strict` |
| `diff` | `false` | Check only files changed since the base branch |
| `diff-branch` | `main` | Base branch for `diff` |
| `args` | `''` | Extra arguments, for example `--format sarif` |
| `version` | the tag the action is used at, else the latest release | Release to install, for example `v0.7.5` (a missing `v` is added) |

## Outputs

| Output | Description |
|--------|-------------|
| `version` | The release that was installed: a tag such as `v0.7.5`, or `latest` |
| `verified` | `true` if the download was checked against the release's `SHA256SUMS`, `false` if it was not (a release without that file, or built from source) |

Use `verified` when a later step must not go on with an unchecked binary: `if: steps.<id>.outputs.verified != 'true'`.

## Which release is installed

1. The `version` input, if you give one. It must look like `v0.7.5` or `0.7.5`; anything else stops the step with a message.
2. Otherwise the tag the action is used at: `uses: ...pipecheck@v0.7.5` installs release `v0.7.5`.
3. Otherwise (a branch or a commit) the latest release. The log says so: `not pinned to a release tag, installing the latest release`.

If you pin the action to a full commit (`@<40 characters>`), also set `version`, for example `version: v0.7.5`. Otherwise the commit tells the action nothing about a release, and the latest release is installed.

## Checksums

Releases from 0.7.5 on carry a `SHA256SUMS` file. The action downloads it with the binary and compares the SHA-256 of the binary with the line for that file.

- The list is there and the hash matches: the binary is installed and the log says `verified` (and which tool checked it, `sha256sum` or `shasum`). The `verified` output is `true`.
- The release has no `SHA256SUMS` (the server answers "not found", as for releases before 0.7.5): the step goes on, the log says `the download was not verified`, and the `verified` output is `false`.
- The hash differs, or the file is not listed: the step fails, the binary is removed, and nothing is built from source in its place.
- The list cannot be fetched for any other reason (no network, a time-out, a server error, an empty or cut-off reply): the step fails with `could not download SHA256SUMS`, and nothing is installed or built. Run the job again.

The list comes from the same release, so it catches a damaged or incomplete download and a file that does not belong to the release. It is not a signature.

The last log line says what happened, for example `installed pipechecker-linux-x64 (v0.7.5, verified)`.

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
