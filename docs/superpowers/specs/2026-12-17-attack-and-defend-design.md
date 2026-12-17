# Attack and defend: design for 0.6.8

Date: 2026-12-17. Status: approved direction, pass bars written before any training or tuning.

## Intent

The project is presented in a machine learning course. The feedback was that one small neural network is not enough.
The aim is more machine learning that a person can use and see in the hardcoded-secret detector (PC006), without
claiming anything that was not measured.

## What already exists (checked in the code)

Two of the four ideas in the proposal page are partly shipped:

- **Explaining a score.** The dashboard ("Why this score?") and the live page remove one or two characters at a time
  from a *typed* value and colour each by how much the score moves. It is not available for a finding in the terminal,
  and the picture is noisy.
- **Unsure.** The dashboard lists values within 0.15 of the alarm bar as "unsure: your call". The margin is a guess;
  nothing states what error rate it buys.

So stages 1 and 2 below are upgrades. The new models are stages 3 and 4.

## Goals

1. A sliding-window explanation that is readable and measurably points at the secret.
2. An "unsure" band with a stated, tested error rate (split conformal prediction) in place of the fixed margin.
3. A character-level convolution network as a third voter.
4. An evolving attacker that searches for ways to write a secret that the detector misses, and a detector hardened
   against what it finds.

## Non-goals

- No change to which findings the command line prints beyond what a better model changes. No new "unsure" wording in
  CLI output in a patch release.
- No LLM, no network access, no machine learning crates. Inference stays hand-written Rust.
- No cross-value analysis (joining two halves of a secret held in two settings).
- No explanation that prints characters of a value read from a user's file. Today's rule ("typed values only") stays:
  for findings from files only positions are shown.

## Approaches considered

| Approach | Gain | Cost | Choice |
|---|---|---|---|
| Three voters (network, forest, character network), equal-weight mean of logits, thresholds kept at 0.2 / 0.5 | New model type, nothing tuned on the data it is judged on | A third forward pass to port to Rust and JavaScript | **Chosen** |
| Character network replaces the 64-unit network | Smaller | Loses the dashboard's neuron view and the team head's input features | No |
| Learned mixing weights for the three voters | Maybe a little accuracy | Spends validation data and invites over-fitting | No |

For the attacker: retraining on disguised secrets is compared with a plain rule that decodes or unwraps a value
(base64, hex, percent encoding, URL query, connection string, JSON) and scores what is inside. If the plain rule does
as well, the plain rule is what ships.

## Design

### Order of work

Explanation, character network, attacker, one retrain, then conformal bands (they depend on the final model), then
interfaces and documents. Thresholds stay 0.2 (name looks secret) and 0.5 (any name), as when the forest was added.

### 1. Explanation

Slide a window of four characters, one step at a time; the score of each window removed is compared with the full
score; each character gets the mean drop of the windows that covered it. Dashboard and live page show coloured
characters for typed values. The terminal detail view (`x`) shows a strip of heat marks, one per position, without
the characters.

### 2. Character network

Input: up to 128 characters of the value and up to 64 of the key, plus the `env`/`with` flag. Character embedding,
convolutions of width 3, 4 and 5 over the value and width 3 over the key, global max pooling, one hidden layer, one
output. Roughly 15,000 weights, stored as JSON beside the other two models. `FEATURE_VERSION` does not change.
`feedback.jsonl` stores features, not values, so the character network cannot be re-scored or retrained from a
user's verdicts; the team head still applies to the combined score.

### 3. Attacker

A genome is a chain of up to three value-preserving moves a real leak could take: base64, URL-safe base64, hex,
percent encoding, quoting, a prefix (`Bearer `, `token=`), wrapping in a URL query, a connection string or JSON.
Reversing, inserting dashes and cutting a secret in half are excluded. The key name is always credential-like and is
not attacked: random text under ID-style names is deliberately treated as an identifier. Fitness is the share of
secrets for which the full policy (exact rules included) stays quiet. Evolution (tournament selection, crossover,
mutation) is compared with random search given the same number of detector calls. Disguises that only slip because
an exact rule skips the text are counted separately: retraining a model cannot fix them.

### 4. Unsure

Class-wise split conformal prediction on the final score, at 95% coverage per class, calibrated on a half of the
validation split that was not used to stop training. A value is unsure when its prediction set holds both classes or
neither. The dashboard and live page use this band in place of the 0.15 margin. The guarantee covers only data like
the calibration data; it does not cover providers never seen.

## Pass bars (fixed before training)

"Baseline" is the shipped two-voter detector re-measured with the same scripts immediately before.

**Explanation.** A generated token is planted inside longer harmless text. Over 200 such values, the hottest
character must fall inside the token at least 20 percentage points more often than a random position would, and more
often than with the current one-or-two character method.

**Character network.** Trained with five seeds; seed 0 is the one that ships, whatever its rank.
- Unseen-provider recall of the three voters: mean gain over baseline at least 1.0 point, and no seed below baseline.
- Real values from held-out repositories flagged by seed 0: not more than baseline.
- Held-out test F1: not more than 0.005 below baseline.
- Reviewed false alarms on the GitLab and CircleCI values: within the existing budget of 2 per 1,000.

**Attacker.** Evolved on secrets from training providers only, then measured by evolving again, from scratch, against
the hardened detector on providers held out from training.
- Hardened detector: catch rate on disguised held-out secrets at least 5 points above the un-hardened one, with the
  four conditions of the character network still met.
- Against the plain unwrap rule: the retrained detector ships only if it beats that rule by 2 points of catch rate;
  otherwise the rule ships, if it meets the false alarm conditions.
- "The evolving attacker is better than random search" is claimed only if it finds a higher miss rate on at least 4
  of 5 seeds. This is reported either way and does not decide what ships. (The proposal page listed it as a ship
  condition; it says nothing about the detector, so it was separated.)

**Unsure.** On the held-out test split: coverage of each class at least 93%; unsure values at most 2% of real
held-out values; and at equal queue size the band holds more of the detector's mistakes than the 0.15 margin.

## When a bar is missed

The part does not ship. Its code stays under `ml/`, the numbers go into `ml/README.md`, and the documents say what
was tried. Version 0.6.8 then contains only the parts that passed.

## Release

Version 0.6.8. Pull request from `develop` to `main`; merging and tagging wait for the owner's approval.
