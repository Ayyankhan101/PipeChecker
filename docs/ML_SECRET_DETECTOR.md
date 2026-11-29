# Learned secret detector (PC006)

PipeChecker's hardcoded-secret rule (PC006) combines exact rules with a small neural network.

## What runs

1. **Exact rules** (`clearly_not_secret`) skip values that cannot be credentials: empty, `${{ ... }}` references,
   booleans and null words, numbers, versions (`v1.2.3-rc1`), relative paths, and git or checksum hashes under keys
   that name a hash (`COMMIT`, `SHA256`, `rev`, ...).
2. **Network** (`src/auditors/secret_model.rs`) scores the remaining `(key, value)` pairs from `env:` blocks and,
   new, `with:` action inputs.
3. **Policy:** flag when the original name-based heuristic is suspicious *and* the score is at least 0.2, or when the
   score alone is at least 0.5. Both thresholds were chosen on validation data. Messages show the score.

Set `ml_secret_detection: false` in `.pipecheckerrc.yml` to get the original heuristic back (without `with:` inputs).

## The model

A multilayer perceptron: 1,792 hashed sparse features plus 14 numbers, 32 ReLU units, one sigmoid output (about
58,000 weights, 425 KB of JSON embedded in the binary). Features: hashed character 1-3-grams of the value, hashed
2-4-grams of its shape (upper `A`, lower `a`, digit `0`, punctuation kept), hashed words of the key and the context
(`env` or `with`), and length, entropy and character-class shares. The Rust forward pass is checked against the
Python reference with 35 golden vectors (empty, very long and non-ASCII inputs included).

Train it again: `python3 ml/secrets/extract_real.py && python3 ml/secrets/gen_data.py && python3 ml/secrets/train.py`.

## Training data, honestly

- **Negatives (about 43k):** every `(key, value)` pair from 3,300 public workflows (31,667 values, split by
  repository), plus generated look-alikes: commit SHAs, digests, UUIDs, versions, URLs, paths, placeholders,
  default test passwords, JSON lists, JVM options, regexes, sizes, author strings.
- **Positives (about 9,400 train):** **generated, not leaked.** They are built from the public layouts of about 30
  credential formats (GitHub, AWS, Slack, Stripe, Google, JWT, private keys, database URLs, random passwords, ...),
  placed under keys sampled from the real key distribution but never under hash-like or name-like keys. Real leaked
  credentials were deliberately not collected.
- **Labelling policy:** positive means it looks like a real credential. References, placeholders, well-known default
  test passwords (`postgres`, `password`), hashes, versions and URLs are negative.

## Measured results

Scored by the real Rust code (`examples/secret_eval.rs`, `ml/secrets/evaluate.py`).

| | F1 | precision | recall | unseen-format recall | false alarms per 1,000 real values |
|---|---|---|---|---|---|
| original heuristic | 0.61 | 0.48 | 0.82 | 0.78 | 37.9 |
| heuristic + exact rules | 0.65 | 0.54 | 0.82 | 0.78 | 24.3 |
| shipped policy | 0.93 | 0.88 | 0.98 | 0.87 | 0.35 |

"Unseen format" means six token formats that never appear in training. Precision and recall use generated positives,
so they show how well the model learned the formats, not how many real leaked secrets it would find.

On the 31,667 real values the original heuristic flags 1,349 and the shipped policy flags 6. Two samples of real values
were labelled by hand (masked previews, shape, length and key name): of 60 values the policy dropped from the old
heuristic's flags, all 60 were not secrets; of 60 values under secret-sounding keys that it left unflagged, none was a real
credential (a few were obvious test passwords such as `password` or `root`). All 6 values it flags were labelled: 3 are credential-looking test keys (two MinIO KMS keys and one
base64 secret that the old heuristic misses), 2 are false alarms (a GitHub label-ID list and an app client ID), 1 is
unclear. A leakage check (a model that sees only the key name) reaches AUC 0.73 against 0.997 for the full model.

## Limits

- Positives are synthetic, and public workflows contain very few real secrets, so measured precision on real data
  rests on a handful of values.
- Token formats absent from training can be missed: `projectToken: chpt_...` (a real token) is not flagged by the
  network, only recall on six held-out formats was measured (0.87 overall, lower for plain hex keys, UUIDs and
  URL-shaped tokens, which look like ordinary identifiers).
- Identifiers that look like credentials (client IDs, GraphQL label IDs) can still be flagged.
- The `with:` check is new coverage; it only runs when the detector is on.
