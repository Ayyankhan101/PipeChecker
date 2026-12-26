# Graph neural networks on CI/CD job graphs

Course project (ML theory). Question: can a neural network that sees only raw tokens
of each job, plus the `needs:` graph between jobs, learn which jobs PipeChecker flags,
and does message passing over the graph help?

**Short answer.** On PipeChecker's own rules the graph adds nothing, because almost every rule
looks at one job at a time. On a rule that does depend on other jobs (`download-artifact`
with no `upload-artifact` upstream) a GNN roughly doubles the F1 of a no-edge MLP. Along the
way the network reproduced a PipeChecker false positive (reusable-workflow jobs).

**What is where.** This folder holds all the machine-learning work, newest first:
- `jobs/`: can the config predict how long a job takes? A negative result, nothing ships (section below).
- `fixes/`: which findings do people fix? A negative result, nothing ships (section below).
- `secrets/`: the learned secret detector that does ship (PC006): training, baselines, five-seed spread, calibration, and
  the feedback tool. Full write-up in `docs/ML_SECRET_DETECTOR.md`.
- `dashboard/`: `make_proof.py` turns the result files into the numbers shown in the dashboard's Evidence panel;
  `make_library.py` indexes the scraped workflows.
- the files in this folder's root and the pipeline below: the original graph-network study and the run-time and PC025
  experiments.

## Pipeline

```
ml/scrape.py            gh CLI -> ml/data/raw/*.yml   (public repos, gitignored)
examples/dump_graph.rs  Rust: parse + audit each file -> JSONL graph (nodes, edges, labels)
ml/dataset.py           dedupe, split by repository, batch into sparse matrices
ml/gcn_numpy.py         GCN and GraphSAGE layers with hand-derived backprop, Adam
ml/gradcheck.py         finite-difference check of the backprop
ml/gcn_torch.py         PyTorch twin for validation
ml/train.py             train MLP / GCN / SAGE on PipeChecker labels -> ml/results/results.json
ml/crossjob.py          5-fold repo CV on the cross-job artifact rule -> ml/results/crossjob.json
ml/plots.py             figures (ml/results/results.png)
ml/pilot_stats.py       jobs / edges / steps histograms (ml/results/pilot_hist.png)
```

Reproduce (from the repo root):

```
python3 ml/scrape.py --repos 250
cargo build --release --example dump_graph
./target/release/examples/dump_graph ml/data/raw/*.yml > ml/data/all.jsonl
python3 ml/pilot_stats.py ml/data/raw
cd ml && python3 gradcheck.py && python3 train.py data/all.jsonl && python3 plots.py && cd ..
python3 ml/crossjob.py ml/data/all.jsonl
```

## Data

- 3413 workflow files from 223 public repositories (top-starred per language), GitHub Actions only.
  3286 graphs after dropping exact duplicates. Split by repository: 2364 / 374 / 548 graphs.
- Only 26% of workflows (901) have a `needs` edge; the median workflow has one job.
- Node = job. Edge = `needs`. Node features: hashed bag (2048 buckets) of raw tokens from the job's YAML
  (keys, `uses` strings, runner, words of `run:` commands). No rule outcome is precomputed.
- Labels: the PipeChecker rule codes raised for that job. Only rules with 40+ positive training jobs are modelled.

## Models

All trained full-batch with Adam, weighted binary cross-entropy (positive weights
`sqrt(neg/pos)`, capped at 10), L2 1e-4, hidden size 64, 300 epochs, 3 seeds, model
selection on validation mean AP, per-rule thresholds tuned on validation.

| name | layer |
|---|---|
| MLP | `H' = relu(H W)` |
| GCN | `H' = relu(A_hat H W)`, `A_hat = D^-1/2 (A+I) D^-1/2` |
| SAGE | `H' = relu(H Ws + (M H) Wn)`, `M` = neighbour mean without self loop |

## Correctness checks

- `gradcheck.py`: analytic vs central-difference gradients, float64, GCN and SAGE, 0/1/2 hops. Max relative error below 7e-7.
- Plain gradient descent in float64 from the same init: numpy and PyTorch loss curves agree to 7e-9 over 300 epochs.
  (Adam curves drift apart at float32 because Adam amplifies round-off; that is why the check uses gradient descent.)

## Result 1: predicting PipeChecker's rules (test F1, mean of 3 seeds, rules with 10+ positives)

| model | all test nodes | nodes in graphs with edges | nodes in edgeless graphs | final train loss |
|---|---|---|---|---|
| MLP (no edges) | 0.569 | 0.576 | 0.574 | 0.12 |
| GCN 1-hop | 0.416 | 0.394 | 0.520 | 0.65 |
| GCN 2-hop | 0.421 | 0.379 | 0.534 | 0.90 |
| SAGE 1-hop | 0.552 | 0.552 | 0.559 | 0.13 |
| SAGE 2-hop | 0.531 | 0.528 | 0.543 | 0.13 |

12 rules are modelled. Per-rule numbers: `ml/results/results.json`. These numbers use the linter
*after* the reusable-workflow fix (Finding 3). Before it, PC003 and PC013 were the same 946 jobs, the MLP scored
F1 0.99 on both, and the macro mean was 0.640 for MLP, 0.445 GCN 1-hop, 0.479 GCN 2-hop, 0.616 SAGE 1-hop,
0.611 SAGE 2-hop; the ranking is the same.

## Result 2: a rule that needs the graph (5-fold CV by repository, all 317 positives scored out of fold)

Label, computed from the raw YAML and not by PipeChecker: a job uses `actions/download-artifact` and no job in its
transitive `needs` ancestry uses `actions/upload-artifact`. 317 positive jobs; 754 download jobs have an uploading
parent, 23 only a more distant uploading ancestor.

| model | F1 all | F1 in graphs with edges | F1 in edgeless graphs | precision / recall |
|---|---|---|---|---|
| MLP (no edges) | 0.219 | 0.155 | 0.289 | 0.281 / 0.180 |
| GCN 2-hop | 0.177 | 0.108 | 0.232 | 0.283 / 0.129 |
| SAGE 1-hop | 0.350 | 0.272 | 0.408 | 0.590 / 0.249 |
| SAGE 2-hop | 0.435 | 0.302 | 0.527 | 0.600 / 0.341 |

The no-edge MLP cannot see upstream jobs, so it cannot decide this rule; SAGE can, and the second hop helps.
Absolute scores are modest: hashed tokens are a weak encoding and the label is noisy
(`download-artifact` can legitimately fetch artifacts from another workflow run).

## Findings

1. **For PipeChecker's rules the graph does not help.** The no-edge MLP is as good as or better than every graph
   model. The implemented rules are almost all local to one job (timeout, pinning, permissions, ...).
2. **Plain GCN underfits.** Its train loss is 5-8x the MLP's. It is also worse on nodes in edgeless graphs, where
   its layer is mathematically the MLP layer (`A_hat = I`), so the cause is not blurring on those nodes but
   interference: one weight matrix must serve both unmixed rows and rows averaged with neighbours, in a
   problem where the exact tokens of a single job decide the label. Two-hop was not worse than one-hop, so this is
   not classic oversmoothing. SAGE, with a separate self weight, nearly matches the MLP because it can ignore neighbours.
3. **The network found a PipeChecker bug, and it is fixed.** Before the fix, all 946 jobs flagged PC003 ("job has no
   steps") were jobs that call a reusable workflow with a job-level `uses:`, which is valid GitHub syntax. PC013
   (missing `runs-on`) and PC011 (missing `timeout-minutes`, not allowed on such jobs) fired on exactly the same
   jobs. The MLP predicted PC003/PC013 at F1 0.99: it had learned the linter's false positive. The parser now
   records `Job::reusable_workflow` and the syntax, schema and timeout auditors skip those checks
   (`tests/reusable_workflow_test.rs`). After re-labelling, PC003 and PC013 have no positives left in the data
   and PC011 drops from 6143 to 5197 jobs.
4. **Semantic rules are hard from hashed tokens.** PC009 (unpinned action), PC014 and PC020 stay below 0.4 F1;
   they depend on exact strings or numbers that a hashed bag of tokens blurs.
5. **Graph models help exactly where the rule is relational** (Result 2), which is the argument for using a GNN
   on pipelines at all.

## Round 2: getting the most out of the network (`ladder.py`, `audit.py`, `crossjob2.py`)

PyTorch, same repository split for every row, 3 seeds, vocabulary, hyper-parameters and thresholds chosen on
train/validation repositories only. Labels come from the corrected linter (reusable-workflow, local-action and
PC008 fixes below). Macro F1 over rules with 10+ test positives (PC006, 007, 008, 011, 014, 016, 017, 018, 020).

| rung | what changes | test macro F1 |
|---|---|---|
| R0 | hashed bag of tokens, 1 hidden layer of 64 | 0.559 ± 0.007 |
| R1 | exact vocabulary instead of hashing | 0.540 ± 0.006 |
| R2 | + `uses` name/ref split, character n-grams, run bigrams, numbers | 0.508 ± 0.008 |
| R3 | + workflow-level tokens added to every job (global context) | 0.538 ± 0.010 |
| R4/R5 | + keep only tokens seen in >= 30 different repositories (chosen on validation), 256 units, dropout 0.5 | **0.686 ± 0.005** |
| R6 | R5 + GraphSAGE neighbour mean over `needs` | 0.627 ± 0.019 |
| ref | a single linear layer on the R5 features | 0.614 ± 0.003 |

What the ladder shows:

1. **The big gain is not more features, it is fewer.** With 65k sparse inputs the network memorised
   repository-specific tokens instead of learning rules that hold everywhere. PC014 ("no `permissions` at job or
   workflow level") is exactly the NOR of two tokens that were in the input, yet it scored F1 0.48 even when trained
   alone. Keeping only tokens seen in many different repositories took it to 0.82 and the macro F1 from 0.54 to 0.69.
   This is shortcut learning under distribution shift across repositories; the repository-frequency filter is a
   simple invariance constraint.
2. **Subword n-grams only help where the rule is about string shape.** They lifted PC009 from 0.36 to 0.9+, but
   PC009 turned out to be a linter false positive (below), so with the corrected linter that gain disappears.
3. **Global workflow context fixes workflow-dependent rules** only once the feature space is regularised.
4. **The nonlinear network earns its keep:** +0.07 macro F1 over a linear layer on identical features.
5. **On the linter's own rules the graph still does not help** (SAGE 0.627 < MLP 0.686).
6. **Relational rule (download-artifact without an uploader upstream), 5-fold CV by repository, F1:** MLP with
   workflow context 0.36, GraphSAGE 1-hop 0.76, 2-hop 0.83. A global context vector does not replace ancestry.

Round 1 numbers above (numpy, hashed features) are kept as the from-scratch baseline; the PyTorch hashed rung R0
(0.559 here, 0.54 on the earlier label set) is within about 0.02 of the numpy MLP on the same labels (0.564 ± 0.012).

### Linter bugs this work exposed (all fixed with regression tests)

| bug | evidence | status |
|---|---|---|
| Reusable-workflow calls (job-level `uses:`) flagged PC003, PC011, PC013 | 946 jobs; the MLP reproduced it at F1 0.99 | fixed |
| Local actions (`uses: ./path`) flagged PC009 | 1574 of 1578 PC009 hits | fixed (90 hits remain) |
| PC008 depended on job order; env declared in one job hid undeclared use in another | same linter run twice gave different labels on 20 jobs | fixed |
| PC023 treats any `ref:` as safe, including `head.sha` | read from source, not found by ML | fixed in 0.7.3: a checkout of the pull request's code is flagged, a plain checkout (base branch) is not; a checkout inside a `run:` step is still not seen |

### Does a second opinion catch linter misses? (`audit.py`, `audit_judge.py`)

The 30 most confident "model says yes, linter silent" and 30 most confident "linter flags, model says no" test
jobs were judged by re-deriving each rule's documented condition from the raw YAML (a simplified independent
re-implementation, so edge cases can be wrong). Of 60: **50 model errors, 8 unclear, 1 linter miss, 1 linter false
positive.** Running the model next to the linter and trusting its disagreements would mostly send people to the
model's mistakes. The bugs above were found by learnability diagnostics (a rule that is learned too well, too badly
or inconsistently), not by confident disagreement.

### Recommended integration

- Keep the rule engine authoritative: rules are exact, explainable and deterministic.
- Use the network as a development-time auditor of the linter: train per-rule models on public workflows and read
  the per-rule learnability report. Suspiciously perfect, suspiciously poor or label-inconsistent rules point at
  linter bugs, and this found four.
- Use graph models where a check is relational and a rule is awkward to write; prototype the check in the network,
  then decide whether it should become an exact rule (for the artifact rule it can, with a graph traversal).
- Do not ship the network as a second opinion at lint time: at the confident tail its disagreements are mostly its own errors.

## Can a small neural network rank artifact producers? (`artifact_ranker.py`)

The artifact tracer uses exact declarations and word matching. This experiment trains a 16-unit network to rank eligible jobs with three inputs: word overlap with the job, word overlap with the upload path, and dependency distance. The target is the unique job that declares the exact upload name. The exporter hides the upload name for every candidate, then keeps queries with at least two candidate jobs. Repository groups stay on one side of the train/holdout split. Duplicate YAML files are removed before the split, and an unseen-feature subset helps check the effect of recurring numeric patterns.

The local cache had 3,413 workflow files. The exporter retained 277 queries, of which 49 from six repositories were held out. Both methods ranked the declared producer first on all 49 when allowed to rank every job. After requiring visible word overlap, both ranked it first on 47 of 49 and abstained on two. On the 30 filtered queries with at least four candidates, both put the label in the top three. Those 30 queries came from two repositories. The methods also tied on the subset with feature combinations unseen during training.

These labels come from unambiguous declarations with one input hidden, and mirror provenance is unknown. The experiment measures a proxy for ambiguity. The release gate requires at least 100 independently verified ambiguous handoffs with four or more candidates across 30 holdout repositories, plus a measurable ranking gain. The CLI uses the deterministic tracer. [User guide](../docs/ARTIFACT_TRACE.md) · [Plan and release gate](../docs/superpowers/plans/2026-12-13-artifact-trace.md)

```sh
bench_dir=$(mktemp -d)
cargo run --locked --example dump_artifact_pairs -- ml/data/raw > "$bench_dir/artifact-pairs.jsonl"
OMP_NUM_THREADS=1 uv run --with 'scikit-learn==1.9.0' python ml/artifact_ranker.py "$bench_dir/artifact-pairs.jsonl"
uv run --with 'scikit-learn==1.9.0' python -m unittest discover -s ml -p test_artifact_ranker.py
```

The exporter sends only repository identifiers, numeric features, and producer indices to the evaluator. Neither command exports learned weights.

## Anomaly detection (`anomaly.py`): a mostly negative result

Question: can an unsupervised model (no labels) flag unusual workflows that no rule covers? Models fit on training
repositories only: Isolation Forest on an SVD of token counts, and a neural autoencoder that rebuilds the tokens of
normal workflows (a workflow is anomalous when its tokens are rebuilt badly). Evaluated on 548 held-out workflows.

- **Injection test** (add a remote-script step, write-all permissions, a cloud deploy, remove the checkout, echo a
  secret, swap in a risky trigger; does the mutated copy score higher than its original?): the autoencoder scored
  0.75, 0.14, 1.00, 0.06, 0.53, 0.83 (0.5 is chance). The trivial baselines did as well or better on the additive
  cases (workflow size 1.00, fraction of never-seen tokens 0.98-1.00), because the injected words never occur in
  training. So this test mostly rewards size and novelty, and it exposes that the autoencoder fails on removal
  (checkout removed 0.06) and on adding common tokens (write-all 0.14).
- **Fairer transplant test** (replace a job's steps with a real job from another repository versus from the same
  repository; sizes 763 vs 771 tokens, no new words): Isolation Forest 0.48, autoencoder 0.53, size 0.50. **No
  detector notices a job that does not belong in its context.**
- **Linter overlap is uninformative:** 97% of held-out workflows have at least one linter finding, so "top 5% with
  findings" is about 1.0 for every score. Isolation Forest scores correlate 0.81 with workflow size.
- **What the top of the ranking looks like:** release and pull-request automation heavy on shell scripts and
  free-text comments. A few are worth a look (a script writing `x-access-token:$GITHUB_TOKEN` to a file in
  tensorflow's `pr_review.yml`; scripts reading `pr_head_sha`), many are unusual but valid.

Conclusion: bag-of-token anomaly detection measures size and rare words, not misconfiguration. It is not a
reliable addition to the linter as built. Features that capture structure (which steps follow which, which
permissions go with which triggers), or a sequence model over steps, would be the next thing to try.

## Predicting run time and fail-proneness from the config (`collect_runs.py`, `runtime.py`, `timeouts.py`)

Data: up to 100 completed runs from the last 60 days for each of the 3,301 workflows (3,299 found), kept as
compact rows (outcome, trigger, attempt, duration, date; no people, branches or commit text). Targets per workflow:
median wall-clock minutes over first-attempt runs of at least 30 s (so all-skipped runs do not count), and the share
of `push`/`schedule` runs that failed (pull-request runs excluded: their failures mostly reflect the code under
review), binarised at 20 %. Needs 20 qualifying runs. Wall-clock time is not CPU time, includes queueing, and a matrix
of parallel jobs looks short. Held-out repositories, same split as before.

| target | model | held-out score | within-repository ranking |
|---|---|---|---|
| duration (204 test workflows) | global median | Spearman -0.04 | 0.04 |
| | jobs + steps only | 0.15 | 0.38 |
| | linear on tokens | 0.48 | 0.38 |
| | MLP on tokens (3 seeds) | 0.41 | 0.35 |
| fail-prone (125 test workflows, 14 % base rate) | jobs + steps only | AUC 0.69 | 0.14 |
| | linear on tokens | 0.71 | 0.15 |
| | MLP on tokens | 0.72 | 0.28 |

Reading: the config ranks workflows by run time better than size alone across projects (0.4-0.5 against 0.15), but
typical absolute error is about 4x (log error 1.44), and inside one repository simple size does as well as the tokens.
The neural network did not beat a linear model (about 1,000 training workflows is small). Fail-proneness is barely
predictable from config (AUC 0.72 against 0.69 for size alone), as expected: failures come from code and tests.
Removing the `timeout-minutes` feature changed nothing.

**Shipped as rule PC025** (opt-in `--run-history`; see the root README and `pipechecker --explain PC025`). The shipped
rule is stricter than the exploration below (ignores timeouts under 15 minutes, uses the longest run as the reference for
anything but a single unconditional job, and stays silent if any run reached half the timeout). It flags 100 jobs
in the 2,152 workflows with 20+ runs (15 judged by p95, 85 by the longest run); `validate_pc025.py` checks the Rust rule
against an independent Python recount and they agree on every workflow. Exploration (the 23 % / 42 figures come from
it, not from the shipped rule):

Timeouts (334 single-job workflows with a timeout and 20+ runs): runs that hit the limit are reported as `cancelled`
(22 workflows have cancelled runs ending at 0.95-1.15x the limit), so they must not be dropped. Wall-clock p95 is an
upper bound on job time, and 52 of 226 workflows (23 %) have a timeout at least 10x their p95; the handwritten
PC020 (timeout over 60 min) fires on 27 workflows and misses 42 of those very loose ones. The opposite reading,
"timeout shorter than p95" (65 workflows), is not reliable: wall-clock includes queue time and approvals.

## Can the config predict how long a job takes? (`ml/jobs/`, ML roadmap item 4)

`collect.py` fetches, for 300 sampled workflow files, the jobs of their last three successful runs (GitHub API; cached in
the gitignored `ml/data/jobs/`). `experiment.py` matches API jobs to YAML jobs by id or `name:` (matrix variants as
`"<name> (...)"`), takes the median time over runs, and predicts it from explicit features of the job's own YAML (runner
OS, matrix size, step counts, script size, about 40 command keywords; never `timeout-minutes`). 365 jobs in 101 repositories;
scored on held-out repositories (GroupKFold). The ship gate was fixed before looking: cut the median error by 10% against
the per-runner-OS baseline AND put at least 60% of jobs within a factor of 2.

| model | typical error | within 2x | Spearman |
|---|---|---|---|
| global median | 3.2x | 30% | |
| median per runner OS | 3.0x | 36% | |
| ridge regression | 2.3x | 44% | 0.66 |
| gradient-boosted trees | 2.0x | 48% | 0.65 |

The config **ranks** jobs by speed well and cuts the error by about a third against the runner-only guess, but half the jobs
are still off by more than a factor of 2, and the ridge model's 90% interval is about 4x wide and covers only 82% of held-out
jobs. That is not tight enough to suggest a `timeout-minutes`, so **nothing ships** (`ml/results/job_durations.json`). Trees
again match or beat the linear model. This agrees with the workflow-level experiment above; per-job data and the runner did not
change the conclusion. What would: the job's own recent run times, which is what PC025 already uses.

## Which findings do people fix? (`ml/fixes/`, ML roadmap item 5)

`collect.py` saves 1,200 sampled workflow files as they were about 180 and 90 days before the corpus copy (one API request
per file for the commit list; the versions come from raw.githubusercontent.com). `analyze.py` runs the real `pipechecker` on
each version and counts findings per (rule, job): of `a` findings in the older version and `b` in the newer, `max(0, a-b)` were
fixed. Findings in jobs that no longer exist are dropped, and unchanged files count as not fixed. 5,860 findings in 184
repositories; 5.8% were fixed within about 90 days.

| rule | findings | fixed in ~90 days |
|---|---|---|
| PC014 missing permissions | 976 | 18% |
| PC017 static cache key | 151 | 11% |
| PC010 Docker `:latest` | 94 | 8% |
| PC018 artifact retention | 523 | 7% |
| PC011 no timeout | 2,576 | 2.5% |
| PC021 no concurrency group | 1,195 | 1.9% |

Does ranking findings by how often people fix them beat the severity order the tool already uses? On held-out repositories:
severity order AUC 0.695, per-rule fix-rate table 0.696, logistic regression 0.696, logistic regression plus how often the file
is edited 0.713. The ship gate (the table must beat severity by 0.03 AUC) was not met, so **nothing ships**
(`ml/results/fix_rates.json`): the severities already rank findings the way people treat them. Caveats: "fixed" is not
"important" (Dependabot and Renovate do many pinning fixes), a rewrite can remove findings by accident, and the sample is
public workflows of active repositories.

## Learned secret detector inside the Rust product (`ml/secrets/`)

PC006 uses a small neural network, averaged since stage M2 with a tree forest (further down). The figures in this section
are the network alone, as first measured. Full description, data, results and limits: `docs/ML_SECRET_DETECTOR.md`.
Pipeline: `extract_real.py` (31,667 real key/value pairs) -> `gitleaks_samples.py` (credential strings sampled from
214 community regexes, validated against each regex, grouped by provider) -> `gen_data.py` (generated credentials under
real key names, hard negatives incl. identifier-shaped values, 31 providers held out whole) -> `train.py` (MLP with
hard-negative mining, key-only and value-only leakage checks, exports weights and golden vectors) -> Rust
`src/auditors/secret_model.rs` (forward pass checked against the golden vectors) -> `evaluate.py` (previous and new model
on identical held-out data, thresholds chosen on validation and stored in the model file).

Held-out generated test: F1 0.63 (original heuristic), 0.81 (previous model), 0.94 (new model); recall on never-seen
providers 0.85, 0.88, 0.93. Real values from held-out repositories: 109 flagged by the original heuristic, 1 by the
previous model, 5 by the new one; hand labels of all real flags: previous 3 credential-looking / 2 false alarms / 1
unclear, new 6 / 2 / 2.

Lessons. (1) First version: the generator put secrets under hash-like keys and had no hard negatives for hashes and
JSON lists; fixing the data, not the model, removed 90 % of the false alarms. (2) A 32-unit retrain with the new data
scored well on generated credentials but flagged more real values; a 64-unit network plus an exact rule for text with
whitespace gave the best real-value result. Higher synthetic scores do not guarantee fewer real false alarms, so real
values are reported by repository split. (3) Positives are generated from public formats (gitleaks, MIT licence), not
leaked secrets.

## Can run history predict sustained slowdowns? (`timing_evaluate.py`)

The timing pilot uses the preceding 25 comparable runs to look for a sustained change. The offline benchmark labels an episode from future runs and splits by repository. Each tuned method emitted 322 alerts on the development set. The frozen thresholds yielded different alert volumes in the test set.

| Method | Test alerts per 100 windows | Episodes detected out of 89 | Alert precision |
| --- | ---: | ---: | ---: |
| Tuned rolling median | 1.80 | 31 | 34.3% |
| Tuned exponentially weighted change | 1.28 | 20 | 33.8% |
| Logistic regression | 0.70 | 10 | 28.6% |
| Boosted trees | 1.15 | 18 | 31.9% |
| Fixed rolling-median pilot | 1.93 | 32 | 31.9% |

The cached histories covered 3,301 workflow files. The test split had 6,003 eligible decisions and 89 labelled episodes from 23 repositories with positives. The cache orders runs by creation time, lacks stable run IDs, and has unknown mirror provenance. The results are exploratory. A model release decision needs verified chronology, at least 200 held-out episodes across 40 repositories, and comparable test alert volume. The opt-in command uses the fixed rolling median. [Timing pilot](../docs/TIMING.md)

To reproduce the comparison from the existing legacy cache with scikit-learn 1.9.0:

```sh
OMP_NUM_THREADS=1 uv run --with 'scikit-learn==1.9.0' python ml/timing_evaluate.py ml/data/runs.jsonl
```

`python3 ml/collect_runs.py ml/data/v3.jsonl --timing` writes a separate research cache with run IDs and a completion-time proxy, `updated_at`.

## Can a model suggest a job's `permissions:`? (`permissions/analyze.py`, ML roadmap stage M3)

PC014 used to say "add permissions" and stop. The question: from what a job does (its actions, their inputs, shell
commands that call the GitHub API or push, whether it passes the token, the workflow's events), can a model say which
permissions it needs? The labels are not PipeChecker's own output: they are the `permissions:` blocks people wrote in
the corpus, 4,212 samples from 191 repositories (2,548 jobs with their own block, 1,664 workflows with a top-level
block). Everything is scored on **held-out repositories** (5-fold, grouped by repo). The largest repo is 7% of the
samples. The ship gate was written in the script's docstring before any result: the learned model had to beat a hand
table by 0.05 in exact-match rate and not under-grant more.

| Method (held-out repos) | Exact match | Gives too little (workflow would break) | Gives too much | Write scopes found |
|---|---|---|---|---|
| Always `contents: read` | 0.394 | 0.546 | 0.060 | 0.000 |
| Hand table, as first written | 0.449 | 0.478 | 0.073 | 0.326 |
| **Hand table, revised (ships)** | **0.461** | 0.483 | 0.056 | 0.323 |
| Learned, per-scope logistic regression (best of 3 thresholds) | 0.483 | 0.393 | 0.124 | 0.433 |

**The gate failed.** The learned model beats the first hand table by 0.034 in exact match, not 0.05 (95% interval of
the gain, resampling whole repos: 0.011 to 0.056). It gives too little less often, but it gives too much more often
(0.124 against 0.073): that is the threshold trade-off, not a second win. Three thresholds were tried on the same
folds, so even this number is a little optimistic. So the model does not ship. **A lookup table ships, and it is not ML.**

**Review after the first run.** The worst mistake for a least-privilege helper is suggesting a write scope a job does
not need, which the table above counts only softly. So the precision of each suggested item was measured (how often a
person granted at least that). For write scopes: `security-events` 100%, `id-token` 99% (after the change below),
`issues` 83%, `packages` 80%, `contents` 69%, `pull-requests` 66%. The weak ones come from shell triggers such as
`git push` and `gh pr`, which do not always write. Two entries in the first table were conditional in the actions'
own documentation, so the shipped table makes them conditional: `id-token: write` only when the inputs show an OIDC
login, `packages: write` only for the GitHub registry, and a guess for `actions/github-script` was dropped. This
revised table was changed after seeing the evaluation, which is why it is labelled "revised"; the first table's numbers
are kept above, and the script reproduces both (`src/ml/permissions_table.json` is the shipped one).

**What PC014 now says.** "From what its steps use, this job needs at least: contents: write (softprops/action-gh-release)
..." with the action or command behind each scope, and the generic advice when nothing in the table matches. It is a
lower bound: the table finds the exact block only 46% of the time on human labels, and the suggestion says so.

**Limits.** The labels are what people chose, not what is minimal, and many over-grant. Every sample is a job where a
person wrote a `permissions:` block, usually in a more security-minded repo; PC014 fires on jobs that have none, so the
numbers do not transfer unchanged. Public workflows of active repositories only. Reusable-workflow calls are left out.

## Does the secret model carry over to GitLab CI and CircleCI? (`scrape_other.py`, `secrets/crossprovider.py`)

The shipped model was trained on GitHub Actions workflows only. PC006 also runs on GitLab CI (`variables:`) and
CircleCI (`environment:` and orb parameters), and nothing had measured it there. `python3 ml/scrape_other.py` fetches
public `.gitlab-ci.yml` and `.circleci/config.yml` files (900 of each, one per repository, no forks) with GitHub code
search, and `python3 ml/secrets/crossprovider.py` runs the real tool over them (`examples/values_report.rs`, the code
behind the dashboard's Secret check) and writes `ml/results/secret_crossprovider.json`. A first run on 250 files of
each gave the same picture with wider intervals (GitLab 5.4x, 1.9 to 15.3); the numbers below are the 900-file run.

**The baseline is the GitHub values the model never trained on.** The validation and test splits of the real GitHub
Actions values hold 5,707 values; the network alone flagged 10 of them (about 1.75 per 1,000, and 6 of the 10 looked like real
keys) and the old name rule 267 (about 47 per 1,000). The train split is not a baseline: the model learned from those
25,960 values and flags none of them, so including them ("10 of 31,667" for the network) understates the rate on unseen
input. The false alarms per 1,000 look-alikes (35 for the network) are measured on generated values, a different thing.

**The gate** is a rate ratio, the model's flag rate on the provider divided by the GitHub held-out rate, within 3x. It
is judged by an exact 95% interval that includes the uncertainty of both counts (a conditional binomial on the pooled
flags): "pass" when the whole interval is at most 3, "fail" when all of it is above 3, "inconclusive" otherwise.
Values are counted once per file, key and value, as the GitHub data is deduplicated per repository.

| | GitLab CI | CircleCI |
|---|---|---|
| Files found, parsed by the tool | 900, 770 | 900, 880 |
| Distinct values (occurrences) | 3,825 (6,101) | 1,253 (2,153) |
| Where | 2,249 job `variables:`, 1,576 top-level | 392 job `environment:`, 861 orb parameters |
| Skipped by the exact filters / scored by the network | 1,087 / 2,738 | 513 / 740 |
| Old name rule flags | 244 (64 per 1,000) | 25 (20 per 1,000) |
| **Model flags** | **33 (8.6 per 1,000)** | **4 (3.2 per 1,000)** |
| GitHub, values never trained on | 1.75 per 1,000 | 1.75 per 1,000 |
| Rate ratio (95% interval) | 4.9 (2.4 to 11.2) | 1.8 (0.4 to 6.3) |
| Gate (within 3x) | **inconclusive**, clearly above 1x | inconclusive |
| Without the one file with the most flags | 17 of 3,393, 2.9x (1.2 to 7.0) | 3 of 1,249, 1.4x (0.2 to 5.3) |

On GitLab the model is almost certainly noisier than on GitHub (the interval stays above 1x), but the data cannot say
whether it is more than 3x worse. One file, `debops/debops`, holds 16 of the 33 flags; 16 files hold at least one.

**Hand review of every flag** (each flagged value read in its source file; the first pass of this review only looked at
the first line per key name and got the DebOps values wrong, so it was redone from the parsed values). GitLab, 33
flags: 8 are credential-shaped (a Codecov-style UUID token, two database passwords, three database URLs with
`user:password` or a throwaway user, a MinIO placeholder key, and one Telegram bot token that looks real) and 25 are
not secrets (16 from the one DebOps file: 14 log-name regexes such as `\[apt_mark\]`, an inventory list and a config
string; plus a repository name, a commit id under a non-hash key name, an algorithm name, two database names, a licence
id, a branch name, a build triple and a list of linter names). CircleCI, 4 flags: 2 credential-shaped (a dummy Django
key for CI and a BrowserStack-style key that looks real) and 2 not secrets (an environment variable's name and a
template name). "Credential-shaped" counts dummy test passwords and `user:password` URLs, which is looser than the
GitHub review's "looks like a real key", so the two reviews are not comparable.

**What was done about it.**

- *Two exact-filter gaps fixed.* The review found SSH and GPG key fingerprints (`89:9b:ce:...`, or 40 hex characters
  under a key named `fingerprint`) passing the filters. A value under a `fingerprint` key that is hex, with or without
  colons, is now skipped: it names a key, it opens nothing. Re-running `ml/secrets/evaluate.py` afterwards gives
  identical numbers on the GitHub corpus (701 exact-rule flags, 10 model flags), identical weights and identical
  thresholds, so nothing in the README or `proof.json` moved. (A first guess, treating CircleCI `<< ... >>` as a
  reference, was reverted: the flagged values were fingerprints, not references.)
- *No retraining.* The gate is inconclusive, not failed, and half the GitLab flags come from one file. A retrain would
  change the shipped weights, both golden files, the dashboard's fixture scores (0.97, 0.19, 0.09) and every number in
  the README and on the live page, which is a release decision. The real GitHub values do carry a repository, so a
  split by repository is possible if it is wanted; the candidate should be written beside the shipped weights, as
  `feedback.py` does, never over them.

**Limits.** No labelled positives exist for these providers, so precision here is an estimate from 37 reviewed flags
and recall is not measured at all. The files are found through GitHub, so the GitLab ones are mostly mirrors and small
projects and the CircleCI ones belong to projects that also live on GitHub; neither sample is representative of how
those systems are used. 130 GitLab and 20 CircleCI files were not parsed by the tool and are not in the numbers. The
raw files and the list of flagged values stay under the gitignored `ml/data/other/`.

## Does a tree forest added to the secret network help? (`secrets/ensemble.py`, ML roadmap stage M2)

Question: gradient-boosted trees scored higher than the network in `baselines.py` (F1 0.969 against 0.953), so does averaging a forest with the network beat the network alone? Same data, features, sample weights, hard-negative mining, validation-chosen threshold and test definitions as `train.py`; LightGBM, 200 trees, depth 6, fixed before looking at the test set. 15 seeds each (the network's five `seeds.py` seeds plus ten more).

| model alone, own validation threshold, mean of 15 seeds | F1 | unseen-provider recall | real values flagged (of 5,707 held-out) |
|---|---|---|---|
| network | 0.949 (SD 0.012) | 0.880 | 10.5 |
| forest | 0.970 | 0.904 | 14.0 |
| mean of probabilities | 0.966 | 0.919 | 11.3 |
| **mean of logits (shipped)** | 0.965 | 0.917 | **9.3** |

Paired against the network, the logit mean is better on unseen-provider recall in 14 of 15 seeds (+0.037, bootstrap 95% interval +0.032 to +0.042 over the unseen rows). The forest alone flags more real values (14.0), so it is not used alone.

Gate (plan wording: beat the network by more than its seed spread, without raising real-value alarms): passed. A stricter reading (twice the spread) fails on F1 only because one of the 15 network seeds is a poor run (SD 0.012 against 0.002 over the first five).

Under the shipped policy (pre-filter, then heuristic confirmed at 0.2 or model sure at 0.5), same thresholds as the network (`evaluate_ensemble.py`, scores from the real Rust code). The shipped row is the whole check, looking inside wrapped values included; the other two rows are the policy on one score (the unwrapping adds no real-value flag and changes unseen-provider recall only in the fourth decimal):

| policy on the held-out test | F1 | precision | recall | unseen-provider recall | look-alike alarms per 1,000 | real held-out values flagged |
|---|---|---|---|---|---|---|
| network | 0.943 | 0.937 | 0.949 | 0.932 | 35.2 | 10 |
| **ensemble (shipped)** | 0.958 | 0.967 | 0.950 | 0.932 | 17.6 | 9 |
| ensemble, thresholds chosen on validation (0.3 / 0.7) | 0.963 | 0.984 | 0.943 | 0.912 | 7.7 | 8 |

The validation recipe picked 0.3 / 0.7, but those thresholds give up recall (0.912 unseen-provider recall; short random passwords under credential-named keys such as `DEPLOY_PASSWORD: Zx9Qm2LkP7vR4tYw8NcB3hJf` drop below the bar and the fixtures that expect a flag fail). The shipped policy keeps the network's 0.2 / 0.5 so any difference is the model. That choice was made after seeing the test numbers, which is why the validation-chosen row is kept.

What the forest changes in real files: on 88 sample and fixture files, PC006 findings go from 16 to 13. The three dropped are `ini-values: disable_functions=""` in nextcloud workflows, not secrets. The nine held-out real values the shipped ensemble flags (masked, in `ml/results/secret_ensemble_policies.json`) are: three Rails `ACTIVE_RECORD_ENCRYPTION_*` keys that start with `test`, two MinIO KMS keys, a base64 `OBJECT_STORE_SECRET` that decodes to a `min...` string, a `REGEX` value (a false alarm), a 36-character `username` input and a 56-character `env` input. Most are credential-shaped test values. Judged by hand from key name, masked preview and length: 6 credential-looking, 1 false alarm (`REGEX`), 2 unclear (`username`, `env`). All nine are among the network's ten. Compared value by value, the two flag sets on the held-out real values differ by one: the network alone also flags `ini-values: disable_functions=""` (a false alarm, network 0.85, ensemble 0.17), and the ensemble raises no alarm the network did not.

Caveats: the dataset has no repository field for the synthetic rows, so bootstrap intervals resample rows, not providers, and are narrower than they should be; with 31 held-out providers the unseen-recall gain is a measurement, not a guarantee. Real-value counts are 9 to 10 values, so a difference of one is noise. Cost: 315 KB of JSON and about 0.4 MB of binary.

Results: `ml/results/secret_ensemble.json`, `ml/results/secret_ensemble_policies.json`. Reproduce: `python3 ml/secrets/ensemble.py && python3 ml/secrets/export_forest.py && cargo build --release --example secret_eval && python3 ml/secrets/evaluate_ensemble.py && python3 ml/secrets/export_golden.py`. On macOS import torch before lightgbm (the other order segfaults, two OpenMP runtimes).

### Smaller PC006 payloads (`secrets/benchmark_light.py`)

Question: can a smaller model match the shipped network and forest on the same dataset? The script scores the shipped pair against forest-only, shorter forests, smaller networks, logistic regression and an 80-tree boosted forest. For each candidate it picks thresholds on the validation split only: the best F1 with at most 3 flags per 1,000 real values. A candidate counts as eligible if validation F1 is within 0.005 and recall within 0.01 of the shipped pair, and the payload is smaller. Validation F1 and size are the only selection criteria.

Result (`ml/results/secret_light.json`): the shipped 200-tree forest alone is eligible and is selected, at 323 KB against 1,198 KB. Validation F1 is 0.967 against 0.957, and test F1 is 0.969 against 0.959. It is not a safe swap, though. On the unseen-provider split its recall is 0.880 against 0.931 for the shipped pair, and on the test split it flags 9 of 2,875 real values against 4. The 100-tree forest alone (167 KB) shows the same pattern, with unseen recall 0.869. The validation-based selection does not look at the unseen-provider split, which is why it picks a candidate that loses there. Treat this as a size and accuracy trade-off, not an improvement. Real-value flag counts are small, and this is one dataset and one seed. The shipped model is unchanged.

Reproduce: `python3 ml/secrets/benchmark_light.py --output ml/results/secret_light.json` after `cargo build --release --example secret_eval`. Use `--export-dir` to write the selected payloads. The script loads LightGBM after scikit-learn on purpose; the reverse order segfaults the MLP fit on macOS.

## Can fix commits teach a script-risk model to beat PC029? (`script_risk/`, ML roadmap stage M4)

The gate was written before the data was looked at (`docs/ML_ROADMAP.md`, notes on gates). Baseline: the exact rule PC029 (`${{ github.event… }}` text contexts in `run:`). The local corpus holds about 2 positives in 3,413 workflows, so labels came from public fix commits found through the GitHub search and commits APIs (generic search terms, public repositories, raw file contents; nothing about this project went into a request).

**Data.** 7,035 candidate commits from 10 message queries sliced by year; the 1,500 most workflow-like were fetched; 548 changed a workflow file; 943 before/after file pairs were labelled. A unit is one `${{ expression }}` in a `run:` or github-script `script:` before the fix. **Positive:** the author moved it into an `env:` value in the same step. **Kept (hard negative):** the same commit left it in the script. Gate pool: messages that name injection, untrusted input, pwn, GHSL, CVE or a vulnerability, and no tool name. After removing duplicate before-files: **2,536 units, 1,054 positives from 212 repositories** (minimums 300 / 100 / 40 met). Split by repository 60 / 20 / 20: test is 440 units from 56 repositories.

**Hand review (50 positives, 30 kept, read before trusting the labels).** About 14 of 50 positives are blanket clean-ups of harmless values in a security commit (`github.repository`, `matrix.*`, `github.event_name`, `github.run_id`, `github.sha`, `secrets.*`): label noise of roughly a quarter. Of 30 kept values, about 3 look risky and were left by the author (`github.head_ref`, step outputs): about 10%. Several "human" commits are really tool-driven without naming the tool (a Semgrep rule id in the message, SonarCloud, bot-style "Sentinel" commits), so the tool/human split leaks. Positives are therefore "what a fix author moved to the environment", which is a proxy for risk, not a measurement of it.

**Results (`ml/results/script_risk.json`).**

| on the 56 test repositories | F1 | precision | recall | difference to PC029 (95%, bootstrap over repositories) | findings per 1,000 corpus workflows (workflows with a finding) |
|---|---|---|---|---|---|
| PC029 | 0.237 | 0.91 | 0.14 | | 0.6 (0.6) |
| extended list: classes with train precision >= 0.5 | 0.694 | 0.64 | 0.76 | +0.457 (+0.292 to +0.590) | 349 (113) |
| logistic model on expression tokens | 0.711 | 0.59 | 0.90 | +0.474 (+0.285 to +0.609) | 642 (168) |
| narrow list (post hoc, train precision >= 0.75) | 0.327 | 0.68 | 0.22 | +0.091 (+0.013 to +0.175) | 34 (20) |

- **Headroom is large:** PC029 recalls 10% of the positives (precision 0.85). Fix authors mostly move `inputs.*`, `steps.*.outputs.*`, `needs.*.outputs.*`, `github.event.inputs.*`, `github.ref_name`, `github.event.client_payload.*` and `github.base_ref`, none of which PC029 lists.
- **The misses are listable, so a model is not needed:** the logistic model does not beat the list (0.711 against 0.694, intervals overlap). The model is dropped.
- **Why not the broad list:** fix authors keep about half of these values in scripts too (`steps.*.outputs.*`: 154 moved, 152 kept on the training repositories; `inputs.*`: 80 moved, 48 kept), so the labels do not say they are risky. Flagging them would also touch 11% of the corpus workflows (the logistic model 17%). The gate's alarm clause fails for both pre-registered candidates, but see the note on that clause below: it was degenerate, so the failure is not itself evidence.
- **The narrow list is post hoc:** the 0.75 bar was chosen after seeing the training table and the first list's alarm rate. It adds `github.event.client_payload`, `github.event.inputs`, `github.event.pull_request.title`, `github.head_ref` (already in PC029) and `github.ref_name`. It gains +0.09 F1 (interval above zero) and flags 2.0% of the corpus workflows (34 findings per 1,000 workflows; PC029: 0.6). It fails the gate's "at most twice PC029's alarms" clause as written. Its new contexts (`github.ref_name`, `github.event.inputs.*`, `github.event.client_payload.*`) need push, dispatch or write access to set, while PC029's list is text any outsider can set, which argues for Info level at most. The maintainer decided to ship it as an Info-level extension of PC029 (`github.ref_name`, `github.event.inputs.*`, `github.event.client_payload.*`; the PR title and `head_ref` were already in PC029). It is a maintainer decision on a post-hoc list, not a result that passed the gate.

**On the alarm clause.** It was degenerate: PC029 was already known to fire on 2 of 3,413 workflows, so "at most twice PC029" meant about 4 findings across the whole corpus and any extension was bound to fail. A future gate should use an absolute budget (for example, no more than 2% of workflows) rather than a multiple of a near-zero baseline. The model decision does not depend on the clause: the model does not beat the list.

Caveats: positives are author actions with about a quarter noise; one organisation or bot can contribute many near-identical files (bootstrap is by repository, but a few repositories have many units); the search is keyword-based and biased to commits that say "injection"; the corpus alarm check counts expressions in scripts, not exploitable ones. Reproduce: `python3 ml/script_risk/mine.py search`, `commits`, `label`, then `python3 ml/script_risk/analyze.py` (data lands in the gitignored `ml/data/script_risk/`).

## Does the `needs:` graph add signal for how long a workflow takes? (`graph_spike.py`, ML roadmap graph stage)

The graph study (rounds 1 and 2) found structure helped only on a rule that is already exact, so the spike asked a relational question with a label no PipeChecker rule produced: the real wall-clock time of a workflow (median minutes over first-attempt runs of at least 30 s, at least 20 runs; same definition as `runtime.py`). Wall-clock time of a job DAG depends on chains of `needs:` and on parallelism, so graph structure ought to matter if it matters anywhere. The gate was fixed before running: on held-out repositories (GroupKFold), adding graph features to the best per-job feature set must cut the mean absolute error of log duration by at least 5% **and** the bootstrap-over-repositories 95% interval must exclude zero. Only then would a graph neural network and Rust inference be built (a network sees nothing that hand-made graph features cannot, on this much data).

1,444 workflows in 186 repositories. Per-job features: step counts, script size, matrix size, runner OS, 20 command keywords, summed and maxed over jobs. Graph features: longest `needs:` chain, widest level, edges, roots, maximum fan-in, and the heaviest path by steps, script size and matrix size. Gradient-boosted trees, 3 seeds averaged.

| features | MAE of log duration | within 2x |
|---|---|---|
| constant (median) | 1.385 | 0.30 |
| per-job, no graph | 1.258 | 0.37 |
| per-job + graph | 1.255 | 0.37 |
| graph only | 1.293 | 0.35 |

Adding the graph cuts the error by 0.2% (95% interval -0.9% to +1.3%): **gate failed, stop**. No graph network, no Rust graph inference. Graph features alone nearly match per-job features, which says they mostly re-encode size, not order. Caveats: the target is barely predictable from the config (typical error 3.5x; the repository's runner and test suite dominate), which limits how small a gain this test can see, but the upper end of the interval, +1.3%, is well below the 5% bar; hand-made graph features are not a network, but the same argument applies; one target was tried. Results: `ml/results/graph_spike.json`.

## Does the team head help a simulated user? (`examples/head_sim.rs`, ML roadmap M5)

No real person has labelled values, so this is a simulation: it shows what the head does when its inputs behave as designed and that it stays quiet or refuses when they do not. It cannot show that real teams label this way. `cargo run --release --example head_sim` (needs the local dataset) writes `ml/results/head_simulation.json`.

Setup: a team with six key names of its own (`DEPLOY_ID`, `TRACE_ID`, ...) holding random-looking values that are not secrets (144 values the shipped detector flags with median score 0.994), 2/3 of them clicked "not a secret", 1/3 held out; plus 120 ordinary values from the validation split with their true labels (the standard test split is kept apart).

| scenario | result |
|---|---|
| A: team-specific harmless keys | head trained (8 keys); **false alarms on held-out values of those keys 48 to 8**; ordinary held-out decisions changed 0 of 120; real-value alarms on the standard test split 4 to 4; 4 of 8,598 standard test decisions changed (rows under key names the head learned) |
| B: 40% of the verdicts clicked at random | refused: it would have moved a built-in test value across the bar |
| C: verdicts that agree with the detector | refused: no held-out gain |
| D: 49 verdicts | refused: needs 50, with 10 of each kind |
| E: a real credential under `DEPLOY_TOKEN` after A | key unchanged (shift 0), still flagged |

Findings that changed the design: (1) with a fixed strong pull towards zero (the original `lambda = 2`) the head removed only 5 of the 48 false alarms, because a per-key shift saturates near -3 and these values are scored about 99% secret; so training now cross-validates three strengths (2, 0.5, 0.125) on the team's own verdicts; the grid was chosen after seeing that failure, so scenario A is not an independent test of it. (2) The held-out gate cannot detect label noise, only inconsistency: with 40% random clicks on the team's keys a head still beats the shipped detector on its own noisy folds; here the built-in-test check caught it, which is luck of this setup. (3) A head must now cut held-out log-loss by at least 5%; before, scenario C produced an 80-key head from verdicts that only agreed with the detector.

Caveats: the team's values are generated secrets used as identifiers, scored far more confidently than most real false alarms; real clicking is noisier and labels fewer keys; one seed.

## M1b: the GitLab and CircleCI gap after the forest and an exact filter (`secrets/crossprovider.py`)

The section above measured the network alone. Since then PC006 became network plus forest (M2) and gained an exact `descriptive` filter. The same 900 + 900 files, the same code (`examples/values_report.rs`), re-run:

| | network alone (above) | network + forest | + `descriptive` filter |
|---|---|---|---|
| GitLab flags in 3,825 values | 33 | 11 | **7** |
| GitLab rate against GitHub held-out (1.75 per 1,000) | 4.9x (2.4 to 11.2) | 1.6x (0.6 to 4.3) | 1.0x (0.3 to 3.0) |
| CircleCI flags in 1,253 values | 4 | 2 | **2** |

Gate, an absolute budget written before the re-run (`docs/ML_ROADMAP.md`): at most 2 hand-reviewed **false alarms** per 1,000 values, because the raw flag rate mixes in dummy credentials that are real hardcoded secrets. Review of the 9 flags (key name, masked preview, length, source file):

- GitLab, 7 flags: 5 look like credentials (a Codecov-style UUID token, two dummy database passwords, a database URL with user:password, a Telegram-style bot token that looks real); 2 are false alarms (a debops config string, a board name). **2 of 3,825 = 0.5 per 1,000, 95% interval 0.06 to 1.9: pass.**
- CircleCI, 2 flags: both credential-shaped (a dummy Django key, a BrowserStack-style key). **0 of 1,253, interval up to 2.9: inconclusive**, only because the sample is small.

The `descriptive` filter (`is_descriptive_key` in `src/auditors/secrets.rs`) came from the GitLab false alarms read in the first review: an algorithm name (`AWS4-HMAC-SHA256`), a repository name, a licence id and a branch name. Checked on GitHub before keeping it: held-out F1 0.959, precision 0.967, recall 0.951 and real held-out flags 9 are unchanged, unseen-provider recall 0.933 against 0.934. The first version keyed on the key name only and lost 0.7 points of unseen-provider recall, because the synthetic training data pairs provider tokens (`AIza...`, `shpat_...`) with arbitrary key names such as `REPOSITORY`; it now also requires the value to look like a name (short chunks joined by `-_/.:`).

**A larger sample, and what it showed.** The scraper (`ml/scrape_other.py`, 80 more search words) fetched 1,100 more GitLab and 1,164 more CircleCI files; `original_files.txt` keeps the first 900 + 900 apart, and `crossprovider.py --only new|original` measures them separately. On the new files alone, the first-round filters were an independent test and the answer was mixed: the `descriptive` filter never fired (none of the 20 new flags had a branch, repository, licence or algorithm key), and the false-alarm rate was over the budget (GitLab 12 of 4,242 = 2.8 per 1,000, CircleCI 3 of 2,299). Reading them: `^`-anchored build-target regexes (6, from one U-Boot project mirrored in two repositories), a project UUID, a placeholder JWT public key, a publishable Clerk key, an Ethereum address, a Windows path and a plain download link. Second-round exact filters, written from those flags: `pattern` (`^` plus only regex characters), `public` (an Ethereum address, a Windows path, a plain link under a `*_URL`/`*_LINK`/`*_DOWNLOAD` key with no token-sized chunk), and key names with `public`, `publishable`, `uuid` or `address`. A first version of the link rule skipped every webhook URL (321 generated positives, the secret is in the path) and cut recall on generated positives from 0.951 to 0.924; it now needs a link-naming key without secret words and no chunk over 20 characters, and GitHub held-out numbers are back to F1 0.958 (was 0.959), recall 0.950 (0.951), real held-out flags 9 (9).

| files | before round 2 | after round 2 | reviewed false alarms after |
|---|---|---|---|
| GitLab, new 1,100 | 16 flags | 7 | 3 of 4,242 (0.7 per 1,000, up to 2.1) |
| CircleCI, new 1,164 | 4 | 1 | 0 of 2,299 (up to 1.6) |
| GitLab, original 900 | 7 | 7 | 2 of 3,825 (0.5, up to 1.9) |
| CircleCI, original 900 | 2 | 2 | 0 of 1,253 (up to 2.9) |
| **GitLab, all 2,000** | | 14 | **5 of 8,067 (0.6, interval 0.2 to 1.5): pass; rate ratio 1.0 (0.4 to 2.5): pass** |
| **CircleCI, all 2,064** | | 3 | **0 of 3,552 (up to 1.0): pass; rate ratio 0.5 (0.1 to 1.9): pass** |

All 9 credential-shaped flags (passwords, database URLs, a Stripe test key and others) survived round 2, and the original files' flags did not change, so the new filters removed nothing there. Caveat: round 2 was designed on the new files, so the combined figure is not an independent estimate; a third sample would probably turn up new kinds. Mirrors repeat values (the U-Boot project counts twice).

Not retrained: the budget was met, so the retrain and the provider-token step of the plan were not needed. Caveats: the filter was designed after reading the same files it is measured on, so the GitLab figure is not an independent test of it; the hand review is mine and uses the looser "credential-shaped" notion; one search-based sample, biased to mirrors and small projects; CircleCI cannot be settled without more values.

## Does a workflow's own folder tell us which differences are mistakes? (`norms.py`, repo-norm drift; its planned code PC030 went to a different rule)

Question: when one workflow differs from the rest of its folder on a named policy fact, is that usually an accident worth a one-line fix? Plan and thresholds, fixed and committed before any run: [`docs/superpowers/plans/2026-12-16-repo-norm-drift.md`](../docs/superpowers/plans/2026-12-16-repo-norm-drift.md). This is not the earlier whole-workflow anomaly study; it compares a file only with its siblings in the same repository.

Rule under test: a fact is a deviation when at least 4 other workflows in the folder carry the same key, at least 80% of them agree on one value, and this file does not use it. Four attributes: action version (`uses:`), setup-tool version (`node-version` and so on), runner image within one OS family, and `persist-credentials: false` on checkout (one direction only). Data: the 3,413 workflows from 230 repositories; 155 repositories (3,243 workflows) have the 5 or more workflows the rule needs. The split is by repository hash; the evaluation half is 68 eligible repositories with 1,377 workflows.

- **G1, volume: passes on the evaluation half, narrowly.** 7.33% of eligible workflows get a finding (cap 8%) and 8.86 findings per 100 (cap 12). By attribute, workflows flagged: versions 3.85%, setup versions 0.80%, runner image 1.45%, persist-credentials 1.82%. The development half (8.52%) and all repositories (8.02%) are slightly over the 8% cap, and 48% of evaluation findings come from five repositories, so a few repositories drive the volume.
- **G2, blind hand review: fails.** 80 flagged findings against 80 near-miss controls (a workflow that differs from the plurality of 4 or more siblings, where the plurality share is 50 to 80% so the rule stays silent), shuffled, reviewed without the group label. Flagged: 23 accidental, 32 deliberate or acceptable, 25 cannot tell, **28.8% accidental against the 65% bar**. Near-miss controls: 37 accidental (46.2%, bar at most 35%). Leaving out "cannot tell" does not rescue it: 23 of 55 decided flagged findings (42%) are accidental. The 80% threshold therefore does not even separate real mistakes from near misses; the controls were *more* often accidental than the flagged findings.
  - By attribute (flagged, accidental): action version 43% (12 of 28), setup version 18% (2 of 11), runner image 5% (1 of 20), persist-credentials 38% (8 of 21).
  - Why the flagged findings were not mistakes (reviewer's notes, not a measured breakdown): a file pinned by commit SHA while the others use a tag of the same version is a pin-style difference, not drift; a file that pins an image such as `ubuntu-24.04` while the rest use `ubuntu-latest` is drift in the safer direction; a file that is *ahead* of its siblings on a version is not a mistake in that file; a workflow that pushes commits needs the credentials a `persist-credentials: false` norm removes; generated `*.lock.yml` files cannot be fixed by hand; larger, ARM and `slim` runners are chosen on purpose; a toolchain ref such as `rust-toolchain@1.100.1` was read as a major version.
- **G3, sanity: 1.00 (2,444 pairs), as expected.** It passes by construction for any drift scorer; it only shows the code works.
- **G4, the independent label (did a later commit fix the deviation), was not run:** it needs a crawl, and G2 failed first.

Verdict: **the flat majority rule does not ship, and there is nothing for a model to improve on yet.** The ML step in the plan (a per-attribute prior on how often a deviation is deliberate) was never reached, because the baseline did not clear the precision bar. Caveats: one reviewer, who also wrote the rule; labels "cannot tell" count against the rule by the plan's own terms; the rubric was written by the reviewer after seeing the first 30 items, not knowing their groups, and is in `ml/results/repo_norms_rubric.txt` (every label is in `repo_norms_labels.json`); the blinded sample shows how many sibling files there are and which values they use, but not the counts. The review file holds six-line excerpts of public workflows, like `audit_candidates.json` does; the rest of the corpus stays gitignored.

If this is retried: the evaluation half is spent, because its files were read and the fixes below came from them. A second round must be pre-registered first and tested on the development half (87 repositories, none reviewed) or on new repositories. Only two attributes are worth retrying, action version (43% accidental) and persist-credentials (38%), with a rule that resolves SHA comments to their tag, flags a file only when it is behind its siblings, skips files that push or use a token, and skips generated files. Setup version (2 of 11) and runner image (1 of 20) are far from the bar.

Files: `ml/norms.py`, `ml/results/repo_norms.json`, `repo_norms_review.json` (the blinded sample), `repo_norms_key.json` (answer key), `repo_norms_labels.json`, `repo_norms_rubric.txt`.

### Round 2 (`norms2.py`, action version and persist-credentials only)

Pre-registered in `docs/superpowers/plans/2026-12-16-repo-norm-drift.md` ("Round 2") and `ml/results/repo_norms2_rubric.txt`, committed before the script existed. Run once, on the development half only (87 eligible repositories, 1,866 workflows, none reviewed in round 1). Rule v2: SHA pins resolved to their `# vX` comment, a file flagged for A1 only when its highest major is below the folder's, `rust-toolchain` refs skipped, generated files skipped, and A4 skipped for files that push, hold a token or key, or need `contents: write`.

- **G1 passes.** A1: 19 findings in 10 repositories (0.91% of workflows, 1.02 per 100). A4: 29 findings in 6 repositories (1.55%, 1.55 per 100). Together 45 workflows, 2.41% (budget 5%), 2.57 findings per 100 (budget 8). Concentration is high: the five busiest repositories hold 77% of the findings.
- **G2: pooled bar met, A1 excluded by the minimum count.** Blind review of all 48 flagged findings and 48 near-miss controls: flagged 45 accidental, 3 cannot-tell, 0 deliberate (93.8%, bar 65%); A1 19 of 19, A4 26 of 29. The near-miss controls were also 48 of 48 accidental. The gate says an attribute with fewer than 20 flagged findings does not ship, and A1 has 19, so only A4 is still in the running.

Why that is not evidence to ship:

1. The controls score 100%, so the review does not show that the 80% agreement bar separates mistakes from choices; "older version, no explanation" and "checkout without `persist-credentials: false`" are accidental under the rubric almost by definition. Round 1 found 28.8% flagged and 46% for its controls; round 2 found 93.8% and 100%. Part of that is the rule's new exemptions, part may be a more lenient reviewer; this experiment cannot tell which.
2. One reviewer, who wrote the rule and rubric, labelled all 96 items in a single pass. The plan required a second reviewer on 20 items before any release; that has not happened.
3. The flagged sample comes from 14 repositories, 26 of 48 from two (openclaw, orca). Whether the rule transfers is not shown.
4. G4 (does a later commit make the flagged file match the norm) was not run; it needs a GitHub crawl and the user's go-ahead.
5. The two attributes differ in value. No rule in `src` mentions `persist-credentials`, so an A4 finding would be new (29 findings in 6 repositories, which is the concentration problem again). Existing rules already flag unpinned or outdated action versions in absolute terms (PC009, PC011, PC014, PC016, PC019, PC021, PC025), so A1 would add only "behind this folder", about 1 finding per 100 workflows.

Disclosure, found after scoring and the key had been read, so labels were not changed: several labels deviate from the committed rubric, which lists a matching upload and download pair that must stay on one major, and "legacy" as deliberate. Items 7, 14, 39, 53, 70, 80, 82 and 88 are paperclip workflows that upload and download artifacts at v4 and were labelled accidental; 59 and 73 (grafana) upload a `pr-number` artifact for a downstream workflow; 58 mentions "legacy" in a comment. Items 36 to 65 and 66 to 95 were each labelled in one pass, and A4 items such as 16, 74 and 75 (release or schema workflows) were not checked for later steps that need credentials. Treat 93.8% as an upper bound.

Verdict: the pooled gate is met, A1 is excluded by the minimum count, nothing ships. A release needs the second reviewer, a fresh set of repositories, and for A1 a reason to prefer a folder-relative finding over the absolute rules. A4 is the better candidate, and a plain rule ("checkout without `persist-credentials: false` in a workflow that never pushes") might need no folder comparison at all; that is a different experiment.

### A4 as a plain rule (no folder comparison), 2026-12-16

Counted on the whole corpus before any gate was written, so these numbers are descriptive, not held out. Of 2,492 non-generated workflows with a checkout, 615 push or hold a token or write permission, 933 set `persist-credentials: false` everywhere, and 944 (38%, in 176 of 230 repositories) do neither. A rule that flags those fails any volume budget (round 2 used 5%), so the broad rule is not gated and is only a candidate for an opt-in rule.

Two narrowings were counted: checkout without `false` plus an `upload-artifact` of the whole workspace (5 files in 5 repositories) and checkout without `false` in a `pull_request_target` or `workflow_run` workflow (30 files in 20 repositories). Facts checked in the release notes: `actions/checkout` v6.0.0 stores persisted credentials in a file under `$RUNNER_TEMP` instead of `.git/config`, and `actions/upload-artifact` v4.4.0 stopped uploading hidden files by default (`include-hidden-files`). Most of the corpus is on checkout v6 or v7, so the artifact-leak path is mostly closed on current versions; the 5-file variant is dropped (under the 20-finding minimum, and mitigated). The privileged-trigger variant overlaps an existing rule: `check_pull_request_target` in `src/auditors/secrets.rs` already flags `pull_request_target` with a checkout lacking a `ref:` restriction; only `workflow_run` is not covered.

No experiment was run. Decision (2026-12-16): the broad rule ships as **PC030, off by default**, with correctness tests and no precision claim. Its per-job form, checked against an independent Python predicate over the 3,409 corpus workflows the parser reads, agrees on every file the Python side could parse (2 files only the Rust parser reads differ in that way) and flags 2,269 jobs in 1,041 files (31% of files). A default-on narrowing would need a new rubric where a label can come out negative (is the stored token reachable by code the repository does not control), a hand review on freshly scraped repositories, and a check of which of the 30 files were already seen in rounds 1 and 2.

## Not done

- Synthetic cycle / dangling-`needs` experiment (PC004, PC005 have almost no real positives). Plain GCN/SAGE with
  a symmetric adjacency cannot tell a directed cycle from a diamond DAG; direction-aware aggregation would be needed.
- Graph-level labels (PC021 etc.) and a graph readout head. Only node labels are modelled.
- Rust inference (`--ml-score`) from exported weights (not worth it given the integration conclusion above).
- Labels in Result 1 are PipeChecker's own output, false positives included; the model cannot beat the linter it imitates.
- Seeds vary only initialisation; the splits are fixed (Result 1) so differences of a few F1 points are not significant.

## Dashboard evidence

- `python3 ml/secrets/baselines.py` trains entropy-only, logistic-regression and gradient-boosted-tree models on the same data and scores them like `train.py` (`ml/results/secret_baselines.json`); see "Why a neural network?" in `docs/ML_SECRET_DETECTOR.md`.
- `python3 ml/secrets/training_curve.py` re-runs both training stages of `train.py` with logging and writes `ml/results/secret_training_curve.json` (checks the result against the shipped weights).
- `python3 ml/secrets/seeds.py` trains the shipped recipe five times (`ml/results/secret_seeds.json`).
- `python3 ml/dashboard/make_proof.py` writes `src/gui/proof.json` (the numbers in the dashboard's Evidence panel) from the evaluation results.
- `python3 ml/dashboard/make_library.py` copies the scraped workflows to `~/Desktop/PipeChecker-training-workflows` with an `INDEX.json`. The dashboard no longer shows a library; the index is what a sample-folder recipe reads.
- The hosted replay copy of the dashboard (`build_gui.py`) was retired in 0.5.1.

## Attacking the secret detector, a character network, and an unsure band (0.6.8)

Design and bars, written before the runs: [`docs/superpowers/specs/2026-12-17-attack-and-defend-design.md`](../docs/superpowers/specs/2026-12-17-attack-and-defend-design.md). Full account: [`docs/ML_SECRET_DETECTOR.md`](../docs/ML_SECRET_DETECTOR.md).

```
cargo build --release --example secret_eval --example values_report
python3 ml/secrets/explain_eval.py     # results/explain.json
python3 ml/secrets/charcnn.py          # results/char_model.json (not shipped)
python3 ml/secrets/harden.py           # results/attack_defend.json
python3 ml/secrets/conformal.py        # results/conformal.json, writes the band into src/ml/secret_trees.json
```

| Part | Result |
|---|---|
| Score explanation (4-character window) | strongest character inside a planted token 84.5%, earlier method 78.5%, random 59.6%: shipped |
| Disguises against 0.6.7 | 0% caught on the 20 worst wrappings, because the exact rules skipped the wrapper |
| Retraining on disguised values | 0% caught, unseen-provider recall 0.932 to 0.903: not shipped |
| Unwrapping rule | 76.5% caught, test and real-value numbers unchanged: shipped |
| Evolving against random attacker | no better in any of 5 seeds |
| Character network as third voter | unseen-provider recall gain 0.09 points, two of five seeds below baseline: not shipped |
| Conformal unsure band | 0.048 to 0.320, coverage 94.8% and 95.4%: shipped |

The rule's catch rate is measured against the wrappings it was written for, so it is an upper bound for those and says nothing about others.

## What should classify build failures in `pipechecker why`?

The [design](../docs/superpowers/specs/2026-12-17-why-build-failure-design.md) set GitHub Actions as the primary
test set and fixed the model selection rules before evaluation. This run used an AI-to-AI audit in place of the
planned human audit. Codex labelled 100 CI logs blind to Claude's reference labels. They agreed on 82 of 100
cases (Cohen's κ 0.777, above the 0.70 threshold). The experiment measures performance against AI-generated
labels, and its agreement score measures consistency between the two labellers. Human agreement remains unmeasured.

| Model | GitHub held-out macro-F1 | Accuracy |
|---|---:|---:|
| Keyword table | 0.345 | 0.363 |
| Hashed word and character counts with a linear classifier | **0.438** | **0.488** |
| Fine-tuned CodeBERT teacher | 0.378 | 0.418 |
| Distilled student | 0.420 | 0.482 |
| Same student trained without the teacher | 0.408 | 0.456 |

The primary test covers 256 logs from 165 repositories. Macro-F1 covers the six categories with at least 10
examples. The teacher and student both failed their shipping thresholds. The linear classifier is bundled with
`why`, paired with the last-error-lines heuristic after the line scorer missed its separate threshold. The
shipped classifier can misclassify clear failures. It labels the synthetic npm resolution and connection timeout
examples as lint, so the highlighted lines remain important when checking a suggested cause.

The Travis CI data and failure line annotations come from [LogChunks](https://zenodo.org/records/3632351)
by Carolin Brandt, Annibale Panichella, and Moritz Beller (CC BY 4.0). The failure categories added for this
experiment are AI-generated.

The distilled student gained 0.012 macro-F1 over the no-teacher ablation, meeting the pre-specified positive-gain
rule. The paired 95% interval across repositories spans −0.047 to +0.072, so the gain is uncertain. The ablation
also removes the unlabeled logs, so the comparison tests the training recipe that includes both teacher targets
and those extra examples.

See the [full evaluation](results/why_eval.txt) for all splits and the [training record](results/why_train.txt) for
validation results. With the local data and weights, run `python3 -I ml/why/evaluate.py --ai-audit` using
`ml/data/why/audit/ai_answers.csv`.

`python3 -I ml/why/export.py` exports the selected coefficients and confidence threshold and builds synthetic
reference cases. `cargo test --locked rust_matches_python` checks the Rust excerpt, sparse feature indices and
values, and all eight probabilities against Python within `1e-5`. The held-out scores measure the classifier.
The CLI also marks weak evidence as unsure and leaves clearly successful excerpts unclassified.

`python3 -I ml/why/export_distill.py`, run after `evaluate.py`, writes `src/gui/distill.json`: the recorded teacher and student run that the dashboard's **Experiment: big model → small model** dialog shows.
It also writes `src/ml/why_student.bin`, the int8 weights of the student shown. Builds newer than 0.7.3 have them in the
program, only for the dialog's **Try it** tab; `pipechecker why` does not use them. The file holds no CodeBERT weights: the student has its
own, learned from CodeBERT's probabilities and the labels.

### Hybrid follow-up

The original hybrid checked specific error messages and the command in the last failed GitHub Actions step,
then fell back to the linear model. Rule answers carry no model probability. The fallback cutoff is
0.25, chosen on the previous GitHub benchmark after it became development data. The fresh evaluation also
includes a linear control at the same cutoff to separate the effect of rules from the effect of answering more.

On 120 previously unused repositories with blind AI labels, the hybrid got **54 of 120 correct (45.0%)** and was
unsure 11 times. Rules alone got 36.7%, the original linear CLI got 19.2%, and the same-cutoff linear control
got 40.0%. Every unsure counted as wrong. The strict **over 60%** threshold failed. A second blind AI reviewer
agreed on only 7 of 24 sampled labels (κ 0.134), so these references need adjudication before making a release
accuracy claim. This is a development candidate with an unmet release gate.
See the [protocol and results](results/why_hybrid.txt).

A second pass reviewed all 120 jobs against their source logs and adjudicated conflicts without changing the
classifier or the sample. It revised 43 labels. With every unsure still counted as wrong, the hybrid reached
**64 of 120 correct (53.3%)**, below the release threshold. Rules alone reached 45.0%, the original linear CLI
22.5%, and the same-cutoff linear control 40.8%. This score is a replay using revised AI-adjudicated labels.
Five jobs still lack decisive causal evidence and retain the `other` category.

With the local manifest and raw logs, build `cargo build --release --example why_compare`, then run
`python3 -I ml/why/evaluate_hybrid.py --reference ml/why/hybrid_reference_v2.csv` with the
[revised reference CSV](why/hybrid_reference_v2.csv). Omit the reference option to reproduce the original
evaluation with the original local labels.

### Failed-step classifier

The updated hybrid looks for the first unhandled failed step in GitHub Actions logs. It reads the beginning
and end of that step's output, skips echoed commands and environment variables, and gives specific causes
precedence over wrapper messages. It includes a matching source line in the explanation when available.
For logs without step markers it reads the usual error excerpt. The linear coefficients and the 0.25
fallback cutoff carry forward from the original hybrid.

The follow-up benchmark uses one failed job from each of 120 public repositories. The collector excludes
repositories from training, development, the earlier holdout and LogChunks. Each model sees the same raw
logs. The benchmark counts every unsure as wrong and requires at least 73 of 120 correct. Reviewers assign
one cause from the existing eight categories using the source log with model predictions hidden.

The revised hybrid scored **60/120 (50.0%)**, with 12 unsure. The previous hybrid scored 58/120
(48.3%), updated rules alone scored 48/120 (40.0%), and the original linear classifier scored 24/120
(20.0%). The same-cutoff linear control scored 47/120 (39.2%). The release gate failed.
The follow-up used AI-assigned, source-checked labels. The first audits included cross-job evidence,
which was corrected before scoring. See the [follow-up report](results/why_hybrid_followup.txt)
and [frozen reference](why/hybrid_followup_reference.csv).

### Policy, infrastructure, and dependency failures

The third candidate recognizes more explicit policy rejections, transport and authorization
errors, and missing packages, images, SDKs, and toolchains. It can read failed action output
when GitHub supplies an error annotation without an exit footer. The linear model and both
confidence cutoffs carry forward.

The updated hybrid scored **67/120 (55.8%)** on a third set of public repositories, compared
with 65/120 (54.2%) for the previous hybrid. The gate requires 73 correct answers. Each
unsure was counted as wrong. A separate AI reviewer agreed with 21 of 30 randomly audited
labels before adjudication. See the [third benchmark report](results/why_hybrid_third.txt)
and [frozen reference](why/hybrid_third_reference.csv).

### Learned failed-step classifier

An L2-regularized classifier now combines the failed-step excerpt, diagnostic
strength, command and job phase, and the original linear scores. Explicit causes
retain precedence. The fourth holdout used 120 public repositories and excluded
surplus downloads from earlier collections.

The learned hybrid scored **88/120 (73.3%)**, up from 79/120 (65.8%) for the previous
hybrid on the same jobs. Every unsure counted as wrong. The evaluator now requires
at least 70% accuracy (84 correct out of 120). The learned hybrid meets that gate
against the frozen, source-checked AI labels. [Fourth benchmark report](results/why_hybrid_fourth.txt)
and [frozen reference](why/hybrid_fourth_reference.csv).


## Does learning from a large model improve the secret detector? (`secrets/teacher.py`, `secrets/distill.py`, 2026-12-24)

No version passed, so the shipped detector is unchanged. The rules were written and committed before any training:
`docs/superpowers/plans/2026-12-24-secret-distillation.md`.

A teacher (ModernBERT-base, two copies, each trained on half of the training values; it never ships) was meant to teach
the shipped 64-unit network. Three versions were planned: the network retrained alone, taught by the shipped detector
(a control), and taught by the teacher. The third was not run: on development data the teacher caught 0.934 of
held-out providers' secrets against the shipped detector's 0.931 (6 providers better, 8 worse; it misses every
OpenShift token), short of the required 0.02.

The exam is a fresh set, scored once: 1,160 secrets in formats no model saw, 500 in known formats, 4,012 non-secrets,
and every value the Secret check reads in 4,064 GitLab and CircleCI files. New weights are compared after choosing
thresholds by one rule; each version is the best of ten seeds on development data.

| Version | Unseen formats caught | Known formats caught | New non-secrets flagged (of 1,012) | Known non-secrets flagged (of 3,000) | Real files: secrets / false alarms |
| --- | --- | --- | --- | --- | --- |
| Shipped, as it is (0.2 / 0.5) | 0.978 | 0.946 | 233 | 65 | 10 / 11 |
| Shipped, at the threshold rule (0.21 / 0.27) | 0.977 | 0.950 | 236 | 61 | 11 / 30 |
| Retrained alone | 0.973 | 0.946 | 235 | 62 | 10 / 9 |
| Taught by the shipped detector | 0.979 | 0.952 | 249 | 71 | 9 / 27 |
| Teacher alone (cannot ship) | 0.985 | 0.950 | 195 | 76 | not run |

- Retrained alone: fewer unseen-format secrets caught (1 format better, 4 worse). On real files it raises 2 fewer false
  alarms and finds one new token, but it loses a database URL with a password that the shipped detector flags.
- Taught by the shipped detector: 11 % fewer misses (33 % was required), more false alarms, and the same URL lost. The
  gain over retraining alone (+0.004 over ten seeds, 9 of 10 better) is below the 0.01 margin, so distillation gets no
  credit.
- The exam was much easier for the shipped detector than the development data (0.978 against 0.931), which left little
  to gain. The teacher's better score on it was seen after the fact and changes nothing: the set is now used, and another
  attempt needs a new one.
- Lowering the shipped thresholds to the rule's values takes real-file false alarms from 11 to 30. The generated
  look-alikes did not predict this.
- 5 of the shipped detector's 11 false alarms on real files are database URLs whose password is a variable (`$VAR`).
  An exact filter now skips them (added after the experiment; no model changed). Same 4,064 files: 16 flags instead
  of 21, all 10 real credentials kept, 6 false alarms instead of 11. The filter was written after reading these very
  false alarms, so the 4,064 files show that it does what it was written to do, not how often it will help on new
  files. On the 79,799 rows of `dataset.jsonl` and `fresh_test.jsonl` no verdict changed; no address there matches the
  filter, so those rows only show that no labelled secret is newly skipped.

Limits: the same AI wrote the exam, the practice strings and the training code; recall on generated formats is not the
share of real leaks caught; the teacher's pretraining has probably seen vendor prefixes. One departure from the written
rules: the teacher's longest rows (160 tokens) were trained in batches of 4, not 8, to fit in memory. No network ever
learned from the teacher, so whether that would help is still untested.

Results: `ml/results/secret_distill*.json`. Reproduce with `secrets/fresh_test.py`, `secrets/distill.py`,
`secrets/teacher.py` and `secrets/score_fresh.py` (each prints its commands with `--help` or in its first lines). The
real-file check needs two local label files under `ml/data/other/` that are not committed, because they point at
credentials in public repositories.

## Do key-aware labels, or hand-edited weights, fix bare UUID and hex secrets? (`secrets/keyaware.py`, `secrets/wsp.py`, 2026-12-26)

An exact rule passed and ships; the learned weights are unchanged. The rules were written and committed before the
exam was scored: `docs/superpowers/plans/2026-12-26-secret-key-aware-labels.md`.

The audit of the shipped detector found one cluster of errors with a cause in the data: a value that is only a UUID or
only hex characters. The generator put such secrets and such look-alikes under the same kinds of keys, so the label
was noise for these shapes (the detector missed 40 of 47 Heroku-style UUID keys and 32 of 47 hex keys in the test
split). The policy tried here: under a credential-named key such a value is a secret, under any other key it is not.
Three ways to apply it were compared against the shipped detector (with one bug fix: a long key that starts like a
version, such as a Cloudflare Origin CA key, was skipped as a version number).

- **Rule**: an exact rule in the Rust code (`is_keyed_secret`), no new weights.
- **Retrain**: the shipped recipe on relabelled data (`dataset_v2`), with 1,200 more look-alikes; chosen over a
  retrain without them on development data (86 against 238 flags on the first exam's new look-alike kinds).
- **Hand edit** (weight-space programming): two hidden units of the shipped network that are never active were
  rewritten by hand from the feature code, with no optimiser; validation data was scored twice.

The second exam (`secrets/fresh_test2.py`, 4,900 generated values, built and hashed before any of this existed) and
the real data, scored with the real Rust code:

| | Shipped | Rule | Retrain | Retrain + rule | Hand edit | Hand edit + rule |
|---|---|---|---|---|---|---|
| UUID or hex secrets under credential names caught (600) | 0.543 | 1.000 | 0.840 | 1.000 | 0.893 | 1.000 |
| UUID or hex values under other names flagged (600) | 185 | 185 | 82 | 82 | 191 | 191 |
| Secrets of 20 invented formats caught (600) | 1.000 | 1.000 | 0.987 | 0.987 | 1.000 | 1.000 |
| Secrets of known formats caught (500) | 0.990 | 0.990 | 0.990 | 0.990 | 0.990 | 0.990 |
| New kinds of look-alikes flagged (600) | 185 | 185 | 159 | 159 | 185 | 185 |
| Known kinds of look-alikes flagged (2,000) | 26 | 26 | 21 | 21 | 35 | 35 |
| Real GitHub values flagged (5,707) | 9 | 9 | 9 | 9 | 9 | 9 |
| Real GitLab and CircleCI files: credentials flagged | 10 | 13 | 13 | 13 | 14 | 14 |
| Real files: other values flagged | 6 | 6 | 7 | 7 | 8 | 8 |
| Real files: the 10 credentials that must stay flagged | 10 | 10 | 9 | 9 | 10 | 10 |

- The rule passes every bar: it adds the three real tokens the audit found (two Codecov tokens, one Packagist token)
  and no other flag anywhere.
- The retrain fails: it drops one real credential (a database address with a password) and 8 of 600 secrets of
  invented formats. It does learn most of the policy (0.840 without the rule, and 103 fewer flags on values under
  other names). Four more seed pairs, scored in Python, give 0.762 to 0.845 and 0.973 to 0.990 on invented formats.
- The hand edit fails: 9 more flags on known look-alikes and 2 more on real files. It reaches 0.893 without any
  training. Like the retrain, it catches a real Sauce Labs access key that the rule misses (`ACCESS_KEY` is not on
  the rule's word list). Its limit is the input: key words
  share 256 hash buckets, so `secret` cannot be told from `node`, or `password` from `attempt`.
- With the rule on, neither set of new weights adds anything the bars asked for.

On the original test split, with the original labels, the whole detector with the rule and the version fix has recall
0.975 (from 0.950), precision 0.914 (from 0.967) and F1 0.943 (from 0.958); on held-out providers recall is 0.951
(from 0.932). The 125 new "false alarms" are all generated hashes and IDs that the generator put under credential
names and labelled harmless; no real value changes (4 flagged). In real files, 4 of 86 bare UUID and hex values are
under credential names and all 4 are tokens, which is the evidence for the policy.

Limits: the exam's policy rows use the same word list as the rule, so the rule's 1.000 is by construction. So is
"nothing else moved" on the exam: it holds no bare UUID or hex value under a secret-sounding key outside its policy
rows (139 were dropped when it was built), so the rule had nothing else there to flag. The three real tokens were
found in the audit, before the rule was written, so these numbers do not measure the rule on files it was not
written from (that came later, in the next section). What can show its cost is the original test split above (125 more alarms on generated values) and the real
values (none more on 31,667 GitHub values, three more on the GitLab and CircleCI files, all tokens). The real files
have 14 known credentials. Of the network's 64 hidden units, 35 are never active on any of 158,826 rows (both
datasets and both exams; `secrets/wsp.py units`).

After a review of the code, the rule was narrowed and nothing measured above changed (0 flags differ on the exam,
on 31,667 real GitHub values and on the real files): it judges only the value as written, not an ID found inside
JSON or a URL under a credential name; it ignores spaces and line ends around the value; it leaves out placeholders
with fewer than four different characters. A key such as `SHARED_SECRET` is no longer taken for a hash name because
it starts with `sha`; that changes one flag on the first exam (a generated hex value under a `shard` key is now
flagged) and none on real values. The exam is now
used and cannot judge a later change. Results: `ml/results/secret_keyaware*.json`, `ml/results/secret_wsp_log.json`.

### The key rule on files it was not written from (`secrets/fresh_crawl.py`, 2026-12-26)

The rules of this test were committed before the files were fetched
(`docs/superpowers/plans/2026-12-26-secret-key-rule-fresh-crawl.md`). The crawl took 4,224 CI files from repositories
in none of the earlier sets: 1,823 found with general search words (the "broad" sample) and 2,401 found by searching
for credential names (the "targeted" sample). 4,103 parsed, and they hold 13,404 values not seen before. The build
before the rule and the build with it scored every value.

| | Result | Bar |
|---|---|---|
| Alarms added by the rule | 20 (flagged values 85 to 105) | |
| Of those: credential / test value in a credential's place / not a credential | 17 / 3 / 0 | at least 70% in the first two: pass |
| Rule alarms that are not credentials, per 1,000 broad files | 0 of 1,823 files | at most 1: pass |
| Alarms removed, or added for another reason | 0 | at most 3 wrong: pass |

The labels come from a separate AI reader that saw each alarm masked (key name, length, first characters, masked
lines around it) and was not told which build raised it.

Limits, which matter more than the table:

- **It is mostly one kind of token.** 13 of the 20 are `CODECOV_TOKEN` and 3 are `SONAR_TOKEN`; the other four are
  `CLIENT_SECRET`, `HMAC_SECRET`, `SECRET_KEY` and `token`. They come from 20 different repositories. A Codecov
  upload token is a credential, but a low-risk one (it lets someone upload coverage reports).
- **27 bare IDs sit under credential names (`secret_fresh_crawl.json`); the rule added 20 alarms.** The learned
  score already flagged 8 of the 27, and the rule added the other 19. The 20th rule alarm is a value that the plain
  text count of bare IDs missed. So every bare ID under a credential name is now flagged, 30% of them by the score.
- **It needs files where secrets are written down.** 19 of the 20 are in the targeted sample and 1 in the broad
  sample (1 in 1,823 files). None is in a GitHub Actions file: the 1,424 GitHub files hold 18 bare UUID or hex
  values and none is under a credential name. The rule matters for GitLab CI and CircleCI files.
- **One reader, an AI.** A credential name over a UUID-length value hints at the rule even with the build hidden. The
  masked list stays in `ml/data/fresh3/view.txt` (not committed) for a human reader.
- **What the word list misses.** Bare UUID or hex values under `CYPRESS_RECORD_KEY`, `ENCRYPTION_KEY` and `ALOES_KEY`
  look like credentials by their name and the rule does not cover them. Adding those names now would be a word list
  written after reading these files, and would need its own test.
- Search results are not a random sample of CI files, and a secret that neither build flags is not found.

The build before the rule, on the same files: of its 81 distinct alarms the reader called 13 credentials, 37 test or
example values and 31 not credentials (GitHub 1 / 16 / 3, GitLab 7 / 14 / 9, CircleCI 5 / 7 / 19). Results:
`ml/results/secret_fresh_crawl.json` (counts and key names only).
