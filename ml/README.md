# Graph neural networks on CI/CD job graphs

Course project (ML theory). Question: can a neural network that sees only raw tokens
of each job, plus the `needs:` graph between jobs, learn which jobs PipeChecker flags,
and does message passing over the graph help?

## Pipeline

```
ml/scrape.py            gh CLI -> ml/data/raw/*.yml   (public repos, gitignored)
examples/dump_graph.rs  Rust: parse + audit each file -> JSONL graph (nodes, edges, labels)
ml/dataset.py           dedupe, split by repository, batch into sparse matrices
ml/gcn_numpy.py         GCN and GraphSAGE layers with hand-derived backprop, Adam
ml/gradcheck.py         finite-difference check of the backprop
ml/gcn_torch.py         PyTorch twin for validation
ml/train.py             train MLP / GCN / SAGE, per-rule F1 -> ml/data/results.json
ml/plots.py             figures
ml/pilot_stats.py       jobs / edges / steps histograms
```

Reproduce:

```
python3 ml/scrape.py --repos 250
cargo build --release --example dump_graph
./target/release/examples/dump_graph ml/data/raw/*.yml > ml/data/all.jsonl
cd ml && python3 gradcheck.py && python3 train.py data/all.jsonl && python3 plots.py
```

## Data

- 3413 workflow files from 223 public repositories (top-starred per language), GitHub Actions only.
  3286 graphs after dropping exact duplicates. Split by repository: 2364 / 374 / 548 graphs.
- 879 graphs have at least one `needs` edge. Median workflow has 1 job, so most graphs are edgeless.
- Node = job. Edge = `needs`. Node features: hashed bag (2048 buckets) of raw tokens from the job's YAML
  (keys, `uses` strings, runner, words of `run:` commands). No rule outcome is precomputed.
- Labels: the PipeChecker rule codes raised for that job. Only rules with 40+ positive training jobs are modelled (14 rules).

## Models

All trained full-batch with Adam, weighted binary cross-entropy (positive weights
`sqrt(neg/pos)`, capped at 10), L2 1e-4, hidden size 64, 300 epochs, 3 seeds, early model
selection on validation mean AP, per-rule thresholds tuned on validation.

| name | layer |
|---|---|
| MLP | `H' = relu(H W)` |
| GCN | `H' = relu(A_hat H W)`, `A_hat = D^-1/2 (A+I) D^-1/2` |
| SAGE | `H' = relu(H Ws + (M H) Wn)`, `M` = neighbour mean without self loop |

## Correctness checks

- `gradcheck.py`: analytic vs central-difference gradients, float64, all variants. Max relative error below 7e-7.
- Gradients equal PyTorch autograd's at init to about 1e-7 (float32 precision).
- Gradient-descent loss curves of numpy and PyTorch from the same init stay within 2e-2 over 300 epochs
  (loss about 2.6). Adam curves diverge more because Adam turns float round-off into different steps, so the
  curve comparison uses plain gradient descent.

## Results (test F1, rules with 10+ positives, mean of 3 seeds)

| model | all test graphs | graphs with `needs` edges |
|---|---|---|
| MLP (no edges) | 0.640 | 0.649 |
| GCN 1-hop | 0.445 | 0.420 |
| GCN 2-hop | 0.479 | 0.438 |
| SAGE 1-hop | 0.616 | 0.616 |
| SAGE 2-hop | 0.611 | 0.606 |

Per-rule table: `python3 train.py` output, or `ml/data/results.json`.

## Findings

1. **Graph structure did not help.** The no-edge MLP is as good as or better than every graph model. The
   rules PipeChecker implements are almost all local to one job (timeout, pinning, permissions, ...), so the
   neighbours carry no extra signal. This is a result, not a failure of the method.
2. **Plain GCN hurts.** Its layer shares one weight between a node and its neighbours and averages them, so
   a job's own tokens are blurred with its neighbours' (oversmoothing). F1 drops from 0.99 to 0.57 on PC003.
   SAGE, with a separate self weight, recovers the MLP result because it can learn to ignore neighbours.
3. **The network found a PipeChecker bug.** All 946 jobs flagged PC003 ("job has no steps") in the data are
   jobs that call a reusable workflow with a job-level `uses:`, which is valid GitHub syntax. PC013
   (missing `runs-on`) fires on the same jobs. The MLP predicts them at F1 0.99 because it learned that
   pattern, i.e. it reproduced the linter's false positive.
4. **Semantic rules are hard from hashed tokens.** PC009 (unpinned action), PC014 and PC020 stay below 0.4 F1;
   they depend on exact strings or numbers that bag-of-hashed-tokens blurs.

## Not done

- Synthetic cycle / dangling-`needs` injection experiment (PC004, PC005 have almost no real positives).
- Graph-level labels (PC021 etc.) and a graph readout head. Only node labels are modelled.
- Rust inference (`--ml-score`) from exported weights.
- Labels are PipeChecker's own output, including its known false positives; the model cannot be better than the linter it imitates.
