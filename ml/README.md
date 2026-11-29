# Graph neural networks on CI/CD job graphs

Course project (ML theory). Question: can a neural network that sees only raw tokens
of each job, plus the `needs:` graph between jobs, learn which jobs PipeChecker flags,
and does message passing over the graph help?

**Short answer.** On PipeChecker's own rules the graph adds nothing, because almost every rule
looks at one job at a time. On a rule that does depend on other jobs (`download-artifact`
with no `upload-artifact` upstream) a GNN roughly doubles the F1 of a no-edge MLP. Along the
way the network reproduced a PipeChecker false positive (reusable-workflow jobs).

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

## Not done

- Synthetic cycle / dangling-`needs` experiment (PC004, PC005 have almost no real positives). Plain GCN/SAGE with
  a symmetric adjacency cannot tell a directed cycle from a diamond DAG; direction-aware aggregation would be needed.
- Graph-level labels (PC021 etc.) and a graph readout head. Only node labels are modelled.
- Rust inference (`--ml-score`) from exported weights.
- Labels in Result 1 are PipeChecker's own output, false positives included; the model cannot beat the linter it imitates.
- Seeds vary only initialisation; the splits are fixed (Result 1) so differences of a few F1 points are not significant.
