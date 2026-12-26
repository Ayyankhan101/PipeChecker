# Key-aware labels for UUID and hex secrets (PC006)

Date: 2026-12-26. Status: **gate frozen by the commit that adds this file.** Later commits may add the
recorded hashes and results, and may not change a rule.

## Why

The request: check that the secret detector is built the right way, and improve it if it is not, by
retraining or by weight-space programming. An audit of the shipped detector (network and forest, 0.2 / 0.5)
found this:

| Check | Result |
|---|---|
| Shipped numbers reproduce at `63d1083` | yes: F1 0.958, recall 0.950, unseen-provider recall 0.932, 9 real held-out flags, no file changed |
| Python and Rust scores agree | yes: largest difference 0.00002 over 300 values |
| Same secret in training and in a test split | none (0 of 8,484 test positives) |
| Same non-secret in training and in a test split | 2,365 of 8,598 test rows repeat a training value (`true`, versions and the like). The false-alarm rates per 1,000 are therefore partly measured on values the model has seen |
| Real credentials labelled "not a secret" in training | 6 of 25,960 (CI test passwords and one known token): not a cause |
| How 0.2 / 0.5 were chosen | the validation recipe picks 0.3 / 0.7; 0.2 / 0.5 was kept after reading the test numbers. `docs/ML_SECRET_DETECTOR.md` says "chosen on validation data", which is wrong |
| Misses on generated data | 250 of 398 misses are a bare UUID or bare hex string (`heroku_uuid` 85% missed, `hex_key` 68%, and held-out formats of the same shape) |
| Misses in real files (first review of unflagged values; earlier reviews read flags only) | of 236 unflagged values under secret-sounding keys in the 4,064 GitLab and CircleCI files, 3 look like live tokens: two 36-character `CODECOV_TOKEN` values (scores 0.15 and 0.13) and one 60-character `COMPOSER_PACKAGIST_TOKEN` (0.18). Two short passwords (`FTP_PASSWORD`, 16 characters, 0.11; `DRUPAL_ADMIN_PASSWORD`, 12 characters, 0.12) are also missed |
| An exact rule that hides a secret | `is_version` accepts any length, so a 176-character `v1.0-<hex>-<hex>` Cloudflare Origin CA key is skipped as a version (40 of 40) |

**Cause of the UUID and hex misses.** `gen_data.py` gives a generated secret and a generated look-alike
the same kind of key: `heroku_uuid` and `hex_key` secrets go under any real key (60% secret-sounding), and
look-alike UUIDs and SHAs go under any real key (40% secret-sounding). A UUID under `GH_TOKEN` is therefore
labelled "secret" in some rows and "not a secret" in more rows, and no input tells them apart. The model
learns that such a value is never a secret. The same noise is in the test splits, so part of the measured
recall loss cannot be learned away.

**What real values say about a key-aware label** (read before this gate was written). In 31,667 real GitHub
values no bare UUID or hex value sits under a secret-sounding key. In the 19,877 values of the GitLab and
CircleCI files, 22 distinct values are a bare UUID or hex string (422 long values could not be matched to
their file and are not counted). Four are under a credential-named key and all four are tokens: three
`CODECOV_TOKEN` UUIDs, two of them upper or mixed case (one is flagged today at 0.25) and the hex
`COMPOSER_PACKAGIST_TOKEN`. The other 18 are fingerprints, a version and ids such as `CC_TEST_REPORTER_ID`;
none is flagged. So real data holds no counter-example, and three values the policy would newly flag.

## The labelling policy being tested

A value is **ambiguous** when it is only a UUID (any case, braces allowed) or only 32 or more hex
characters. For an ambiguous value the key decides:

- under a **credential-named key** (matches `SECRETISH` and not `NONCRED_KEY` in `gen_data.py`): a secret;
- under any other key: not a secret.

Keys that say only `KEY` (`CACHE_KEY`) are not credential-named.

## What gets built

**Dataset v2** = `dataset.jsonl` with the key drawn again for generated ambiguous rows only (own random
stream, seed 13; values, labels, splits and every other row unchanged):

- an ambiguous secret under a key that is not credential-named gets a credential-named key: provider-named
  (`<PROVIDER>_` plus one of `API_KEY`, `TOKEN`, `SECRET`, `ACCESS_TOKEN`, `CLIENT_SECRET`, `PASSWORD`; 70%
  when the provider is known) or a real credential-named key;
- an ambiguous look-alike under a `SECRETISH` key gets a real key that is not `SECRETISH`.

A quarter of the ambiguous secrets are also put in upper case (the same stream), because the policy covers
any case and real tokens use it. Dataset v2 changes rows of `val`, `test` and `test_unseen` too, so any
before-and-after table scores the shipped detector on v2 again.

**The baseline** for every comparison is the shipped weights plus the `is_version` fix below, so that the
bar isolates the change under test.

Arms. The retrains use the shipped recipe (`train.py` network with its hard-negative pass, `ensemble.py`
forest, no setting changed). Thresholds stay 0.2 / 0.5 everywhere:

| Arm | What |
|---|---|
| R | a rule and no new weights: in the Rust check, a value that the exact rules do not skip, that is ambiguous and that sits under a credential-named key is flagged whatever its score. The shipped weights are untouched. This is the control: it meets the policy by construction |
| A | retrain on dataset v2 |
| B | retrain on dataset v2 plus 1,200 generated look-alikes of five kinds that the last exam showed are flagged: publishable keys (`pk_live_`, `pk_test_`), Google OAuth client ids, analytics ids, Kubernetes pod names, braced or upper-case UUIDs (the last under keys that are not `SECRETISH`); seed 17, split 70/15/15 |
| C | weight-space programming: the shipped network with weights edited by hand by the AI, no optimiser and no gradient; forest unchanged |

Arm C may read the shipped weights, `features.py` and dataset v2's `train` and `val` rows, and may score
`val` at most 50 times; each scoring is logged in `ml/results/secret_wsp_log.json`. The hidden layer stays
at 64 units. Time box: 90 minutes of editing.

**Choice between A and B**, on development data only (v2 `val`, and the old exam F, which is now
development data): B if it flags at least 50 fewer of F's new look-alike kinds than A and its `val` recall
is within 0.005 of A's; otherwise A. The winner is "the retrain".

Every candidate is the recipe's own seeds (network 0 then 1, forest 0). **Its SHA-256 is recorded below
before G is scored.** Four more seed pairs from `seeds.py` are trained for the retrain, to show its spread.

## Fresh exam G

Built by `ml/secrets/fresh_test2.py` before dataset v2 exists, its hash recorded below, scored once. Every
value is random, built to a format. No G value may appear in `dataset.jsonl` or in F.

| Part | What |
|---|---|
| G-policy-secret (600) | lower-case UUID 200, upper-case UUID 100, hex of 32, 40 and 64 characters 100 each; half under provider-named keys for 20 provider names that occur in no training, F or gitleaks key, half under real credential-named keys from the held-out test repositories |
| G-policy-plain (600) | the same shapes under real keys from the held-out test repositories that are not `SECRETISH` and not hash-named (half of them `*_ID` keys) |
| G-unseen (600) | 20 prefixed formats, 30 each, sharing no literal prefix with any training, F or gitleaks value |
| G-seen (500) | training formats, new seed, without `heroku_uuid` and `hex_key` |
| G-look-new (600) | 15 kinds of non-secret that neither training, F nor arm B generates, 40 each: MAC address, IPv6 address, e-mail address, S3 URI, GCP project id, Azure resource id, Jira issue key, Slack channel id, Android package name, Apple team id, CIDR block, MIME type, git remote, Firebase app id, Stripe price id |
| G-look-known (2,000) | `hardneg()` with a new seed; ambiguous values under `SECRETISH` keys are dropped and counted |

Real values, as a floor and not as proof (all were used before): the 5,707 real GitHub values of `val` and
`test`, and the 4,064 GitLab and CircleCI files with the 10 credentials in
`ml/data/other/f_real_must_keep.json`.

## Ship bar

Scored with the real Rust check (`examples/secret_eval.rs`, `examples/values_report.rs`) built with the
arm's files, against the baseline, both at 0.2 / 0.5. The bars:

1. G-policy-secret recall is at least 0.80 and at least 0.30 above the baseline's.
2. G-policy-plain: at most 6 more flags than the baseline.
3. G-unseen recall and G-seen recall are each no more than 0.01 lower.
4. G-look-new: at most 6 more flags. G-look-known: at most 5 more flags.
5. Real GitHub values: at most 11 flags (shipped: 9). Every flag the baseline does not raise is
   read by hand from key, masked preview and length, with the model's name hidden; at most 1 of them may be
   something other than a credential.
6. Real files: all 10 listed credentials still flagged; the three tokens found by the audit (two
   `CODECOV_TOKEN`, one `COMPOSER_PACKAGIST_TOKEN`, listed in the git-ignored
   `ml/data/other/g_real_should_flag.json`) are flagged; flags that are not credentials are at most 6 plus
   the number of newly flagged credentials, and at most 8.
7. Spread (the retrain only): bars 1 to 4 also hold for at least 3 of the 4 extra seed pairs. Those are
   scored in Python with the Rust check's key-name and exact-rule answers, without looking inside wrapped
   values.

**What ships.**

- **The rule (R)** ships if it passes bars 1 to 6. It changes no weight, golden file, unsure band or team
  head.
- **New weights** (the retrain or arm C) ship only if they earn it on something the policy does not define.
  Scored with the rule switched on, against R, a set of weights must pass bars 2 to 6 (and 7 for the
  retrain) and do one of these: raise G-unseen recall by at least 0.02 with more of the 20 formats better
  than worse; or raise at least 20 fewer flags on G-look-new and G-look-known together, with G-unseen and
  G-seen recall no more than 0.005 lower. If both the retrain and arm C do, the one with the higher
  G-unseen recall ships.
- If R fails its bars, a set of weights ships alone if it passes bars 1 to 7 without the rule.

**Did the network learn the policy?** Reported, and deciding nothing: the baseline, the retrain and arm C,
each without the rule, on bars 1 to 6. This is the comparison between retraining and weight-space
programming on the same specification.

## Outcomes

| Result | Action |
|---|---|
| Something passes | prepare it on `develop` as below; the user decides on the pull request and the merge |
| Nothing passes | detector unchanged apart from the `is_version` fix; record the result |

Done first, independent of everything above, with a failing test first: `is_version` stops accepting long
token-shaped tails. Its effect on the 31,667 GitHub values and the 19,877 GitLab and CircleCI values is
recorded below before any arm is scored. The sentence about how 0.2 / 0.5 were chosen is corrected in
`docs/ML_SECRET_DETECTOR.md`.

## If new weights ship

Write the network to `src/ml/secret_model.json` and the forest to `src/ml/secret_trees.json` (0.2 / 0.5
kept), rerun `conformal.py` for the unsure band, regenerate both golden files (`train.py` cases,
`export_golden.py`), rerun `evaluate_ensemble.py`, `seeds.py`, `ensemble.py` and the dashboard and site
figures that quote them. CHANGELOG: new weights change `base_hash`, so a saved team head
(`ml_user_weights`) must be trained again. Run `cargo test`, the `tests/ui` tests and `make_charts.py`;
update `ml/README.md` and `docs/ML_SECRET_DETECTOR.md`. Local commits on `develop`; no push, pull request
or release without the user's yes.

## Limits

- The same AI wrote the audit, the policy, G and the training change. G-policy measures whether the model
  learned the policy, which it was trained to do; it is not evidence that the policy is right. The evidence
  for the policy is the three tokens missed in real files and the absence of counter-examples in the real
  GitHub values, and both were read before the gate was written.
- No new real files are used. An independent real-file check needs a new crawl, which needs the user's yes.
- Recall on generated formats is not the share of real leaks caught.
- Short human-style passwords under password keys stay a weak spot; nothing here targets them.
- Arm C edits only the network. The verdict averages its logit with the forest's, so the forest halves any
  edit. The editor (the AI) knows how G is composed, though not its values.
- No published result shows weight-space programming on a hashed-feature classifier of this kind, for or
  against.

## Recorded hashes and results

- `is_version` fix (in the commit before this file): no skip or flag changes on the 31,667 real GitHub values
  (9 flags) or on the 19,877 GitLab and CircleCI values (16 flags). On `val`, `test` and `test_unseen` the 40
  Cloudflare Origin CA keys are no longer skipped and 11 of them are now flagged; unseen-provider recall goes
  from 0.932 to 0.934. This is the baseline.
- G (`ml/data/secrets/fresh_test2.jsonl`, built by `ml/secrets/fresh_test2.py` at seed 20261226): 600 policy
  secrets, 600 policy plain values, 600 unseen-format secrets, 500 seen-format secrets, 600 new-kind look-alikes and
  2,000 known-kind look-alikes (139 ambiguous values under `SECRETISH` keys dropped). SHA-256
  `a673fcd8dd413b136d32f01cb9e43441d598134d91c2c2efb73a915ecd5b79ad`. Built before dataset v2, the rule or any
  candidate existed; not yet scored by anything.
- The audit's three tokens are in `ml/data/other/g_real_should_flag.json` (git-ignored).
- Known overlap: G's `s3_uri` look-alike kind resembles the first exam's `bucket` kind.
- Dataset v2 (`ml/secrets/keyaware.py data`): 1,253 ambiguous secrets (369 moved to a credential-named key, 309
  written in upper case) and 2,492 ambiguous look-alikes (1,162 moved off a secret-sounding key). Arm B adds 1,200
  look-alikes of 5 kinds.
- A or B (`ml/results/secret_keyaware_dev.json`, Python-scored with the rule on): A has val recall 0.9924 and 238
  flags on the first exam's new look-alike kinds; B has 0.9904 and 86. B flags 152 fewer and its recall is 0.0019
  lower, so **the retrain is arm B**.
- Arm C (`ml/secrets/wsp.py`): the shipped network has 35 hidden units of 64 that are never active on any data row.
  Two of them (26 and 27) were rewritten by hand: one fires on a hex value of 32 or more characters, one on a
  UUID-shaped value, each only when the key holds a credential word and no word that names something else. `val`
  was scored twice (`ml/results/secret_wsp_log.json`): recall on ambiguous secrets 0.624 (shipped) to 0.943;
  ambiguous look-alikes flagged 34 (shipped), 59 after the first edit, 44 after five words that share a hash bucket
  with a commoner word were dropped. Other negatives and real values did not move. About 50 minutes were used.
- Candidates, as SHA-256 of `secret_model.json` and `secret_trees.json`, recorded before anything scored G:

  | Candidate | Network | Forest |
  |---|---|---|
  | A, seeds 0 and 1 (not examined on G) | `6c4338b672ae40d67187e2b8ca68102b033081beb357e1651a52bc56c0de976b` | `41edf5621898abd074e10038e27e38c30de21fc21588fe337abeb96b578e438f` |
  | B, seeds 0 and 1 (the retrain) | `5a2c77a820abc115a6b58be228e5b68deaa1f5384f35319009062a64c24e3279` | `b2ac01e563ab10bb78c22a5077a1067a7df3d09fe5d43b9a2548a7e6756c621e` |
  | B, seeds 100 and 101 | `de5d09e8e134bd55bdf472f5f73301ff6caf1952935251228e8242e7bcc0d9ce` | `8fc94d8db135d667e567831eb881e34eeb88e1eb0bcbde7d6ca9ad30aaa74311` |
  | B, seeds 200 and 201 | `6607503e9ddbb7a63f9b6b63ac1aab79ffc84e7043538251c8fca8f40a0e0462` | `3a950119240d9539ac690738372d83cdabbfaba556e5e9a575cc0641bf7543c6` |
  | B, seeds 300 and 301 | `80aa75022b792857668a25e6aa09aa230bce9e3609970b7f2c5da710f1760029` | `15d652732c78f7a3d91fd68d733a178b5cc7abc402aa95f1cba5be2e9cbbb081` |
  | B, seeds 400 and 401 | `859b21af776bb9be93b1809426d9fb05a2de1a980f268c8663cfa0e495911bbb` | `4fe5fe10521c3bd548b9b8c0a502c55d93495783c989ea93432e6563bf8f3f9e` |
  | C, hand-edited network | `cecaa3bc7bf0560ed4015231dde2842baeeec99f8345c33f579863340cc50983` | `d9eed9b2b3cfd9789401deb4193afd88da1c8c2b8a9ef4e0219ac56dc07db0a1` (the shipped forest) |

- Exam results (`ml/results/secret_keyaware.json`, real Rust code; table in `ml/README.md`). Baseline: policy secrets
  0.543, policy plain 185, unseen 1.000, seen 0.990, new look-alikes 185, known look-alikes 26, real GitHub 9, real
  files 16 (10 credentials, 6 not).
  - **R passes bars 1 to 6**: policy secrets 1.000; nothing else moves on G; real GitHub 9; real files 19 (the 10
    must-keep, the audit's 3 tokens, 6 non-credentials as before). **R ships.**
  - **B with the rule fails**: unseen recall 0.987 (0.013 lower, bars 3 and the ship condition), and 9 of 10
    must-keep credentials (bar 6). It flags 103 fewer policy plain values and 31 fewer look-alikes. Without the rule
    it reaches 0.840 on policy secrets. Seed pairs, Python-scored, without the rule: policy secrets 0.840, 0.772,
    0.795, 0.845, 0.762; unseen 0.987, 0.973, 0.975, 0.990, 0.973 (`ml/results/secret_keyaware_spread.json`).
  - **C with the rule fails**: known look-alikes 35 (9 more, bar 4); it raises nothing the ship conditions ask for.
    Without the rule it reaches 0.893 on policy secrets; real files 22 (14 credentials, 8 not).
  - **The shipped weights stay.** Seven flagged real values had no label; they were read with model names left out
    (3 credentials, 4 not) and added to the local label file.
- Checked after the exam: the committed code flags the same rows as the measured R build (0 of 4,900 exam rows and
  0 real-file flags differ), and the rule changes no flag on all 31,667 real GitHub values (9 before and after). On
  the exam, R could not have added a flag outside the policy rows: the exam holds no other ambiguous value under a
  secret-sounding key. The 35 idle hidden units were recounted on all 158,826 rows.
- After the exam, not part of the gate: the alarm message and the dashboard say when the key rule raised the alarm,
  and a baseline file ignores the whole detector note.
- After a code review, also not part of the gate: the rule judges only the value as written (it had also fired on
  an ID inside JSON or a URL under a credential name), trims the value, and leaves out placeholders with fewer than
  four different characters; a rule alarm carries no score for ranking and is not marked unsure; `sha` as a hash
  name no longer matches `shared` or `shard`. Rechecked against the measured R build: 0 flags differ on G, on 31,667
  real GitHub values and on the real files; 1 flag differs on the first exam (a generated hex value under a `shard`
  key is now flagged).
  Found and not changed: `ACCESS_KEY` is not a credential word in the generator or the rule, so one real Sauce Labs
  key (a UUID) is flagged only by B and C.