# Trace a GitHub Actions artifact

Run `pipechecker artifact-trace .github/workflows/build.yml` when you want to see which step in the workflow could supply a named download. Use `--format json` to read the same report programmatically.

```sh
pipechecker artifact-trace tests/fixtures/github/artifact_trace.yml
```

In the example, `test` requests `app-linux-zip`. The `build-linux` job declares `app-linux`, so the report puts it first as a possible intended upload. Check the names before changing the workflow.

| Status | Meaning |
| --- | --- |
| `exact` | One eligible upload declares the requested name. |
| `ambiguous_exact` | Several eligible upload steps declare the name. The report lists each matching step. |
| `possible_intent` | The names differ. Up to three jobs share words with the request in their job names, upload names, or upload paths. |
| `unresolved` | No eligible upload declares the requested name or has matching words. |
| `unsupported` | The download uses something other than a single literal name in the same workflow run. |

An eligible upload is declared in a job reachable through `needs:` or earlier in the same job. Jobs and steps are reported using the job ID and one-based step number. A declaration may resolve differently at runtime because of conditions, matrix expansion, or missing files. The command handles direct calls to the two official artifact actions and skips downloads using expressions, alternate source parameters, patterns, or artifact IDs. It also skips unarchived or dynamic archive modes where the artifact name can come from a file basename. [Download action inputs](https://github.com/actions/download-artifact/blob/main/action.yml) · [Upload action inputs](https://github.com/actions/upload-artifact/blob/main/action.yml)

The command reads one local workflow and returns `0` after a successful report, including unresolved requests. Invalid or unreadable input returns `2`.

In the terminal inside `pipechecker gui`, run `artifact-trace WORKFLOW.yml` with a workflow file inside the selected folder. The trace appears in that terminal.

## Browser demo

Try the [hosted artifact demo](https://ayyankhan101.github.io/PipeChecker/artifact-trace.html), or build the CLI and generate an offline copy from four synthetic workflows. The generator embeds the actual CLI JSON and the aggregate neural-ranker benchmark in one page. It prints the browser URL.

```sh
cargo build --locked
node examples/artifact_trace_demo.mjs
```

Open `target/artifact-trace-demo.html`. Switch workflow examples, select a producer to highlight its dependency in the graph, or expand **View CLI JSON** to inspect the report behind the display. The optional arguments are an output path and an evaluator report JSON path.

The Pages build runs the same generator and links the result from **Artifacts** on the home page. The artifact guide, the demo, and package releases have separate entry points. A Pages deployment builds the feature preview from the repository branch. A version tag also starts publishing binary and registry packages.
