# PipeChecker

**Catch CI/CD pipeline mistakes on your laptop, before you push.** PipeChecker reads GitHub Actions, GitLab CI and CircleCI files, finds broken job graphs, missing time limits, risky permissions and hardcoded secrets, and tells you how to fix them. Its secret check is backed by a small neural network trained on real workflows.

The [GitHub README](https://github.com/Ayyankhan101/PipeChecker#readme) has charts, screenshots and diagrams. The [live demos](https://ayyankhan101.github.io/PipeChecker/) show sample findings, let you score a value with the network and forest, and include interactive artifact traces.

## Install

```bash
cargo install pipechecker        # crates.io
npm install -g pipechecker       # npm (downloads the prebuilt binary)
```

Prebuilt binaries for Linux, macOS and Windows, each on x64 and ARM64, are on the [Releases](https://github.com/Ayyankhan101/PipeChecker/releases) page. The npm package includes all six, Windows ARM64 included since 0.7.1.

### Use it as a library

The checks are also a Rust crate. The command-line program, the dashboard, the animated terminal screen and the file watcher sit behind the `app` feature, which is on by default. A project that only wants the checks turns it off and builds just serde, serde_yaml_ng, serde_json, petgraph, thiserror and regex:

```toml
pipechecker = { version = "0.7.10", default-features = false }
```

## Use it

```bash
pipechecker                      # every workflow in the project (same as --all)
pipechecker ci.yml               # one file
pipechecker --diff               # only workflow files changed on this branch
pipechecker --fix                # apply safe fixes (--fix-dry-run to preview)
pipechecker --explain PC006      # what a rule means and how to fix it
pipechecker --ci                 # strict, quiet, JSON: for pipelines
pipechecker why build.log        # find likely failure lines and suggest a next step
pipechecker gui                  # web dashboard on 127.0.0.1
pipechecker tui                  # browse findings; fix, silence or baseline them
pipechecker hack                 # animated terminal UI
```

Output formats (`--format`): `text`, `json`, `json-v2`, `sarif`, and `github` (annotations on the pull request). For a program, use `json-v2` and read `status` and the exit code: `partial` means that some files could not be checked. Exit code: `0` clean, `1` an error was found or a file could not be checked, `2` the tool could not do what you asked.

Use `pipechecker artifact-trace .github/workflows/ci.yml` to find the job that declares an artifact upload or see suggested producers when the names differ. [Interactive demo](https://ayyankhan101.github.io/PipeChecker/artifact-trace.html) · [Artifact tracing guide](https://github.com/Ayyankhan101/PipeChecker/blob/main/docs/ARTIFACT_TRACE.md)

`pipechecker timing --history runs-v1.json` is an opt-in pilot for sustained slowdowns. [Timing guide](https://github.com/Ayyankhan101/PipeChecker/blob/main/docs/TIMING.md)

Both commands also run in the terminal inside `pipechecker gui` with files in the selected folder. The animated `pipechecker hack` view shows audit findings and the secret detector.

`pipechecker why -` reads a build log from stdin. Add `--format json` for the category, confidence, alternative
when unsure, original line numbers, and a suggested next step. The bundled classifier runs offline.

## What it checks

33 rules, PC001 to PC034 (PC024 is retired; PC007, PC030 and PC032 are off until you turn them on): pipeline structure, the `needs:` job graph (missing and circular dependencies), names in `${{ }}` that do not exist, hardcoded secrets (PC006, learned), unpinned actions and images, time limits, permissions, caches, artifacts and cost. GitHub Actions has the full set; GitLab CI gets the structure checks (without PC033 and PC034) and the graph, secret and timeout checks, and CircleCI the same without the timeout one. Run `pipechecker --explain PCxxx` for any rule.

## The learned secret detector

A 64-neuron network and a 200-tree forest read the value itself (their logits are averaged), after exact rules skip the obvious cases. On 3,300 real public workflows the original name rule flagged 1,349 of 31,667 values; the detector flags 9. On a held-out test, F1 went from 0.63 to 0.96. The positives are generated from public credential formats, not leaked secrets, so precision on real data rests on a handful of values. Since 0.6.8 it also reads inside encoded or wrapped values (base64, hex, percent, quotes, URLs, connection strings, JSON) and marks scores it cannot place as unsure. Gradient-boosted trees score slightly higher than the network, and the docs say so. Details: [ML_SECRET_DETECTOR.md](https://github.com/Ayyankhan101/PipeChecker/blob/main/docs/ML_SECRET_DETECTOR.md).

## License

MIT or Apache-2.0, at your option.

The log excerpts in the dashboard's experiment dialog come from [LogChunks](https://doi.org/10.5281/zenodo.3632351) by Carolin Brandt, Annibale Panichella and Moritz Beller (DOI 10.5281/zenodo.3632351), licensed [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/); changes: kept only the picked lines of each log and their neighbours, removed colour and other terminal control codes, text overwritten by carriage returns, timestamps and Travis fold and timing markers, replaced invalid bytes, cut each line to 200 characters and added a failure-kind label assigned by AI.
