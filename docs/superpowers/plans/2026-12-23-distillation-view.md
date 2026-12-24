# Distillation view and the 0.7.3 release: implementation plan

**Goal:** the dashboard shows, with recorded real outputs and the real training code, how a 125-million-parameter CodeBERT "teacher" was used to train a 2.1-million-parameter "student", and what came of it. Then release 0.7.3.

**The facts that shape everything:**
- This was a research experiment for `pipechecker why`. Both models missed their gates and neither ships. The big model never fed the secret detector (PC006: a 64-neuron network plus a 200-tree forest), and no script outside `ml/why/` uses it.
- The student never reads the teacher's output. It reads only hashed word and character features of the log excerpt. The teacher's probabilities enter the training loss and nothing else.

No text or drawing in the UI, docs or changelog may say or imply otherwise.

**Spec:** show the roughly 125-million-parameter model in the dashboard; show visually how it fed the small network and how that one produces its results; include the training code as proof; release it as 0.7.3 and publish it.

## Global Constraints

- Work on branch `develop` in place (project rule; no worktree). Never commit to `main`. Do not push, tag, merge or publish: the controller does that.
- Every number in the UI comes from a file in this repository or from `ml/data/why/`; nothing is typed from memory or invented. Anything labelled a teacher or student output is a value computed from the saved arrays.
- Example log excerpts come from LogChunks only (source `lc`). No excerpt may contain an e-mail address or a token-shaped string. Every excerpt is at most 512 CodeBERT tokens, so the teacher read all of what is shown.
- LogChunks is CC BY 4.0. Wherever its excerpts go (the dialog, the published README) they carry: title, creators (Carolin Brandt, Annibale Panichella, Moritz Beller), DOI 10.5281/zenodo.3632351, the licence link, and what was changed. Do not change the `license` field in `Cargo.toml` (`deny.toml` does not allow CC-BY-4.0).
- The dashboard stays offline: no external scripts, fonts or requests. Log text reaches the DOM only through `textContent` (the `h()` helper), never `innerHTML`.
- `/ml`, `/docs` and `/tests/ui` are excluded from the published crate (`Cargo.toml` `exclude`), so nothing under `src/` may `include_str!` a file from them, and Rust tests that read them must return early when the file is absent.
- No new Rust or npm dependencies.
- Follow the existing dashboard's look: its CSS variables, `dialog`/`.dlg` pattern, `btn ghost` header buttons, light and dark, usable at 390 px width, keyboard accessible, motion off under `prefers-reduced-motion`.
- `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings` and `cargo test --locked` pass after every task.

## Review checkpoints

- Honesty: is "research experiment, not shipped, nothing runs live" visible without scrolling or clicking? Does the drawing keep the teacher's output out of the student's input?
- A test must fail if a shown number no longer follows from its source: soft targets from teacher probabilities, case labels from vectors, snippets from their files, results from their recorded lines.
- The examples include failures, chosen by a fixed rule, not hand-picked successes.

### Task 1: export the recorded data and serve it

**Files:** create `ml/why/export_distill.py`, `src/gui/distill.json` (generated); modify `src/gui_proof.rs` (add `pub fn distill() -> Value` next to `proof()`, same `include_str!` pattern), `src/gui.rs` (route `GET /api/distill`, and add `/api/distill` to the known-path list used for method errors).

The script runs with `python3 -I ml/why/export_distill.py` (numpy, torch and transformers are installed; the data is local) and reuses `train_small.examples`, `train_small.matrix`, `predict_student`, `KINDS`. It reads `ml/data/why/teacher.npz` (`ids`, `probs` of shape seeds x examples x 8; use the mean over seeds, as `student()` does), `ml/data/why/student.npz` (the seed in `shipped`, which means "chosen on validation", not "in the product"), `ml/data/why/codebert`, `ml/data/why/teacher.log`, `ml/results/why_eval.txt` and `ml/results/why_train.txt`.

It first reproduces the recorded scores and writes nothing unless they match, on both test sets with the picked lines: GitHub (student seed 0 0.404; teacher seeds 0.339 0.352 0.443) and held-out LogChunks (student seed 0 0.294; teacher seeds 0.409 0.427 0.446).

`src/gui/distill.json`:

```
{
  "kinds": [8 names, KINDS order],
  "recorded": {"trained": the date in why_train.txt, "scored": the date ml/results/why_eval.txt was committed},
  "source": {"title": "LogChunks", "creators": [...], "doi": "10.5281/zenodo.3632351", "url", "license": "CC BY 4.0", "license_url", "changes": "lines picked from each log, each cut to 200 characters; failure-kind label added by AI"},
  "teacher": {"name", "parameters": counted from AutoModelForSequenceClassification loaded from ml/data/why/codebert with 8 labels, "seeds": 3, "validation_macro_f1": [3 numbers from teacher.log], "labelled_train_logs"},
  "student": {"layers": [16384, 128, 8], "parameters": counted from the arrays, "temperature": 2, "a", "dropout": the chosen values from why_train.txt, "train_logs", "unlabelled_logs"},
  "results": [{"model", "github": {"macro_f1", "accuracy"}, "logchunks": {"macro_f1", "accuracy"}}] for keyword table, linear classifier, teacher, distilled student, student without teacher; parsed from the two blocks of why_eval.txt that score the picked lines ("GitHub test logs:" and "held-out LogChunks projects:", not the "labelling excerpt" blocks),
  "test": {"github": {"logs", "repositories"}, "logchunks": {"logs", "projects"}, "gain_interval": [low, high] from the "student minus no-teacher ablation:" line, "gain", "credited": the "distillation credited under the fixed rule:" line, "seed_shown", "seed_shown_github_macro_f1", "seed_shown_logchunks_macro_f1"},
  "gates": {"teacher": "FAIL", "student": "FAIL"} as recorded in why_eval.txt,
  "examples": [{"id", "group": "training" | "unseen", "case", "project", "excerpt", "label", "teacher": [8], "soft": [8], "student": [8]}],
  "code": [{"title", "file", "start": first line number, "text": verbatim lines}]
}
```

`soft` is `sqrt(teacher) / sum(sqrt(teacher))`. Round probabilities to 6 decimals.

Examples are chosen deterministically (first by `id` that fits) among `lc` excerpts of at most 512 tokens (counted with the tokenizer in `ml/data/why/codebert`) that pass the e-mail and token filter:
- `training` (split `train`): two, one where the teacher's top probability is at least 0.8 and agrees with the label, one where the teacher's top probability is below 0.6.
- `unseen` (split `test`): four cases: teacher right and student right; teacher wrong and student right; teacher right and student wrong; both wrong.
If a case does not exist, leave it out and say so in the report.

Code snippets (verbatim, with their first line number): the teacher's fine-tuning loop in `ml/why/teacher.py`; the soft-target lines of `student()` and the network and loss of `one_student` in `ml/why/train_small.py`.

**Tests** (in `src/gui_proof.rs`): the document parses with all sections including `source`; each probability vector has 8 entries summing to 1 within 0.01; each `soft` equals the renormalised square root of its `teacher` within 0.002; each `case` agrees with its own `teacher`, `student` and `label`; at least one unseen example has a model wrong; no excerpt matches an e-mail or common token pattern; when the `ml/` files exist, each code snippet is found verbatim at its stated line, each result number appears in its block of `ml/results/why_eval.txt`, the gain interval matches the "student minus no-teacher ablation:" line, and the counts, `a`, dropout and validation scores match `ml/results/why_train.txt`. Add a request test for `GET /api/distill` in the style of the existing route tests in `src/gui.rs`.

Commit: `Export the recorded distillation run for the dashboard`.

### Task 2: the dialog

**Files:** modify `src/gui/index.html`; add `tests/ui/distill.test.mjs` using `node:test` and `tests/ui/harness.mjs`, like `ui.test.mjs` (`npm test` runs `node --test`; no new dependency).

Invoke the `frontend-design` skill first, within the constraint that the existing dashboard's look is kept.

A header button `<button class="btn ghost" id="distillBtn">Experiment: big model → small model</button>` next to `#evBtn` opens `<dialog id="distill">`, built like the other dialogs, with data from `GET /api/distill` fetched once on first open. Top to bottom:

1. A banner, always first: "Research experiment, not part of PipeChecker. A recorded run (trained <date>, scored <date>): nothing here runs live and neither model is inside this program. Both missed their quality gates. `pipechecker why` uses rules and linear models. The secret check uses its own 64-neuron network and 200 trees and never used this big model."
2. An example picker in two labelled groups: "Logs the student learned from" and "Logs neither had seen". Each training example says "the teacher was fine-tuned on this very log, so it looks better here than on new logs". A line says that the unlabelled logs, the part only the teacher could teach, are not shown (with their count). The excerpt is in a scrollable monospace box.
3. The flow, drawn as two branches that start at the log excerpt, with the chosen example's real numbers:
   - teacher branch: excerpt → CodeBERT, about 125M parameters → 8 probabilities (bars, "mean of 3 training runs") → softened, T = 2 (bars);
   - student branch: excerpt → 16,384 hashed word and character features → 128 → 8, about 2.1M parameters → the student's answer (bars, "seed 0, the one picked on validation"), beside the label (marked "AI-assigned");
   - a "loss, training only" node where the softened teacher bars, the label and the student's answer meet, with an arrow back to the student labelled "adjusts the student's weights". The softened teacher bars never point into the student's input.
   For unseen logs the loss node and its arrows are drawn broken and labelled "training is over: the student answers alone".
   "Replay" lights the stages in order; "Step" advances one; with reduced motion all stages show at once.
4. "How it was trained": the loss in words, matching `one_student` exactly (`a` x match the label + (1 - `a`) x T squared x match the softened teacher; an unlabelled log has only the teacher term), with `a` from the JSON, the counts, then the code snippets in `<details>` blocks with file name and line numbers, and "the commands that were run".
5. "Did it work?": the five-row results table with both test sets side by side; a note that the table shows averages of 3 seeds' scores while the student shown is seed 0 (with its score on each set); and the plain verdict, all of it: on the main test (GitHub logs) the teacher scored below the linear classifier and neither model passed its gate; on the held-out LogChunks logs the teacher scored above the linear classifier; distillation was credited under the rule fixed before testing, but the 95% interval of the gain includes zero and `a` sat at the edge of the values tried (the smallest teacher weight), so the gain is uncertain.
6. The source line: title, creators, DOI, licence link and the changes made, from the JSON.

Parameter counts, dates and every number are filled from the JSON, not typed into the HTML.

**Tests:** open the dialog; the banner is visible; every exported example is listed; choosing an unseen one updates the bars and shows the broken loss node; "Replay" finishes with all stages lit; a code block opens and shows `kl`; the results table has five rows; the source line is present; no console errors; nothing overflows horizontally at 390 px. Save light and dark screenshots of the dialog (desktop, and one at 390 px) and name their paths in the report.

Commit: `Dashboard: show how the big model trained the small one`.

### Task 3: docs and version 0.7.3

**Files:** `CHANGELOG.md` (turn `[Unreleased]` into `[0.7.3] - 2026-12-23`, adding an Added entry for the dialog that says the models do not ship), `Cargo.toml`, `Cargo.lock`, `package.json` (0.7.2 to 0.7.3, the files release commit 97e89d4 touched), `README.md` (one sentence where the dashboard is described), `docs/PACKAGE_README.md` (one short line attributing the LogChunks excerpts in the dashboard), `docs/DEMO.md` (one demo step for the dialog, including the sentence to say: it is an experiment that did not ship, and the teacher only took part in training), `ml/README.md` (one line pointing to the export script, and "fixed after 0.7.2" becomes "fixed in 0.7.3").

Commit: `Release 0.7.3: distillation view and the PC023 fix`.

## After the tasks (controller)

Whole-branch review; read the exported excerpts for personal data and look at the screenshots; `cargo package --locked`; push `develop`; pull request to `main`; CI green including macOS; merge; tag `v0.7.3` on the merge commit; watch the Release workflow to the end (its npm, crates.io and GitHub jobs run in parallel); confirm npm and crates.io show 0.7.3 and the published binary serves `/api/distill`; rebuild `target/release`. Do not archive the repository while the workflow runs.
