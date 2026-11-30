# Learned secret detector (PC006)

PipeChecker's hardcoded-secret rule (PC006) combines exact rules with a small neural network.

## What runs

1. **Exact rules** (`clearly_not_secret`) skip values that cannot be credentials: empty, `${{ ... }}` references,
   booleans and null words, numbers, versions (`v1.2.3-rc1`), relative paths, text with whitespace or a leading dash
   (command-line flags, globs, regexes, config snippets; PEM keys and `Basic`/`Bearer` headers are exempt), and git or
   checksum hashes under keys that name a hash (`COMMIT`, `SHA256`, `rev`, ...).
2. **Network** (`src/auditors/secret_model.rs`) scores the remaining `(key, value)` pairs from `env:` blocks and
   `with:` action inputs.
3. **Policy:** flag when the original name-based heuristic is suspicious *and* the score is at least `confirm_threshold`
   (0.2), or when the score alone is at least `sure_threshold` (0.5). Both thresholds are stored in
   `src/ml/secret_model.json` next to the weights, chosen on validation data. Messages show the score.

Set `ml_secret_detection: false` in `.pipecheckerrc.yml` to get the original heuristic back (without `with:` inputs).

## The model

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
```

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

All numbers below use the same held-out test data for the previous ("shipped") model and the new one, and the real Rust
code for the heuristic and the exact rules (`examples/secret_eval.rs`, `ml/secrets/evaluate.py`).

| held-out synthetic test | F1 | precision | recall | unseen-provider recall | false alarms per 1,000 generated look-alikes |
|---|---|---|---|---|---|
| original heuristic | 0.63 | 0.50 | 0.85 | 0.85 | 458 |
| heuristic + exact rules | 0.66 | 0.55 | 0.85 | 0.84 | 386 |
| previous model | 0.81 | 0.78 | 0.85 | 0.88 | 137 |
| **new model (this version)** | **0.94** | **0.94** | **0.95** | **0.93** | **35** |

Recall on unseen providers is 0.96 for structured formats (a fixed prefix or layout) and 0.81 for keyword-style formats
(a bare character class), against 0.63 for the previous model.

Real workflow values, split by repository so that held-out repositories give an unbiased count:

| real values flagged | held-out test repos (2,875) | all repos (31,667) |
|---|---|---|
| original heuristic | 109 | 1,349 |
| heuristic + exact rules | 59 | 701 |
| previous model | 1 | 6 |
| new model | 5 | 10 |

Every value the new model flags was labelled by hand (masked previews, shape, length and key name). Of the 10: 6 are
credential-looking values (two MinIO KMS test keys, one base64 secret that the original heuristic misses, and three
Rails encryption keys used by a CI job; all are test-only keys but look exactly like real ones), 2 are false alarms
(a regex and a PHP ini setting) and 2 are unclear. The previous model flagged 6, of which 3 were credential-looking
and 2 were false alarms. Of 40 held-out-repository values that the original heuristic flagged and the new policy drops,
none was a credential (one is a CI test database URL with the default password), and none of 17 unflagged values
under secret-sounding keys was a credential.

## Limits

- Positives are generated, and public workflows contain very few real secrets, so measured precision on real data
  rests on a handful of values. A model that scores higher on generated credentials is not automatically better on
  real files: a first 32-unit version scored well on generated data but flagged more real values than the previous
  model, which is why the real-value counts above are reported separately.
- `projectToken: chpt_...` (a real token format that the first model missed) is in the training split, so it is not
  counted as a result; the new model still scores it low.
- Plain hex keys and UUIDs are indistinguishable from commit hashes and run IDs without more context, and
  identifier-like values (client IDs, node IDs) can still be flagged.
- Passphrases containing spaces are skipped by the exact rules.
- The `with:` check is new coverage; it only runs when the detector is on.
- Credits: credential formats come from the gitleaks project's community rules (MIT licence, (c) 2019 Zachary Rice).
