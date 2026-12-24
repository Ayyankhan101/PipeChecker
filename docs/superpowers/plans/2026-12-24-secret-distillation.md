# Distil a fine-tuned teacher into the secret detector (PC006)

Date: 2026-12-24. Status: **gate frozen by the commit that adds this file.** Later commits may add the
recorded hashes and results, and may not change a rule.

## Why

The request: a big model teaches the small model that decides whether a CI/CD value is a secret, and both
get better. Today PC006 is a small hashed-feature network plus a LightGBM forest, with no teacher. This
adds a teacher, retrains the network, and keeps the result only if it beats the shipped detector on data
that no model has seen. The `pipechecker why` teacher and student are a different experiment and are not
touched.

## What gets built

- **Teacher:** `answerdotai/ModernBERT-base` (Apache-2.0), fine-tuned to answer "secret or not" from the
  key, `env`/`with`, and the value cut to 128 characters. Its scores are practice grades for training. No
  big model runs in the tool.
- **Student:** the shipped network's shape and features (1,806 inputs, 64 hidden, 1 output), so no Rust
  change. It reads the key's words, the whole key, `env`/`with` and the value.
  Loss: `a * BCE(label) + (1 - a) * T^2 * BCE(student/T, teacher/T)`.
- **Forest:** unchanged. The verdict stays the mean of the network's and the forest's logits.

Three arms, same trial budget:

| Arm | Teacher | Transfer set |
|---|---|---|
| Alone | none (`a = 1`) | not used (it has no labels) |
| Self | the shipped detector | yes |
| Big | ModernBERT | yes |

"Self" is the control that separates "a big model helped" from "more practice strings helped".

## Data

Training is the `train` split of `ml/data/secrets/dataset.jsonl`, unchanged. Development, already read by
earlier work: `val`, `test`, `test_unseen`.

### Teacher

Two teachers, cross-fitted: folds by `md5(value) % 2`. A training value's grade comes from the teacher
that did not train on it. Transfer and development strings get the mean of the two. Each fold trains on its
positives, its generated look-alikes and 6,000 of its real values (loss weight 3.0 for real values).
ModernBERT: at most 160 tokens, batch 8 with 2 accumulation steps, AdamW, linear warm-up and decay, 2
epochs, best half-epoch on development kept. Learning rate 2e-5 or 5e-5, chosen on fold 0.

### Transfer set (50,000 unlabelled strings, seed 11)

Built mechanically from training rows only. No prefix or format is typed by hand.

| Count | How |
|---|---|
| 16,000 | first 3-12 characters of one positive + the tail of another positive |
| 10,000 | first 0-12 characters of a positive + 12-80 random characters (hex, lower-case and digits, alphanumeric or base64url) |
| 4,000 | a positive with each `_ - . :` in its first 20 characters replaced by another of `_ - .` |
| 6,000 | a positive cut short, to 6 characters or more |
| 8,000 | first 3-12 characters of a positive + a whole training negative |
| 6,000 | first part of a negative + the tail of another negative |

Key and `env`/`with` come from the row that supplied the start of the string, so a positive's prefix only
ever sits under a key that training positives use. Values are cut to 128 characters. A string equal to a
training value is redrawn.

## Development go/no-go for the big teacher

The teacher alone, on the threshold rule below, must reach `test_unseen` recall at least 0.02 above the
shipped detector, with more held-out providers improved than worsened. If it does not, the Big arm is not
run, the result is reported, and the user is asked before any more work on it. The other two arms still run.

## Threshold rule (every model, the shipped one included)

On `val`, with the real exact filters and key-name rule: `confirm` and `sure` from 0.01 to 0.99 in steps of
0.01, `sure >= confirm`. Keep pairs with no more flags than the shipped detector at 0.2 / 0.5 on real
values and on look-alikes. Take the highest recall. Ties: fewer flags, then larger `sure`, then larger
`confirm`. The shipped detector is also reported at 0.2 / 0.5.

## Search (development data only)

24 configurations per arm. The 24 common settings are drawn once and shared by all arms; one of them is the
shipped recipe.

- Common: start from scratch or from the shipped weights; learning rate log-uniform 1e-4 to 1e-2; weight
  decay 0, 1e-4 or 1e-3; dropout 0, 0.1 or 0.3; epochs 10, 20 or 40 (best validation average precision
  kept); hard-negative weight in the second round 1, 6 or 12. Fixed: batch 512, real values weight 3.0,
  64 hidden.
- Self and Big only: `a` 0.3, 0.6 or 0.9; `T` 1, 2 or 4; loss weight of transfer rows 0.3 or 1.0.

Selection score: `test_unseen` recall at the threshold rule, with the forest; ties go to higher `val`
recall. The best configuration of each arm is refit with seeds 0-9 (the same seeds in every arm). The seed
with the best development score is that arm's candidate. **The SHA-256 of each candidate is recorded below
before F is scored.** Nothing is chosen after that.

## Fresh test set F

Built by `ml/secrets/fresh_test.py`, scored once, its hash recorded below. Every value is random, built to a
format.

| Part | What |
|---|---|
| F-unseen | 30 prefixed provider formats that share no literal prefix with any training, development or gitleaks value (32 each), and 10 keyword-style formats: a bare random body under a provider-named key (20 each) |
| F-seen | 500 values from training formats, new random seed |
| F-look, new kinds | 26 kinds of non-secret that training never generated (ARNs, regions, public keys, client ids and so on) |
| F-look, known kinds | 3,000 from `hardneg()` with a new seed |
| F-real | every value the Secret check reads in the 2,000 GitLab and 2,064 CircleCI files (never used to train; used earlier to design exact filters) |

No F value may appear anywhere in `dataset.jsonl`.

The shipped detector flags 21 distinct values in F-real. Read by shape, 10 hold a literal credential and 11
do not (variable references in database URLs, build and board names, a JDK name). The 10 are listed in
`ml/data/other/f_real_must_keep.json`, which stays out of git because it points at credentials in public
repositories. SHA-256 `16f69e06af081569c106e089bbd2b5c915da8e86520c80b2fc2a9ecb578fa274`.

## Ship bar

A candidate replaces the shipped weights only if, on F, with the forest, against the shipped detector at the
threshold rule:

1. F-unseen misses are cut by at least a third, and more of the 40 formats improve than get worse;
2. F-seen recall is no more than 0.01 lower;
3. F-look: no more flags on the new kinds, and at most 5 more on the known kinds;
4. F-real: all 10 listed credentials are still flagged, and no more than 11 flags are not credentials. New
   flags are read by hand with the model's name hidden.

## Credit

Measured on F-unseen recall over the 10 paired seeds, every seed reported, with a 95% interval from
resampling formats.

- **The big model helped** if Big minus Self has a mean above the larger of 0.01 and Alone's seed standard
  deviation, and Big wins in at least 7 of 10 seeds.
- **Distillation helped** if Self or Big passes the same test against Alone.

## Outcomes

| Result | Action |
|---|---|
| The Big candidate passes the ship bar and the big model is credited | ship it |
| Some candidate passes the ship bar without that credit | the user decides; the report says what produced the gain |
| No candidate passes | nothing changes |

Also reported: the teacher alone and each student alone (no forest) on F.

## If something ships

Write the network to `src/ml/secret_model.json`. Write `confirm`, `sure` and `threshold` to
`src/ml/secret_trees.json`, where the Rust code reads them, and rerun `conformal.py` for the unsure band.
Regenerate golden vectors with `export_golden.py`. Add a CHANGELOG line: new weights change `base_hash`, so
a team's saved head (`ml_user_weights`) must be trained again. Run `cargo test` and the dashboard tests,
and update `ml/README.md` and `docs/ML_SECRET_DETECTOR.md`. Local commits on `develop` only; no push or
pull request without the user's yes. If nothing ships, record the result in `ml/README.md`.

## Limits

- The same AI writes F, the transfer recipe and the training code. The F generator was written before the
  transfer recipe was fixed; the recipe is mechanical, so it cannot add a format from F.
- Recall on generated formats is not the share of real leaks caught.
- ModernBERT's pretraining very likely saw many vendors' prefixes, so a gain may not hold for formats newer
  than its training data.

## Recorded hashes

- F (`ml/data/secrets/fresh_test.jsonl`): 1,160 unseen-format secrets, 500 seen-format, 4,012 non-secrets
  (3,000 known kinds, 1,012 new). SHA-256 `22cf16cce5757e90dac73ce8390d7d5b12303ca14de37384ae6577d4456d1685`.
  Scored once, after the candidates below were recorded.
- Transfer set (`ml/data/secrets/transfer.jsonl`): 50,000 rows, SHA-256
  `2ff73e460886dc377b7fd56748034bb59b0a9993fd31e652f15c761fe0bfd4de`, built before any teacher had scored anything.
- Teachers: `f0-lr2e-05-e2-s0` and `f1-lr2e-05-e2-s0`. Learning rate 2e-5 was chosen on fold 0 (development score
  0.9958, against 0.9955 at 5e-5).
- Development go/no-go for Big: **FAIL** (`ml/results/secret_distill_teacher.json`). The teacher catches 0.9337 of
  held-out providers' secrets against the shipped detector's 0.9307 (needed: 0.02 more), with 6 providers better and
  8 worse. So the Big arm is not run, and more work on it needs the user's yes.
- Candidates, recorded before anything had scored F (all ten seeds of each arm are in
  `ml/results/secret_distill_seeds_<arm>.json`):
  - alone: seed 3, SHA-256 `1884ae48103eb47cab41739bd343bbe7323deb7f37faec97f879af04a3f78d80`
  - self: seed 0, SHA-256 `69f4a04fe5b68fa09f7af55c2c1bcbb742f8c153eef112373635d8eca7a9e345`
- Outcome: no candidate passed the ship bar and distillation was not credited, so nothing changes. Numbers: `ml/README.md`
  and `ml/results/secret_distill.json`.
- Departure from the rules above, found by the final review: teacher rows of 160 tokens were trained in micro-batches
  of 4 (not 8), with the same 2 accumulation steps.
