# ML roadmap

PipeChecker ships one learned model today: the 64-neuron network behind PC006, the hardcoded-secret check ([how it works](ML_SECRET_DETECTOR.md)). This page says where more machine learning could help, in order, and what each stage has to prove before it ships.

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

Inference stays pure Rust with no ML crates, the way PC006 does it: train in Python, export JSON weights, run a hand-written forward pass, and pin Rust to Python with golden vectors. That keeps the 5.6 MB binary, a clean `cargo deny`, and builds on all five release targets. It limits models to small networks, linear models and tree ensembles, which is what the evidence supports anyway.

## Stages

| # | Stage | Why try it | Gate (what it must beat) | Status |
|---|---|---|---|---|
| M0 | **Show the score.** Add `ml_score` to every finding the model decided, in JSON and SARIF | the score is currently buried in the message text, so CI consumers cannot filter by it | none: it is plumbing | done |
| M1 | **PC006 on GitLab and CircleCI input.** Measure the flag rate on real GitLab/CircleCI values | the model was trained on GitHub Actions only, and nothing has measured it on GitLab `variables:` or CircleCI `environment:` values | real-value flag rate within about 3x of GitHub's (10 of 31,667, about 0.3 per 1,000), hand-checked; otherwise retrain with the new negatives | measured: **GitLab fails the gate** (8 of 1,256, 6.4 per 1,000; 5 of the 8 look like credentials, 3 are identifiers), CircleCI 0 of 582. Not retrained: too few flags to learn from, [details](../ml/README.md) |
| M2 | **Tree plus network ensemble** for PC006 | trees already score higher than the network | beats the network alone on held-out F1, unseen-provider recall and real-value alarms; if not, document and stop | idea |
| M3 | **Least-privilege `permissions:` suggester** for PC014 | PC014 is the most-fixed finding (18% fix rate), and today it only says "add permissions" | beats a hand-written action-to-permission lookup table on exact-set match with fewer under-grants. If the table wins, ship the table and say it is not ML | idea |
| M4 | **Script-risk model** for `run:` content | no rule reads script text today | beats the regex rule on held-out repos; needs independent labels from before/after pairs of security-fix commits, which is a data project first | research |
| M5 | **Per-user fine-tuning** from verdicts in `~/.pipechecker/feedback.jsonl` | org-specific false positives; `ml/secrets/feedback.py` already trains a candidate from 50 or more labels | a loader for a user weights file with dimension and hash checks, opt-in; never overwrites the shipped weights | idea |

Notes on the gates:

- **M1 follow-up.** The failed GitLab gate calls for a retrain with a split by repository decided before training, and the three false alarms point at identifier-like values (a key fingerprint, a repository name, a licence id). One exact-filter candidate (`fingerprint` as a digest key) is described in `ml/README.md` and not applied, because applying it changes the headline numbers.
- **M1.** The 35 false alarms per 1,000 in the README is measured on generated look-alikes. It is not the number to compare against; the real-value flag rate is. GitLab and CircleCI files found through GitHub search are mostly mirrors and small projects, so the sample is biased, and the result says so.
- **M3.** Labels are independent because the corpus contains permission blocks humans wrote by hand. The cost of a wrong answer is asymmetric: suggesting too few permissions breaks a workflow, so under-grants count against the model more than over-grants.
- **M4.** If the labelled pairs cannot be built, this stage stops there.

## What this does not promise

More learned features does not mean a better linter. Rules that are exact (a cycle in `needs:`, a missing key) stay exact. A stage that loses to its baseline is dropped, and the repo keeps the write-up.
