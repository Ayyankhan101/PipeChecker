# Learned secret detector (PC006)

PipeChecker's hardcoded-secret rule (PC006) combines exact rules with a small neural network and a forest of decision trees.

## What runs

1. **Exact rules** (`clearly_not_secret`) skip values that cannot be credentials: empty, `${{ ... }}` references,
   booleans and null words, numbers, versions (`v1.2.3-rc1`), relative paths, text with whitespace or a leading dash
   (command-line flags, globs, regexes, config snippets; PEM keys and `Basic`/`Bearer` headers are exempt), database
   addresses whose password is only a variable (`mysql://app:$DB_PASSWORD@db/app`; a literal password, a long token as
   the username, a literal secret parameter or a second address in the same value is still judged), and git or checksum
   hashes under keys that name a hash (`COMMIT`, `SHA256`, `rev`, ...).
2. **Network and forest** (`src/auditors/secret_model.rs`, `src/auditors/trees.rs`) score the remaining `(key, value)`
   pairs from `env:` blocks and `with:` action inputs; the score is the average of their two logits.
3. **Policy:** flag when the original name-based heuristic is suspicious *and* the score is at least `confirm_threshold`
   (0.2), or when the score alone is at least `sure_threshold` (0.5). Both thresholds are stored next to the
   weights (the code reads them from `src/ml/secret_trees.json`). They were kept from the earlier model after the test results were
   seen: the recipe that picks thresholds on validation data gives 0.3 and 0.7 for the shipped models. Messages show
   the score.

   **Key rule** (`is_keyed_secret`, 2026-12-26): a value that is only a UUID, or only 32 or more hex characters, is
   also flagged when its key names a credential (`token`, `secret`, `password`, `api_key`, `private_key`,
   `credential`, `auth`, `pat`) and does not name something else (`id`, `sha`, `ref`, `url`, `name`, `version`, ...).
   The models cannot tell such a value from an identifier, so the key decides. The message then says that the name and
   the shape raised the alarm, and the finding carries no score for ranking. Under any other key the rule says
   nothing. It judges only the value as written (not an ID inside JSON or a URL), and it leaves out placeholders such
   as all zeros.

4. **Inside the value** (`src/auditors/unwrap.rs`, since 0.6.8): a value that raises nothing as written is unwrapped and
   decoded, and each thing found is judged by steps 1 to 3 under the same key: quotes, `Bearer`/`Basic`/`token=`
   prefixes, percent encoding, base64 (standard and URL), hex, the password and query values of a URL, connection
   strings and JSON objects, up to three layers. An alarm found this way says so in its message.

Set `ml_secret_detection: false` in `.pipecheckerrc.yml` to get the original heuristic back (without `with:` inputs
and without looking inside values).

## The network

A multilayer perceptron: 1,792 hashed sparse features plus 14 numbers, 64 ReLU units, one sigmoid output (115,713
weights, 855 KB of JSON embedded in the binary). Features: hashed character 1-3-grams of the value, hashed 2-4-grams
of its shape (upper `A`, lower `a`, digit `0`, punctuation kept), hashed words of the key and the context (`env` or
`with`), and length, entropy and character-class shares. The Rust forward pass is checked against the Python reference
with 35 golden vectors (empty, very long and non-ASCII inputs included).

Train it again, from the repository root:

```
python3 ml/secrets/extract_real.py        # real key/value pairs from scraped workflows
python3 ml/secrets/gitleaks_samples.py    # needs a shallow clone of gitleaks in ml/data/secrets/ext/
python3 ml/secrets/gen_data.py
python3 ml/secrets/train.py               # trains with hard-negative mining, writes weights + golden vectors
cargo build --release --example secret_eval && python3 ml/secrets/evaluate.py   # picks and stores the thresholds
python3 ml/secrets/ensemble.py && python3 ml/secrets/export_forest.py          # the forest
cargo build --release --example secret_eval && python3 ml/secrets/evaluate_ensemble.py  # measures what ships
```

## The forest (added in stage M2)

A second model, a 200-tree gradient-boosted forest (LightGBM, depth 6), reads the same 1,806 inputs. The verdict is the average of the two logits: `sigmoid((network logit + forest logit) / 2)`. The forest is exported to `src/ml/secret_trees.json` (flat arrays, 315 KB) and evaluated by `src/auditors/trees.rs`; the policy thresholds (0.2 / 0.5) are stored beside it. The dashboard's trace shows the network's neurons as before, plus the forest's starting value and the five inputs that moved it most (path attribution: each split gets the change in node value). Evidence and caveats are in `ml/README.md` and `docs/ML_ROADMAP.md`. The results, attack and unsure-band sections below describe the shipped detector (network and forest). The simpler-models, five-seeds and GitLab/CircleCI sections describe the network alone and say so.

## Training data, honestly

- **Negatives (about 49,000):** every `(key, value)` pair from 3,300 public workflows (31,667 values, split by
  repository), plus generated look-alikes: commit SHAs, digests, UUIDs, versions, URLs, paths, placeholders, default
  test passwords, JSON lists, JVM options, regexes, sizes, author strings and identifier-shaped values (client IDs,
  GraphQL node IDs, numeric app IDs).
- **Hard-negative mining:** after a first training, negatives scored 0.1 or higher (1,632 of 42,725 training negatives)
  count six times in a second training. Mined from training data only.
- **Positives (about 10,000 for training):** **generated, not leaked.** About 30 hand-written credential layouts plus
  samples drawn from **214 community-written credential regexes of [gitleaks](https://github.com/gitleaks/gitleaks)
  (MIT licence)**, covering 125 providers. Each sample is re-checked against its source regex. Rules that are only a
  bare character class (83 of them) are placed solely under provider-named or credential-named keys, never under
  arbitrary keys, because without that context they look like any random identifier. Real leaked credentials were
  deliberately not collected.
- **Held-out providers:** 31 whole providers (every rule and hand-written format of a provider together) are removed
  from training and used only to test recall on credential formats the model has never seen.
- **Labelling policy:** positive means it looks like a real credential. References, placeholders, well-known default
  test passwords (`postgres`, `password`), hashes, versions and URLs are negative.

## Measured results

All numbers below use the same held-out test data for the previous model and the shipped one (network and forest), and
the real Rust code for the heuristic and the exact rules (`examples/secret_eval.rs`). The shipped row is measured with
the whole check, looking inside wrapped values included (`ml/secrets/evaluate_ensemble.py`); the previous model's row
comes from `ml/secrets/evaluate.py`.

| held-out synthetic test | F1 | precision | recall | unseen-provider recall | false alarms per 1,000 generated look-alikes |
|---|---|---|---|---|---|
| original heuristic | 0.63 | 0.50 | 0.85 | 0.85 | 458 |
| heuristic + exact rules | 0.69 | 0.59 | 0.85 | 0.84 | 329 |
| previous model | 0.81 | 0.78 | 0.85 | 0.88 | 137 |
| **network and forest (this version)** | **0.96** | **0.97** | **0.95** | **0.93** | **18** |

Recall on unseen providers is 0.95 for structured formats (a fixed prefix or layout) and 0.83 for keyword-style formats
(a bare character class), against 0.63 for the previous model.

Real workflow values, split by repository so that held-out repositories give an unbiased count:

| real values flagged | held-out test repos (2,875) | all repos (31,667) |
|---|---|---|
| original heuristic | 109 | 1,349 |
| heuristic + exact rules | 59 | 690 |
| previous model | 1 | 6 |
| network and forest | 4 | 9 |

Each of the 9 values flagged was judged by hand, again for this version, from its key name, masked preview and length.
The verdicts match the earlier ones: all 9 are among the network's 10 flags, and the tenth, a PHP ini setting, was a
false alarm that the forest removes. Of the 9: 6 are
credential-looking values (two MinIO KMS test keys, one base64 secret that the original heuristic misses, and three
Rails encryption keys used by a CI job; all are test-only keys but look exactly like real ones), 1 is a false alarm
(a regex) and 2 are unclear. The previous model flagged 6, of which 3 were credential-looking
and 2 were false alarms. Of 40 held-out-repository values that the original heuristic flagged and the network's policy drops
(the forest adds no flag to them), none was a credential (one is a CI test database URL with the default password), and none of 17 unflagged values
under secret-sounding keys was a credential.

**The key rule and these numbers (2026-12-26).** The tables above measure the models' policy and predate the key
rule and one bug fix (a long key that starts like a version is no longer skipped). With both, the whole detector on
the same test split catches more (recall 0.950 to 0.975; held-out providers 0.932 to 0.951) and no real value in that
split changes (4 flagged, as before). Against the original labels its precision falls from 0.967 to 0.914 (F1 0.958 to 0.943): the
generator put 125 commit hashes and run IDs under credential names such as `API_TOKEN` and labelled them harmless, and
the rule flags them. Real files do not look like that: of 86 bare UUID and hex values in real GitHub, GitLab and
CircleCI files, 4 are under credential names and all 4 are tokens. The rule was written after reading those files,
so it was then run on 4,224 CI files from repositories in none of the earlier sets, under rules fixed beforehand: it
adds 20 alarms and changes nothing else. A separate AI reader, shown masked values only, labelled 17 of them
credentials, 3 test or example values in a credential's place and none "not a credential". 13 of the 20 are
`CODECOV_TOKEN` and 3 are `SONAR_TOKEN`; 19 come from files found by searching for credential names; none is in a
GitHub Actions file. The comparison and its limits are in [`ml/README.md`](../ml/README.md).

## Attacking it: disguised values (0.6.8)

`ml/secrets/attacker.py` hides known credentials the ways listed above (up to three wraps) and searches for the
combinations the detector misses; the 20 worst found against 100 training secrets are then applied to 200 secrets of
providers it never trained on (`ml/secrets/harden.py`, five seeds, numbers in `ml/results/attack_defend.json`).

| On the worst disguises | caught | test F1 | unseen-provider recall | real held-out values flagged |
|---|---|---|---|---|
| 0.6.7 | 0% | 0.958 | 0.932 | 9 of 5,707 |
| Network and forest retrained on disguised values | 0% | 0.953 | 0.903 | 8 |
| Unwrapping rule (shipped in 0.6.8) | 76.5% (71% to 80% by seed) | 0.958 | 0.932 | 9 |

- The values it did not catch in 0.6.7 were not judged wrongly by the models: the exact rules skipped the wrapper (text
  with spaces, for example) before a model saw it. That is why retraining did nothing and reading inside does.
- The rule and the attacker were written by the same person against the same list of wrappings, so 76.5% flatters it.
  A wrapping that is not on the list (split in two, reversed, compressed, encrypted, more than three layers) still gets
  through.
- The attacker evolves its disguises, but it did no better than random search (better in 0 of 5 seeds): the space of
  wrappings is small enough to sample.
- On the GitLab CI and CircleCI files the rule added no flag (14 and 3 flags, 5 and 0 reviewed false alarms, as before).

A second idea, a small character convolution network as a third voter, was tried and **not shipped**
(`ml/secrets/charcnn.py`, `ml/results/char_model.json`): the bar was at least one point of unseen-provider recall on
average over five seeds and no seed below the baseline; it gained 0.09 points and two seeds fell below.

## When it is unsure (0.6.8)

`ml/secrets/conformal.py` picks two scores by split conformal prediction on half of the validation data, so that on data
like it at least 95% of secrets score at or above the lower one (0.048) and at least 95% of harmless values at or below
the upper one (0.320). A score between them is marked unsure in the terminal's `x` view, the dashboard and the live page.
On the test split the coverage was 94.8% for secrets and 95.4% for harmless values, and 0.04% of real held-out values
fall inside. The mark does not change any alarm.

What it buys is a stated coverage, not a shorter review list: at the same list size (338 test values) the band holds 107
of the 165 mistakes, and simply taking the values nearest the alarm bar holds 106. The coverage is not promised for
credential formats or projects unlike the calibration data.

## Why a neural network? Simpler models on the same data

`python3 ml/secrets/baselines.py` trains other models on the same rows, features, sample weights, hard-negative mining
and validation-chosen threshold as `train.py`, and scores them with the same test definitions (results in
`ml/results/secret_baselines.json`). These numbers score each **model alone** at its own threshold, so they are not
comparable with the policy tables above, which add the name heuristic and the 0.2 and 0.5 thresholds.

| held-out synthetic test | F1 | precision | recall | unseen-format recall | false alarms per 1,000 real values | per 1,000 look-alikes |
|---|---|---|---|---|---|---|
| entropy only (random-looking means secret) | 0.62 | 0.64 | 0.61 | 0.54 | 142.6 | 83.7 |
| logistic regression (a linear model) | 0.94 | 0.96 | 0.92 | 0.82 | 3.8 | 21.7 |
| gradient-boosted trees | 0.97 | 0.98 | 0.96 | 0.88 | 1.4 | 8.8 |
| **neural network (the shipped half)** | 0.95 | 0.98 | 0.93 | 0.89 | 2.4 | 11.3 |

What this does and does not show:

- A rule on one number (entropy) is far worse, so a learned model of some kind is justified.
- The linear model is close on F1 but has about twice the false alarms on look-alikes and misses more credential
  formats it has never seen (0.82 against 0.89). The gain from the hidden layer is real, but it is a gain from using a
  non-linear model.
- **Gradient-boosted trees match or beat the network on this data** (F1 0.97 against 0.95). The network was not shown
  to be better than every alternative, which led to the forest that now votes beside it. It is the concept this project studies, its forward pass is a short dependency-free
  Rust function checked against Python with golden vectors, and its weights ship as one small JSON file.
- One run, one seed, trees with near-default settings and no confidence intervals, so a gap of a point or two is not
  evidence of a winner. (The network itself has since been trained five times; see the next section. The other models
  are still single runs.)
- Key only (the old rule's information): F1 0.55 with 382 false alarms per 1,000 look-alikes. Value only: F1 0.95. The
  value carries most of the signal.

## How stable is the network? The same recipe, five times

These figures are the network alone, without the forest. `python3 ml/secrets/seeds.py` trains its recipe (including the hard-negative pass) five times with different
seeds, on the same data, with the threshold again chosen on validation, and scores it with the same definitions as the
baselines (results in `ml/results/secret_seeds.json`, shown in the dashboard's Evidence panel). The first run uses the
seeds `train.py` uses and reproduces the shipped network's row exactly (F1 0.953, difference +0.000). Like the baselines,
these are the **network alone at its own threshold**, not the shipped policy, so they are not comparable with the policy
tables.

| | mean over 5 runs, plus or minus the standard deviation | range | 95% interval from resampling the test rows |
|---|---|---|---|
| F1 | 0.954 ± 0.002 | 0.952 to 0.957 | 0.948 to 0.960 |
| precision | 0.973 ± 0.007 | 0.960 to 0.978 | |
| recall | 0.936 ± 0.006 | 0.930 to 0.944 | |
| unseen-format recall | 0.884 ± 0.020 | 0.853 to 0.907 | 0.875 to 0.892 |
| false alarms per 1,000 real values | 2.1 ± 0.5 | 1.4 to 2.4 | 0.8 to 3.8 |

- F1 barely moves between runs, and the shipped network ranks 4th of 5, so it is not a lucky draw (it is slightly below
  the average).
- Recall on formats never seen in training is the least stable number: 0.853 to 0.907 across runs. Quote "about 0.88,
  give or take 0.02", not a single figure.
- Calibration (does a score of 0.7 mean about 7 in 10?): the average calibration error is 0.016 on this test mix.
  Scores around 0.4 to 0.6 were a little over-confident (fewer of those values were really credentials than the score
  said). Real negatives count three times and mined hard negatives six times in training, and the test set mixes
  generated and real rows, so the chart describes this test mix, not real-world prevalence.
- Two different uncertainties are shown and should not be merged: the range across runs is the model's own variation,
  and the interval comes from resampling the test rows. The dataset has no repository field, so the resampling is by
  row, not by repository, and the interval for the real-negative false-alarm rate is narrower than it should be.

## Does it carry over to GitLab CI and CircleCI?

The network was trained on GitHub Actions workflows only. Measured, before the forest was added, on 900 public GitLab CI and 900 CircleCI files
(`ml/secrets/crossprovider.py`, details in [`ml/README.md`](../ml/README.md)), against the 1.75 flagged per 1,000 real
GitHub values it never trained on: GitLab 33 of 3,825 distinct values (8.6 per 1,000, 4.9 times as often, 95% interval
2.4 to 11.2), CircleCI 4 of 1,253 (1.8 times, 0.4 to 6.3). Against the planned "within 3x" gate both are
**inconclusive**; GitLab is clearly noisier than GitHub but the data cannot say by how much. Half of the GitLab flags
(16 of 33) come from one file; without it the ratio is 2.9 (1.2 to 7.0). By hand, 8 of the 33 GitLab flags are
credential-shaped (dummy passwords and database URLs, one token that looks real); the rest are identifiers, regexes and
names. The review found that key fingerprints (including SSH ones with colons) were not skipped; that is fixed, and
the GitHub numbers and the weights did not change. The model was not retrained. The sample is found through GitHub and
has no labelled positives. With the forest and one more exact filter, the same files give 7 GitLab flags (2 false
alarms) and 2 CircleCI flags (none false) ([`ml/README.md`](../ml/README.md)).

## Your own labels

The dashboard's Secret check tab has **Real secret** and **Not a secret** buttons for every value. Values whose score is in
the unsure band (see [When it is unsure](#when-it-is-unsure-068)) carry an "unsure: your call" tag; `/unsure` in the terminal lists them nearest first and `/labels` shows what has been saved.

Each verdict is one JSON line in `~/.pipechecker/feedback.jsonl` (mode 600). The line holds the model's input features
(the hashed sparse entries and the 14 numbers), the key name, place, job, file path, the brain's score and flags, and
the featurizer version and sizes, so a later change to the features cannot be mixed in silently. It does **not** hold
the value: the page never sends it, the server re-reads the file and finds the value by file, job, key, place and
which occurrence it is, and refuses the label if the masked preview or length no longer matches. Features are not
encryption: someone who holds the file could confirm a short, guessable password by guessing it, so keep the file
private and delete it to remove your verdicts.

### Turning verdicts into a team head (`pipechecker train-feedback`)

```
pipechecker train-feedback            # reads ~/.pipechecker/feedback.jsonl, writes .pipechecker/pc006.user.json
```

Then commit that file and name it in `.pipecheckerrc.yml`:

```yaml
ml_user_weights: .pipechecker/pc006.user.json
```

The head is one logit shift for each **exact key name** (case-insensitive) you labelled, added to the ensemble's logit; the network and forest stay frozen. It can learn "values under `DEPLOY_ID` are not secrets here" and it moves nothing else: a first design that shared weight across hashed key words also lowered `DEPLOY_PASSWORD` (0.204 to 0.094, below the alarm bar) and `DEPLOY_TOKEN`, because key words and hash buckets are shared between keys, so it was dropped. Shifts are pulled towards zero (L2); training tries three strengths and keeps the one with the lowest log-loss on held-out folds of your own verdicts, because a strong pull cannot override a detector that is 99% sure. The head must also cut that held-out log-loss by at least 5%, so a team whose verdicts only agree with the detector gets no head. A key you never labelled is never changed. The file is plain JSON, committed with the repository, so teammates and CI get the same findings from the same config; nothing is read from your home folder at scan time.

Training writes nothing unless: there are at least 50 verdicts with 10 of each kind; on 5 held-out folds of your own verdicts the head has lower log-loss and no more errors than the shipped detector; and none of the 35 built-in test values (`tests/data/secret_golden.json`) crosses the 0.2 or 0.5 bar. The file records the feature layout and a hash of the shipped weights. A head that does not match this binary is not applied: you get one warning on stderr and the shipped detector runs. Delete the config line (or the file) to go back. Each run that uses a head prints one line on stderr (`PC006: using team head <path> (N keys, N labels)`), so a suppressed finding is never unexplained. The JSON `ml_score` and the dashboard trace include the head's shift (`trace.user_shift`).

Measured only on simulated teams (`examples/head_sim.rs`, `ml/results/head_simulation.json`, details in `ml/README.md`): a team whose own identifiers look like secrets loses 40 of 48 held-out false alarms with no change to other keys; verdicts clicked at random are refused; verdicts that agree with the detector produce no head. Not measured: how real people click. A few dozen labels can only move the keys they cover.

`python3 ml/secrets/feedback.py` reports how well the shipped detector (network and forest, recomputed from each record's features), and the old rule, agree with your verdicts. For a
fair measurement label values the brain has not seen: files marked "unseen by the brain" in the dashboard, or your own
repositories. The public workflows in `~/PipeChecker-Samples` come from the same 3,302 files whose real values are in
the training data, so agreement measured on most of them is inflated. With at least 50 verdicts and 10 of each kind it
also trains a candidate. Verdicts whose features equal a validation or test row are dropped first (and counted in the
report), because otherwise they would leak those rows into training and flatter the standard test. Half of the
remaining verdicts go into training (counting five times each), the other half stay out, and the candidate is compared
with the same recipe trained without feedback, on those held-out verdicts and on the standard test set. It never
overwrites the shipped weights and does not save the candidate. With a few dozen verdicts this is a measurement, not an
upgrade.

## Why this score

The score is explained by hiding the value four characters at a time, one step along each time, and giving every
character the average drop of the scores of the windows that covered it. The terminal's `x` view draws this as one row
of bars (`▁` to `█`, `·` for no push towards "secret"), and the dashboard and the live page shade the characters of a
typed value. For a value from your files only the positions are shown, never the characters. It covers the first 128
characters. For an alarm found inside a wrapper, the terminal view explains the part inside.

On 200 test cases with a known token planted in harmless text, the strongest character fell inside the token in 84.5%,
against 78.5% for the earlier method (removing fixed pieces) and 59.6% for a random position
(`ml/secrets/explain_eval.py`, `ml/results/explain.json`). It describes what the model does with that input, not why a
person would call the value a secret.

## Limits

- Positives are generated, and public workflows contain very few real secrets, so measured precision on real data
  rests on a handful of values. A model that scores higher on generated credentials is not automatically better on
  real files: a first 32-unit version scored well on generated data but flagged more real values than the previous
  model, which is why the real-value counts above are reported separately.
- `projectToken: chpt_...` (a real token format that the first model missed) is in the training split, so it is not
  counted as a result; the new model still scores it low.
- Plain hex keys and UUIDs are indistinguishable from commit hashes and run IDs without more context, and
  identifier-like values (client IDs, node IDs) can still be flagged. The key rule flags them under credential-named
  keys only. Its word list is the training generator's. Names such as `ACCESS_KEY`, `ENCRYPTION_KEY` or `DB_PASS`
  are not on it (one real Sauce Labs key in the GitLab and CircleCI files is still missed). A credential name that
  contains an excluded word by accident is not covered (`GOOGLE_REFRESH_TOKEN` contains `ref`, `LOGIN_PASSWORD`
  contains `login`, `STAGING_API_KEY` contains `tag`); that is about 15 of 694 secret-sounding real keys. The other
  way round, `auth` and `token` match widely, so a public ID under `OAUTH_CLIENT` or `TOKEN_AUDIENCE` is flagged.
  On generated bare UUID and hex values under other keys the models still raise an alarm for 185 of 600; on real
  files they raised none for 82 such values (64 in GitHub workflows, 18 in GitLab and CircleCI files).
- Of the network's 64 hidden units, 35 are never active on any of 158,826 rows (both datasets and both exams), so
  it works with 29.
- Passphrases containing spaces are skipped by the exact rules.
- A secret split over two values, reversed, compressed or encrypted is not found.
- The `with:` check is new coverage; it only runs when the detector is on.
- Credits: credential formats come from the gitleaks project's community rules (MIT licence, (c) 2019 Zachary Rice).
