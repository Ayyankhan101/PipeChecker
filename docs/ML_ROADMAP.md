# ML roadmap

PipeChecker uses a 64-neuron network and 200-tree forest for the PC006 hardcoded-secret check. The separate
`pipechecker why` command uses a linear classifier to explain failed CI builds. This page records where machine
learning helps and the evidence each feature needs before release. [PC006 details](ML_SECRET_DETECTOR.md)

## The rule

A model ships only if it beats a **plain non-ML baseline** on **held-out repositories**, using **labels PipeChecker did not produce itself**. Every stage below names its baseline, its gate and what happens if it fails. A failed gate is written up in [`ml/README.md`](../ml/README.md) like the earlier ones; it is a result, not a retreat.

Why so strict: the experiments already in `ml/` mostly failed their own tests.

| Experiment | Result | Why it did not ship |
|---|---|---|
| Secret detector (PC006) | shipped | F1 0.63 to 0.96 on the held-out test; 1,349 to 9 flagged real values on 3,300 public workflows |
| Graph network as a second opinion on every rule | not shipped | its labels were PipeChecker's own rules, so it can only imitate the linter; of 60 judged disagreements, 50 were model errors and 1 was a linter miss |
| Anomaly scoring of workflows | not shipped | it measured size and rare words, not misconfiguration |
| Repo-norm drift (flag a workflow that differs from its own folder, planned PC030) | not shipped | volume was fine (7.3% of workflows) but a blind review found only 29% of flags were accidental against a 65% bar, and near-miss controls were accidental more often (46%); the causes (SHA against tag, pinned against latest, files that push) are rule design, not a model gap. Round 2 (A1 and A4 only, rule fixed, unreviewed half) met the pooled bar at 93.8% accidental, but controls were 100% accidental, A1 had 19 flags against a minimum of 20, one reviewer labelled everything, and some labels deviated from the rubric; A4 shipped instead as an opt-in plain rule, PC030 (off by default, no precision gate; 31% of corpus files would be flagged) |
| Job duration from the config | not shipped | ranks jobs well (Spearman 0.65) but half are off by more than 2x |
| Rank findings by how often they get fixed | not shipped | AUC 0.696 against 0.695 for plain severity order |
| Bigger network | not planned | gradient-boosted trees already score slightly higher than the network alone (F1 0.97 against 0.95), so more capacity is not what is missing |

Also ruled out: a language model inside the linter. PipeChecker runs offline, in milliseconds, with no network, and its findings must be reproducible.

The graph study did find one place where structure helps: a rule about artifacts downloaded without an upstream upload went from F1 0.36 to 0.83 once the model could see the `needs:` edges. That is the pattern to look for: relational or semantic questions a regex cannot express.

## Constraint on how models run

Inference stays pure Rust with no ML crates, the way PC006 does it (a network, and since M2 a tree forest, `src/auditors/trees.rs`): train in Python, export JSON weights, run a hand-written forward pass, and pin Rust to Python with golden vectors. That keeps the 5.6 MB binary, a clean `cargo deny`, and builds on all five release targets. It limits models to small networks, linear models and tree ensembles, which is what the evidence supports anyway.

## Stages

| # | Stage | Why try it | Gate (what it must beat) | Status |
|---|---|---|---|---|
| M0 | **Show the score.** Add `ml_score` to every finding the model decided, in JSON and SARIF | the score is currently buried in the message text, so CI consumers cannot filter by it | none: it is plumbing | done |
| M1 | **PC006 on GitLab and CircleCI input.** Measure the flag rate on real GitLab/CircleCI values | the model was trained on GitHub Actions only, and nothing had measured it on GitLab `variables:` or CircleCI `environment:` values | first: flag rate within 3x of GitHub's (the network alone then: 10 of 5,707, about 1.75 per 1,000). Redefined in M1b below as an absolute budget of 2 reviewed false alarms per 1,000 values | first measurement (network only, 900 + 900 files) inconclusive: GitLab 33 of 3,825 (4.9x), CircleCI 4 of 1,253. **After the forest (M2) and exact filters (M1b), on 2,000 GitLab and 2,064 CircleCI files: GitLab 14 flags in 8,067 values (1.0x, 0.4 to 2.5: pass), 5 reviewed false alarms (0.6 per 1,000, up to 1.5: pass); CircleCI 3 flags in 3,552 (0.5x, 0.1 to 1.9: pass), 0 false alarms (up to 1.0: pass).** No retrain was needed. [Details](../ml/README.md) |
| M2 | **Tree plus network ensemble** for PC006 | trees already score higher than the network | beats the network alone on held-out F1 and unseen-provider recall by more than the network's own seed spread, without raising real-value alarms; if not, document and stop | **shipped**. 15 seeds, model alone: F1 0.965 against 0.949 (network seed SD 0.012), unseen-provider recall +0.037 (better in 14 of 15 seeds), real held-out values flagged 9.3 against 10.5 of 5,707. Under the shipped policy at the same thresholds: F1 0.958 against 0.943, look-alike alarms 18 against 35 per 1,000. Strict 2x-spread bar on F1 not met (one network seed is an outlier). [Details](../ml/README.md) |
| M3 | **Least-privilege `permissions:` suggester** for PC014 | PC014 is the most-fixed finding (18% fix rate), and it only said "add permissions"; labels are the hand-written blocks in the corpus | beat a hand-written action-to-permission table on exact-set match by 0.05 without giving too little more often; if the table wins, ship the table and say it is not ML | measured: **gate failed** (learned 0.483 against the table's 0.449, 95% interval of the gain 0.011 to 0.056). **The table ships**, PC014 now names the scopes a job needs at least. [Details](../ml/README.md) |
| M4 | **Script-risk model** for `run:` content | no rule read script text before PC029 | the gate written below, before the data was looked at | **gate failed for a model; the exact rule PC029 ships.** Mined 1,500 public fix commits (548 touched workflows): 2,536 labelled expressions, 1,054 positives from 212 repositories, so the data minimums were met. PC029 recalls only 10% of what fix authors move to `env:`; a context list built on training repositories reaches F1 0.69 against 0.24 on test repositories, but flags 11% of corpus workflows (PC029: 0.06%), the logistic model 17%, so both fail the alarm clause (a degenerate clause, see ml/README.md); authors keep about half of those values in scripts too, and the logistic model does not beat the list. A narrower post-hoc list (+0.09 F1, 2% of workflows, contexts that need push or write access) ships in PC029 at Info level, by the maintainer's decision. [Details](../ml/README.md) |
| G | **Graph model** with Rust inference | structure of `needs:` as a relational signal | adding graph features to per-job features cuts held-out error of real workflow wall-clock time by at least 5%, interval excluding zero (fixed before running) | **gate failed, stopped**: 0.2% (95% -0.9% to +1.3%) on 1,444 workflows in 186 repositories. No graph network was built. [Details](../ml/README.md) |
| M5 | **Per-team head** (a shift per exact key name) fitted from verdicts in `~/.pipechecker/feedback.jsonl` | org-specific false positives | a loader with dimension and hash checks, opt-in, never overwriting the shipped weights; refuses to write unless it beats the shipped detector on held-out folds of the team's own labels and leaves the 35 built-in test decisions alone | **built, opt-in, checked on simulated users only**: `pipechecker train-feedback`, `ml_user_weights:` in the config. Simulated team: 40 of 48 held-out false alarms removed, other keys untouched, noisy or detector-agreeing verdicts refused (`examples/head_sim.rs`); no real person has used it. [Details](ML_SECRET_DETECTOR.md#your-own-labels) |
| A | **Attack and defend** PC006: disguise known credentials, then defend | nothing had measured what an encoded or wrapped value gets past | retrain must beat a plain unwrapping rule by 2 points of catch rate, else the rule ships if it adds no false alarms over budget | **the rule shipped (0.6.8)**: 0% to 76.5% caught on the worst disguises; retraining caught 0% and lost unseen-provider recall; evolving attacks no better than random |
| C | **Character network** as a third voter for PC006 | reads character order, which hashed pieces lose | 5 seeds: mean unseen-provider recall gain of 1.0 point or more and no seed below the baseline, without more real-value alarms | **gate failed, not shipped**: gain 0.09 points, two seeds below |
| U | **Unsure band** (split conformal) for PC006 | a score near the bar says nothing about how often it is wrong | each class covered at least 93% on test, at most 2% of real values marked, band holds more mistakes than a fixed margin of the same size | **shipped (0.6.8)**: 94.8% and 95.4%, 0.04% of real values; 107 mistakes against 106, so the gain is the stated coverage, not a better list |

Notes on the gates:

- **M1 follow-up.** Done: more data (900 files each), a hand review of all 37 flags, and the fingerprint gap in the exact filters fixed (GitHub numbers and weights unchanged). Not done: a retrain, because the gate is inconclusive rather than failed and half the GitLab flags come from one file. If it is wanted later, the real GitHub values carry a repository, so a split by repository is possible, and the candidate goes beside the shipped weights.
- **M1.** The comparison number is the real-value flag rate on GitHub values the model never trained on (10 flagged of 5,707 in the validation and test splits, by the network alone as it was then). Not the train split, which the model learned from and flags none of, and not the false alarms per 1,000 look-alikes in the README, which is measured on generated look-alikes. GitLab and CircleCI files found through GitHub search are mostly mirrors and small projects, so the sample is biased, and the result says so.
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

## M1b: closing the GitLab CI and CircleCI gap (done, no retrain needed)

M1 measured PC006 on 900 GitLab CI and 900 CircleCI files and called it inconclusive (GitLab 4.9x the GitHub flag rate, interval 2.4 to 11.2, against a 3x gate; CircleCI 1.8x). Reading the numbers again, the problem was smaller and different from "the model does not transfer":

- The comparison mixed true and false alarms. Of the 33 GitLab flags, 8 were credential-shaped (database passwords, a UUID token, a Telegram-style bot token): hardcoded credentials, which is what the rule is for. The 25 false alarms included 16 from one file (14 log-name regexes like `[apt_mark]`).
- The test was underpowered: 4 CircleCI flags cannot show anything, and one repository could dominate GitLab.

The plan was, in order of cost, each step gated on hand-reviewed **false alarms per 1,000 values**, with an absolute budget of 2 per 1,000 fixed before the measurement was repeated: (1) measure the right thing; (2) exact filters for what the review found; (3) retrain with the new values as negatives; (4) provider tokens as inputs, only as a last resort.

What happened:

1. **Measured** (`ml/secrets/crossprovider.py` now reports reviewed false alarms with an exact interval against the budget). Already with the network-plus-forest model of M2, GitLab dropped from 33 flags to 11 (the forest rejects most of what the network flagged), CircleCI from 4 to 2.
2. **Exact filter** `descriptive` in `exact_skip_reason`: a key that names a branch, repository, licence, algorithm, platform or architecture (and no secret word such as `key`, `token`, `password`) holding a value that is a name (short chunks joined by `-_/.:`) is not a credential. It removed an algorithm name, a repository name, a licence id and a branch name, and cost nothing on GitHub (held-out F1, precision and recall unchanged, real held-out flags 9 before and after, unseen-provider recall 0.933 against 0.934). A first version keyed on the key name alone also skipped provider tokens that the synthetic training data pairs with arbitrary key names; the value check fixed that.
3. **No retrain**: the budget is met, so steps 3 and 4 were not taken.

Result: GitLab 7 flags in 3,825 values, 5 credential-shaped and **2 false alarms (0.5 per 1,000, 95% up to 1.9): pass**. CircleCI 2 flags in 1,253, both credential-shaped, **0 false alarms (95% up to 2.9): inconclusive** only because 1,253 values cannot rule out 2 per 1,000. The rate-ratio gate of M1 stays inconclusive for both providers (GitLab 1.0x, interval 0.3 to 3.0). **The larger crawl (done).** 1,100 more GitLab and 1,164 more CircleCI files, found with 80 more search words (`ml/scrape_other.py`); `original_files.txt` keeps the first 900 + 900 apart. On the new files alone the first-round filters gave GitLab 16 flags with 12 false alarms (2.8 per 1,000: over the budget) and CircleCI 4 with 3: build-target regexes anchored with `^`, a project UUID, a placeholder JWT public key, a publishable key, an Ethereum address, a Windows path, a plain download link, one project mirrored in two repositories. Second-round exact filters for those kinds (`pattern`, `public`, and `uuid`, `address`, `public` and `publishable` key names) leave GitLab 7 flags with 3 false alarms and CircleCI 1 with 0; every credential-shaped flag stayed, and the original files' counts did not change. Combined: GitLab 5 reviewed false alarms in 8,067 values (0.6 per 1,000, interval 0.2 to 1.5), CircleCI 0 in 3,552 (up to 1.0): **both pass**, and the M1 rate-ratio gate passes too (GitLab 1.0x, 0.4 to 2.5; CircleCI 0.5x, 0.1 to 1.9). The second-round filters were designed on the new files, so the combined figure is not an independent estimate: a third sample would probably show new kinds of false alarm.

## Classifying failure causes from build logs (0.7.0)

The linear classifier led on 256 held-out GitHub Actions logs with 0.438 macro-F1. The keyword table scored
0.345, the CodeBERT teacher scored 0.378, and the distilled student scored 0.420. The teacher and student missed
their shipping thresholds. The learned line scorer also missed its threshold, so the command uses the last lines
that look like errors. The labels were AI-generated and the AI-to-AI audit reached κ 0.777.
[Experiment and limitations](../ml/README.md#what-should-classify-build-failures-in-pipechecker-why)

The command that ships is more than that linear model. It reads the first failed step of a GitHub Actions log, applies
rules for specific error messages, and hands everything else to a second learned model: an L2-regularised linear
(softmax) classifier over the failed step's text, its command and job phase, which rule answered and from what kind of
evidence, and the first model's scores. Four rounds of this were benchmarked, each on 120 failed jobs from public repositories no
earlier round used. The first scored 45.0% and the third 55.8%, both below their gates. The fourth, with the learned
model, answered 88 correctly (73.3%) against 79 (65.8%) for the previous hybrid on the same jobs, and met its gate of
84 (70%); an unsure answer counts as wrong. The labels are AI-assigned and checked against the source logs by AI,
human agreement is unmeasured, and each earlier benchmark became development data for the next round. Read the figure
as an estimate on jobs the final design never saw, not as a general accuracy.
[Fourth benchmark](../ml/results/why_hybrid_fourth.txt)

## What this does not promise

More learned features does not mean a better linter. Rules that are exact (a cycle in `needs:`, a missing key) stay exact. A stage that loses to its baseline is dropped, and the repo keeps the write-up.
