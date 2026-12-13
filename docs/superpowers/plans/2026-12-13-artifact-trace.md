# Artifact producer tracing implementation plan

**Goal** — Help a GitHub Actions user investigate a named artifact download by showing where the workflow declares the upload, or by ranking likely intended uploads when the names differ. Test whether a small neural network ranks the intended job better than a lexical baseline.

**Architecture** — Parse the workflow with PipeChecker's existing GitHub parser. Walk `needs:` from each download job and include uploads earlier in the same job. Resolve literal declarations first and use lexical scores for unresolved names. Share the candidate representation with an offline evaluator that trains a separate neural ranker.

## Scope and reversibility

- Start a separate local branch from `develop` at `f452b7c`. Keep the timing pilot and existing changes in their own worktrees.
- Record the plan, deterministic tracer, and research as separate local commits. Keep corpus data, temporary features, model weights, and generated bundles outside the committed changes. Reverting the feature and research commits removes the new command and experiment.
- Read only the workflow file named on the command line. The tracer never executes a step, opens artifact paths, contacts GitHub, changes workflow files, or changes ordinary lint results or exit codes. A local commit completes each reviewable step. Release versions, tags, registries, GitHub Actions and Pages deployment are outside this change.
- Keep the secret detector's inputs, weights, and behavior as they are. Use the existing Rust/Python approach as a design reference. Add no production ML dependency.

## Command contract

`pipechecker artifact-trace WORKFLOW.yml [--format text|json]` produces a report for direct `actions/download-artifact@ref` steps. The workflow must be GitHub Actions YAML. Success returns `0`, including an empty report or an unresolved download. Unreadable, invalid, or unsupported provider input returns `2`. Reports identify the download and upload by job ID and one-based step number, since the parser does not preserve step spans.

| Situation | Expected behavior |
| --- | --- |
| A single eligible upload declares the requested literal name | Report `exact` and its job and step. Describe the declaration so runtime conditions and matrix expansion remain an open question. |
| Multiple eligible uploads declare that name | Report `ambiguous_exact` and preserve all matching steps. Provide stable ordering by dependency distance, job ID and step. |
| Names differ and eligible candidates share useful words | Report `possible_intent` and up to three different jobs. Show which fields contributed. A similarly named upload cannot fulfill a literal name as written. |
| No eligible upload has usable evidence | Report `unresolved` with an empty match list. Leave an independent job, a downstream job, and later steps in the same job out of the candidate set. |
| The download uses a pattern, IDs, an expression for its name, every artifact, or separately specified source parameters | Report `unsupported` with a reason. Avoid echoing tokens, expressions, paths, or arbitrary input values. |

Use a literal upload name or the action's default `artifact` when the input is omitted. Ignore uploads with `archive` supplied as anything other than literal `true`, since an unarchived file can take its artifact name from the filename. Treat expressions as unresolved. The matcher may use the literal portions of templated upload names and paths as fuzzy evidence. The tracer recognizes current and older refs on the official action names. [Upload action contract](https://github.com/actions/upload-artifact/blob/main/action.yml) · [Download action contract](https://github.com/actions/download-artifact/blob/main/action.yml)

## Step 1. Deterministic tracer

- [ ] Add `src/artifact_trace.rs` behind a hidden module in `src/lib.rs`. Reuse the normalized `Job.depends_on` and `Step.with_inputs` from [the parser](../../../src/parsers/github.rs). Scan canonical action names before `@`. Use a breadth-first walk to give each eligible job a shortest dependency distance and prevent cycles from revisiting a job. A same-job upload is eligible only when its step precedes the download.
- [ ] Return literal matches before fuzzy candidates. Score name, producer job ID/display name, and upload-path word overlap using `3 × name + 2 × job + path`. Compare lowercase alphanumeric words, excluding expression bodies. Omit zero-evidence suggestions. Keep the best fuzzy upload per job and break ties by distance, job ID, and step order. Expose reasons as stable field labels. Never include raw upload paths in the report.
- [ ] Wire the subcommand through `src/main.rs`, which handles it before ordinary audit dispatch. Produce deterministic text and versioned JSON. Add a walkthrough to `docs/ARTIFACT_TRACE.md`, a README entry point, and an unreleased changelog entry.
- [ ] Run real binary tests in `tests/artifact_trace_test.rs` covering direct and transitive dependencies, earlier same-job and later same-job actions, duplicate exact steps, unrelated producers, fuzzy ranking and abstention, explicit non-archive uploads, unsupported downloads, bad input, and an ordinary audit smoke test. Run `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo test --locked`.

## Step 2. Train and evaluate a small neural ranker

- [ ] Add a Rust example `examples/dump_artifact_pairs.rs` that reads the existing ignored cache of public GitHub workflows. Use the same producer eligibility as the tracer. Retain a query only when the workflow declares exactly one matching producer job and there are at least two eligible candidate jobs. Record excluded queries and the number with four or more choices. Keep all raw YAML and weighted models local.
- [ ] Create an exploratory task by masking the candidate artifact-name feature for every candidate, including the positive. Build features from the requested name versus producer job words and upload-path words, and use dependency distance. Emit only numeric features, the positive candidate index, and pseudonymous repository IDs. Remove duplicate workflows or duplicate query groups before splitting. Treat unknown mirror provenance as a limitation.
- [ ] Add `ml/artifact_ranker.py`. Use deterministic repository-disjoint training and holdout splits. Compare the lexical baseline with a 16-unit hidden-layer MLP over the same input features using a fixed seed. Compare top-1 accuracy, mean reciprocal rank, and top-3 accuracy on groups with at least four candidates. Record holdout query and repository counts, paired repository-bootstrap intervals, and coverage for candidates with lexical evidence. Add a synthetic evaluator test for mask integrity, split separation, stable ties, and top-3 denominators.
- [ ] Document the commands and resulting aggregates in `ml/README.md`. This is a proxy with masked declarations. It tests whether the approach can learn a signal from the cache and provides no standalone evidence about real failed handoffs.

## Step 3. Decide whether to bundle weights

- [ ] Require a separately gathered set of ambiguous handoffs with producer labels verified independently through successful runs or maintainer-reviewed fixes. Require at least 100 held-out queries with four or more candidates from at least 30 repositories. Freeze the candidate rules and model before evaluating that set. Require a gain of at least five percentage points in top-three accuracy, a paired 95% repository-bootstrap interval whose lower bound exceeds zero, and top-one accuracy at least as high as the lexical baseline on those same queries. Record abstentions and candidate coverage for both methods.
- [ ] If the gate passes, export only numeric weights and feature layout, score with Rust, verify Python/Rust parity using golden vectors, and expose the learned score as a suggestion. If the gate is unmeasurable or fails, keep the deterministic report and the reproducible Python experiment. Do not infer confidence from missing labels.

## Handoff evidence

Record the worktree, commit IDs, Rust verification results, offline CLI example, research command and aggregate metrics. Show what would have to be reverted and leave the release decision with the maintainer.

The plan is recorded in `b67ff54` and the working deterministic command in `483622e`. [Experiment results](../../../ml/README.md#can-a-small-neural-network-rank-artifact-producers-artifact_rankerpy) record the held-out comparison. The masked benchmark tied the lexical baseline and lacked independently verified ambiguous handoffs. The implementation therefore follows the deterministic fallback in Step 3.
