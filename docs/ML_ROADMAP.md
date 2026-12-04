# ML roadmap

PipeChecker ships one learned detector today: the 64-neuron network plus 200-tree forest behind PC006, the hardcoded-secret check ([how it works](ML_SECRET_DETECTOR.md)). This page says where more machine learning could help, in order, and what each stage has to prove before it ships.

## The rule

A model ships only if it beats a **plain non-ML baseline** on **held-out repositories**, using **labels PipeChecker did not produce itself**. Every stage below names its baseline, its gate and what happens if it fails. A failed gate is written up in [`ml/README.md`](../ml/README.md) like the earlier ones; it is a result, not a retreat.

Why so strict: the experiments already in `ml/` mostly failed their own tests.

| Experiment | Result | Why it did not ship |
|---|---|---|
| Secret detector (PC006) | shipped | F1 0.63 to 0.94 on the held-out test; 1,349 to 10 flagged real values on 3,300 public workflows |
| Graph network as a second opinion on every rule | not shipped | its labels were PipeChecker's own rules, so it can only imitate the linter; of 60 judged disagreements, 50 were model errors and 1 was a linter miss |
| Anomaly scoring of workflows | not shipped | it measured size and rare words, not misconfiguration |
| Job duration from the config | not shipped | ranks jobs well (Spearman 0.65) but half are off by more than 2x |
| Rank findings by how often they get fixed | not shipped | AUC 0.696 against 0.695 for plain severity order |
| Bigger network | not planned | gradient-boosted trees already score slightly higher than the shipped network (F1 0.97 against 0.95), so more capacity is not what is missing |

Also ruled out: a language model inside the linter. PipeChecker runs offline, in milliseconds, with no network, and its findings must be reproducible.

The graph study did find one place where structure helps: a rule about artifacts downloaded without an upstream upload went from F1 0.36 to 0.83 once the model could see the `needs:` edges. That is the pattern to look for: relational or semantic questions a regex cannot express.

## Constraint on how models run

Inference stays pure Rust with no ML crates, the way PC006 does it (a network, and since M2 a tree forest, `src/auditors/trees.rs`): train in Python, export JSON weights, run a hand-written forward pass, and pin Rust to Python with golden vectors. That keeps the 5.6 MB binary, a clean `cargo deny`, and builds on all five release targets. It limits models to small networks, linear models and tree ensembles, which is what the evidence supports anyway.

## Stages

| # | Stage | Why try it | Gate (what it must beat) | Status |
|---|---|---|---|---|
| M0 | **Show the score.** Add `ml_score` to every finding the model decided, in JSON and SARIF | the score is currently buried in the message text, so CI consumers cannot filter by it | none: it is plumbing | done |
| M1 | **PC006 on GitLab and CircleCI input.** Measure the flag rate on real GitLab/CircleCI values | the model was trained on GitHub Actions only, and nothing had measured it on GitLab `variables:` or CircleCI `environment:` values | flag rate within 3x of GitHub's rate on values the model never trained on (10 of 5,707, about 1.75 per 1,000), judged by a rate-ratio interval; otherwise retrain with the new negatives | measured on 900 files each, **inconclusive**: GitLab 33 of 3,825 values (4.9x, 95% interval 2.4 to 11.2; 2.9x without the one file that holds half the flags), CircleCI 4 of 1,253 (1.8x, 0.4 to 6.3). Fingerprint filter fixed; not retrained. [Details](../ml/README.md) |
| M2 | **Tree plus network ensemble** for PC006 | trees already score higher than the network | beats the network alone on held-out F1 and unseen-provider recall by more than the network's own seed spread, without raising real-value alarms; if not, document and stop | **shipped**. 15 seeds, model alone: F1 0.965 against 0.949 (network seed SD 0.012), unseen-provider recall +0.037 (better in 14 of 15 seeds), real held-out values flagged 9.3 against 10.5 of 5,707. Under the shipped policy at the same thresholds: F1 0.959 against 0.943, look-alike alarms 18 against 35 per 1,000. Strict 2x-spread bar on F1 not met (one network seed is an outlier). [Details](../ml/README.md) |
| M3 | **Least-privilege `permissions:` suggester** for PC014 | PC014 is the most-fixed finding (18% fix rate), and it only said "add permissions"; labels are the hand-written blocks in the corpus | beat a hand-written action-to-permission table on exact-set match by 0.05 without giving too little more often; if the table wins, ship the table and say it is not ML | measured: **gate failed** (learned 0.483 against the table's 0.449, 95% interval of the gain 0.011 to 0.056). **The table ships**, PC014 now names the scopes a job needs at least. [Details](../ml/README.md) |
| M4 | **Script-risk model** for `run:` content | no rule read script text before PC029 | beats the PC029 rule on held-out repos; needs independent labels from before/after pairs of security-fix commits, which is a data project first | **step 1 done**: the exact baseline rule PC029 ships (`${{ github.event… }}` in `run:`). It fires on 2 of 3,413 public workflows (both real), so the local corpus holds about 2 positives and cannot train or gate a model. The ML part waits for fix-commit pairs mined from the GitHub API (needs a go-ahead for the crawl); if they cannot be built, the stage stops here |
| M5 | **Per-team head** (a shift per exact key name) fitted from verdicts in `~/.pipechecker/feedback.jsonl` | org-specific false positives | a loader with dimension and hash checks, opt-in, never overwriting the shipped weights; refuses to write unless it beats the shipped detector on held-out folds of the team's own labels and leaves the 35 built-in test decisions alone | **built, opt-in, not validated on real users**: `pipechecker train-feedback`, `ml_user_weights:` in the config. Checked only on synthetic labels in tests; the planned simulated-user experiment was not run. [Details](ML_SECRET_DETECTOR.md#your-own-labels) |

Notes on the gates:

- **M1 follow-up.** Done: more data (900 files each), a hand review of all 37 flags, and the fingerprint gap in the exact filters fixed (GitHub numbers and weights unchanged). Not done: a retrain, because the gate is inconclusive rather than failed and half the GitLab flags come from one file. If it is wanted later, the real GitHub values carry a repository, so a split by repository is possible, and the candidate goes beside the shipped weights.
- **M1.** The comparison number is the real-value flag rate on GitHub values the model never trained on (10 flagged of 5,707 in the validation and test splits). Not the train split, which the model learned from and flags none of, and not the 35 false alarms per 1,000 in the README, which is measured on generated look-alikes. GitLab and CircleCI files found through GitHub search are mostly mirrors and small projects, so the sample is biased, and the result says so.
- **M3.** Labels are independent because the corpus contains permission blocks humans wrote by hand. The cost of a wrong answer is asymmetric: suggesting too few permissions breaks a workflow, so under-grants count against the model more than over-grants.
- **M4.** If the labelled pairs cannot be built, this stage stops there.

## What this does not promise

More learned features does not mean a better linter. Rules that are exact (a cycle in `needs:`, a missing key) stay exact. A stage that loses to its baseline is dropped, and the repo keeps the write-up.
