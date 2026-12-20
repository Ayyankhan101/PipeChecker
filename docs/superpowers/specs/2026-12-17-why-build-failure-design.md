# `pipechecker why`: explain a failed build (0.7.0)

Status: approved 2026-12-17. Data checked the same day.

## Intent

`pipechecker why build.log` says why a CI run failed: the failing lines, the kind of failure and what to try next.
It also answers a review comment that a 64-neuron network is not much machine learning: this adds a 125-million
parameter teacher, distilled into a model small enough to ship, measured against simple baselines.

## What the user sees

```
$ gh run view 123 --log-failed | pipechecker why -
why: dependency (confidence 0.91)

  line 412  npm error code ERESOLVE
  line 413  npm error ERESOLVE unable to resolve dependency tree

next: a package version cannot be satisfied. Check the lines above for the two ranges that conflict.
```

- Input: a file, or `-` for standard input. Plain logs and `gh run view --log` output both work.
- `--format json` gives the same fields. Exit code 0 when a log was explained, 2 on a usage error.
- Below the confidence threshold it prints `unsure`, the two likeliest kinds and the lines.
- Works offline and prints the same answer every time.

## Categories

| Category | Means |
|---|---|
| timeout | a time limit, or the job was killed for memory or disk |
| network | a connection, DNS, TLS, HTTP 5xx or rate-limit failure talking to a remote machine |
| permission | 401 or 403, a missing token or secret, or a file or action the job may not use |
| dependency | a package could not be found, resolved, verified or installed, and the registry did answer |
| build | the project's own code did not compile or type-check |
| test | a test ran and failed |
| lint | a linter, formatter or style check failed |
| other | anything else, or the log does not say |

When two fit, the one higher in this table wins. A download that timed out while installing a package is `network`,
not `dependency`. A test that hit its time limit is `timeout`.

**No "flaky" category.** One log cannot show that a rerun would pass.

## How it works

1. **Clean** the log: colour codes, timestamps, group markers and `gh` column prefixes are removed.
2. **Find the failing lines** with a small line scorer, trained on the lines people marked in LogChunks.
3. **Name the kind** from those lines with the small model.
4. **Print** the lines, the kind and a fixed hint per kind. No text is generated.

Both shipped models use hashed word and character pieces and run in hand-written Rust, checked against golden vectors
from Python, as PC006 does. No ML crates and no network.

**Excerpt rule.** Every model, the teacher included, reads the same excerpt: the line scorer's best 10-line window
with 5 lines before and after, each line cut to 200 characters. The teacher keeps its last 512 tokens. All models
train on this excerpt and are scored on it, so the numbers describe what ships. The score on the labelling excerpt
(below) is reported beside it, to show what the line scorer costs.

## Data

| Set | Use | Labels |
|---|---|---|
| LogChunks, 797 Travis logs, 80 projects, CC BY 4.0 | train the line scorer; train and test the kind | failing lines by people; kind by Claude |
| GitHub Actions, about 250 failed logs, at most 2 per repository | **main test set**, never trained on | kind by Claude |
| GitHub Actions, about 150 more, including timed-out runs | train the kind | kind by Claude |
| GitHub Actions, about 3,000 unlabelled | distillation only: the teacher labels them | none |

- A project or repository is in one split only, the unlabelled set included.

**Collected, 2026-12-17:** 256 test, 157 train and 3,021 unlabelled GitHub logs. The unlabelled set is now frozen.
Timeout (8 test logs) and permission (7) are under the 10-example bar and are not in the headline macro-F1.

**Change, 2026-12-17, approved; no model had run on a GitHub log.**

- All GitHub sets (test, train, unlabelled) take CI runs only: started by a push, a pull request or a merge queue, and
  not a chore by the workflow's name or file (title, label, template, CLA, issue, auto-merge, Scala Steward). The first
  sample of "newest failed jobs" was mostly repository chores. The rule reads run metadata, never a label, but it was
  written after that sample had been labelled.
- The same sample was also distorted by a bug: `gh` withholds a response that contains colour codes unless told
  otherwise, so coloured logs were skipped without a message, and most test and build output is coloured. Both samples
  were thrown away and the sets collected again.
- Raw logs stay in gitignored `ml/data/why/`. Only ids and labels are committed. Python reads them with `-I`.
- LogChunks is credited in the docs, as its licence requires.

### Labels

Claude labels each log using the table above, **before any model is trained**. These are AI-made labels and the
write-up says so. They come from a different reader than the rules or the models.

- A script writes numbered batches of 50 excerpts to `ml/data/why/batches/`. For LogChunks the excerpt is the marked
  chunk (first 600 characters); for GitHub Actions it is the lines around the first `##[error]` marker and the last 25.
- Claude reads one batch at a time and writes `ml/why/labels.csv` (id, category), so work survives a context reset.
  About 1,200 excerpts, roughly 300,000 tokens of reading.
- You then label a random 100 **without seeing Claude's** (about 1.5 hours). The sheet names each full log. If
  agreement (Cohen's kappa) is below 0.7, the rubric is fixed and everything is relabelled before any test result is
  looked at.

## Models compared

| | Model | Ships |
|---|---|---|
| 0 | keyword table (no machine learning), written from the rubric alone and committed before any log is read | only if nothing beats it |
| 1 | hashed word counts and a linear model | if the student fails its bar |
| 2 | teacher: CodeBERT, about 125 million parameters, fine-tuned | never (500 MB) |
| 3 | student: same features as 1, one hidden layer, about 2.1 million parameters, trained on labels and teacher outputs | if it passes |

The student is 16,384 hashed inputs by 128 hidden units, about 18 times the size of the PC006 network. Its weights are
stored as one byte each in a binary file (about 2.1 MB; JSON as PC006 uses would be about 15 MB). The one-byte version
is the one measured.

## Pass bars, fixed now

Measure: macro-F1 over categories with at least 10 examples in the GitHub Actions test set, accuracy beside it. That
category list is fixed when labelling ends, before any model runs.
Intervals: 95% bootstrap over repositories, paired between models. With 250 logs, a gap much under 8 points will
likely not be detectable (an estimate, not a calculation).

| Gate | Passes when | If it fails |
|---|---|---|
| Teacher | beats model 1 by 5 points or more, interval above zero | report it; distil anyway only if it is ahead at all |
| Student | beats models 0 and 1, by 3 points or more over model 1; if the teacher passed, also keeps at least half of the teacher's gain | ship the better of 0 and 1 and say so |
| Line scorer | on held-out LogChunks projects, its 10 lines hit the marked failure 10 points more often than "last lines matching error" | ship the heuristic |
| Size and speed | weights 3 MB or less, packaged crate 5 MB or less, a 5 MB log in under 1 second | shrink the model |

Every gate is written up in `ml/README.md`, passed or not.

## Approaches

| Approach | Trade-off |
|---|---|
| **Teacher distilled into a hashed-feature student** (chosen) | ships inside today's binary; the student may lose much of the teacher's gain, which is measured |
| Ship the teacher as an opt-in download | best accuracy, but needs hosting, checksums and an ML crate, and breaks offline use |
| Hand-written Rust transformer student | closer to the teacher, but a tokenizer and forward pass to write and maintain for an unproven gain |

For labels: Claude with your audit (chosen), you labelling everything (about 17 hours), or regex rules (models would
only copy the rules).

## Not in scope

Flaky detection, fixing the failure, generated explanations, dashboard or terminal-browser views, calling GitHub
from `why`, and publishing or tagging the release.

## Done means

`why` works and has tests on made-up logs (no third-party text in the repo); the four numbers and every gate are in
`ml/README.md`; README, package README, CHANGELOG, ML roadmap and versions (0.7.0) are updated; a pull request from
`develop` to `main` is open and not merged.

## Risks

- 400 labelled GitHub logs may leave network, permission and lint under 10 test examples. They are then reported one
  by one and left out of the average.
- CodeBERT's model card states no licence (its code repository is MIT). It is used to train and is not shipped.
- LogChunks is Travis from 2018. That is why the main test set is GitHub Actions.
