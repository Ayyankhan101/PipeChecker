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
| M4 | **Script-risk model** for `run:` content | no rule read script text before PC029 | the gate written below, before the data was looked at | **gate failed for a model; the exact rule PC029 ships.** Mined 1,500 public fix commits (548 touched workflows): 2,536 labelled expressions, 1,054 positives from 212 repositories, so the data minimums were met. PC029 recalls only 10% of what fix authors move to `env:`; a context list built on training repositories reaches F1 0.69 against 0.24 on test repositories, but flags 11% of corpus workflows (PC029: 0.06%), the logistic model 17%, so both fail the alarm clause (a degenerate clause, see ml/README.md); authors keep about half of those values in scripts too, and the logistic model does not beat the list. A narrower post-hoc list (+0.09 F1, 2% of workflows, contexts that need push or write access) ships in PC029 at Info level, by the maintainer's decision. [Details](../ml/README.md) |
| G | **Graph model** with Rust inference | structure of `needs:` as a relational signal | adding graph features to per-job features cuts held-out error of real workflow wall-clock time by at least 5%, interval excluding zero (fixed before running) | **gate failed, stopped**: 0.2% (95% -0.9% to +1.3%) on 1,444 workflows in 186 repositories. No graph network was built. [Details](../ml/README.md) |
| M5 | **Per-team head** (a shift per exact key name) fitted from verdicts in `~/.pipechecker/feedback.jsonl` | org-specific false positives | a loader with dimension and hash checks, opt-in, never overwriting the shipped weights; refuses to write unless it beats the shipped detector on held-out folds of the team's own labels and leaves the 35 built-in test decisions alone | **built, opt-in, checked on simulated users only**: `pipechecker train-feedback`, `ml_user_weights:` in the config. Simulated team: 40 of 48 held-out false alarms removed, other keys untouched, noisy or detector-agreeing verdicts refused (`examples/head_sim.rs`); no real person has used it. [Details](ML_SECRET_DETECTOR.md#your-own-labels) |

Notes on the gates:

- **M1 follow-up.** Done: more data (900 files each), a hand review of all 37 flags, and the fingerprint gap in the exact filters fixed (GitHub numbers and weights unchanged). Not done: a retrain, because the gate is inconclusive rather than failed and half the GitLab flags come from one file. If it is wanted later, the real GitHub values carry a repository, so a split by repository is possible, and the candidate goes beside the shipped weights.
- **M1.** The comparison number is the real-value flag rate on GitHub values the model never trained on (10 flagged of 5,707 in the validation and test splits). Not the train split, which the model learned from and flags none of, and not the 35 false alarms per 1,000 in the README, which is measured on generated look-alikes. GitLab and CircleCI files found through GitHub search are mostly mirrors and small projects, so the sample is biased, and the result says so.
- **M3.** Labels are independent because the corpus contains permission blocks humans wrote by hand. The cost of a wrong answer is asymmetric: suggesting too few permissions breaks a workflow, so under-grants count against the model more than over-grants.
- **M4 (gate written 2026-12-04, before any labelled data was looked at).** Baseline: the exact rule PC029. Unit: one `${{ expression }}` inside a `run:` or github-script `script:` of a workflow file.
  - *Labels* come from public fix commits found with the GitHub API. **Positive:** the expression is in a script before the commit, gone from that script after it, and present in an `env:` value of the same step after it (the author moved it to the environment). **Hard negative:** an expression the same commit left inside a script. Anything else (step removed, quoting changed, sanitiser added) is not auto-labelled.
  - *Provenance:* commits whose message mentions zizmor, actionlint, semgrep, codeql, scorecard or step-security are **tool-driven**: a tool flagged the expression, so a label from them only says "the tool flagged it". They may be used for training, never for the gate or test labels. Gate and test labels come only from human-judgement fixes (advisories, GHSL, CVE, "pwn request", hand-written injection fixes).
  - *Split:* by repository, after removing duplicates by the hash of the before-file. Positives from one organisation count as the repositories they are in, not as one point per workflow.
  - *Minimums to proceed:* at least 300 labelled expressions, at least 100 positives, positives from at least 40 distinct repositories in the human pool. Otherwise the stage stops at PC029.
  - *Headroom check first:* PC029's recall on the human-pool positives. At 90% or more no model can beat it: write up and stop. If it misses, categorise the misses. If a longer context list closes the gap, that is an exact-rule extension, decided on the training repositories only and checked on the test repositories. A model is only justified for misses that cannot be listed.
  - *Metric and interval:* F1 of the candidate against PC029 on the test repositories, difference with a 95% interval from a bootstrap over repositories (not rows) that excludes zero; and no more than twice PC029's alarms per 1,000 on the 3,413-workflow corpus.
  - *Note added after the run:* the alarm clause was degenerate (PC029 fires on 2 of 3,413 workflows, so "twice PC029" is about 4 findings); future gates should use an absolute budget.
  - *Hand review before trusting the labels:* about 50 positives and 30 kept-expression negatives from the human pool are read, and the disagreement rate is reported.

## Proposed: M1b, closing the GitLab CI and CircleCI gap

M1 measured PC006 on 900 GitLab CI and 900 CircleCI files and called it inconclusive (GitLab 4.9x the GitHub flag rate, interval 2.4 to 11.2, against a 3x gate; CircleCI 1.8x). Reading the numbers again, the problem is smaller and different than "the model does not transfer":

- The comparison mixes true and false alarms. Of the 33 GitLab flags, 8 were credential-shaped (database passwords, a UUID token, a Telegram-style bot token): those are hardcoded credentials, which is what the rule is for. The 25 false alarms include 16 from one file (14 log-name regexes like `[apt_mark]`). Without that file the false alarms are about 9 in 3,800 values, near 2.4 per 1,000 against roughly 0.7 per 1,000 for GitHub.
- The test is underpowered: 4 CircleCI flags cannot show anything, and one repository can dominate GitLab.

Proposed fix, in order of cost, each step gated on hand-reviewed **false alarms per 1,000 values on held-out repositories**, not raw flag rate:

1. **Measure the right thing.** Change `ml/secrets/crossprovider.py` to report reviewed false alarms and credential-shaped flags separately, cap each file's contribution (so one repository cannot dominate), and widen the sample to about 3,000 files per provider. Fix the gate in advance as an absolute budget (for example, at most 2 false alarms per 1,000 values), not a multiple of the GitHub rate.
2. **Exact filters for what the review found.** Values that are lists of names, regular expressions with escaped brackets, orb-parameter names and template names are not credentials; add them to the exact pre-filter (`clearly_not_secret`), where they cost nothing and cannot regress GitHub numbers. Needs regression tests from the reviewed flags.
3. **Retrain with the new values as negatives**, split by repository, with the reviewed credential-shaped values as positives, and the same held-out-repository gate. Keep `FEATURE_VERSION`; saved dashboard verdicts then stay valid, but the shipped weights change, so a team head must be trained again (it refuses a head for other weights, by design).
4. **Only if 1 to 3 do not meet the budget:** add the provider and place (`gitlab-variables`, `circleci-environment`, `circleci-orb-parameter`) as input tokens. That changes the features (`FEATURE_VERSION` 2) and invalidates saved verdicts, so it needs a migration note; it is the last resort.

Expected effort: steps 1 and 2 in a day, step 3 in another, step 4 only on evidence.

## What this does not promise

More learned features does not mean a better linter. Rules that are exact (a cycle in `needs:`, a missing key) stay exact. A stage that loses to its baseline is dropped, and the repo keeps the write-up.
