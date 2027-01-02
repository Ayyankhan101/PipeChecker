# Releasing

A release publishes the same version to three places from one git tag: a GitHub release with a binary for each platform, the npm package, and crates.io.

1. **Prepare on `develop`.** Bump the version in `Cargo.toml` and `package.json`, run `cargo build` so `Cargo.lock` follows (the release builds with `--locked`), and move the changelog entries under the new version. Run `cargo fmt`, `cargo clippy --all-targets -- -D warnings` and `cargo test`.
2. **Look for stale rules.** CI systems add syntax, and a rule that does not know it gives wrong advice.
   - Run `cargo build --release` and `python3 ml/rule_census.py`. It counts what each rule reports on the saved workflows and compares that with the last version. Read every number that moved, and every message that repeats many times. Commit `ml/results/rule_census.json`. Then do the same for the other two with `--folder ml/data/other/gitlab` and `--folder ml/data/other/circleci`. The script keeps no counts for these, so ignore its comparison: run it a second time with `--binary` on the last released program, and compare the two. Until 0.7.10 only GitHub workflows were counted, and 83% of the CircleCI files had a warning, most of them wrong. The saved workflows are not in the repository; collect new ones with `ml/scrape.py` now and then, because old files do not show new syntax.
   - Read GitHub's [workflow syntax page](https://docs.github.com/en/actions/reference/workflows-and-actions/workflow-syntax) for new keys, and its [changelog](https://github.blog/changelog/) for action versions that are shut down.
3. **Dry runs.** `cargo publish --dry-run` and `npm pack --dry-run` should both succeed. Both package pages show the short `docs/PACKAGE_README.md`: `Cargo.toml` points crates.io at it, and the npm job copies it over `README.md` on the runner before publishing.
4. **Merge.** Open a pull request from `develop` to `main` and merge it once CI is green. Never commit to `main` directly.
5. **Tag.** `git tag -a vX.Y.Z origin/main -m "..."` then `git push origin vX.Y.Z`. The tag must match the version in `Cargo.toml`.
6. **Watch the Release workflow.** Five build jobs run (Linux x64, Linux ARM, macOS with both targets, Windows x64, Windows ARM64; the last also tests the installed npm launcher), then the GitHub release, npm and crates.io jobs. Publishing cannot be undone: a crates.io or npm version number is used for good once it is published.

## Secrets
`CARGO_TOKEN` and `NPM_TOKEN` are repository secrets. npm answers a rejected token with `404 Not Found` on the upload; create a new Automation token and run `gh secret set NPM_TOKEN`.

## Known quirks
- **macOS runners queue.** GitHub's Apple Silicon runners are scarce; a build job can wait 15 minutes and be cancelled without starting. `retry.yml` re-runs such a cancelled job automatically (at most twice). To do it by hand: `gh run rerun <id> --failed`. Nothing has been published at that point, because the publish jobs wait for every build. The macOS tests run in `macos.yml` (pull requests into `main`, nightly), not on every push.
- **npm is slow to show a new version.** The upload prints "being processed"; the new version can take a few minutes to appear.
- **Binary names matter.** The npm launcher looks for `npm/pipechecker-<platform>-<arch>`, and the GitHub Action downloads `pipechecker-<platform>-<arch>` from the latest release. Keep those names in sync with `release.yml`.
