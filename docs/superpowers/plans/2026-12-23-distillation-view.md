# Distillation view and the 0.7.3 release: implementation plan

**Goal:** the dashboard shows, with recorded real outputs and the real training code, how a 125-million-parameter CodeBERT "teacher" fed a 2.1-million-parameter "student", and what came of it. Then release 0.7.3.

**The fact that shapes everything:** this was a research experiment for `pipechecker why`. Both models missed their gates and neither ships. The big model never fed the secret detector (PC006: a 64-neuron network plus a 200-tree forest), and no script outside `ml/why/` uses it. No text in the UI, docs or changelog may say or imply otherwise.

**Spec:** show the roughly 125-million-parameter model in the dashboard; show visually how it fed the small network and how that one produces its results; include the training code as proof; release it as 0.7.3 and publish it.

## Global Constraints

- Work on branch `develop` in place (project rule; no worktree). Never commit to `main`. Do not push, tag, merge or publish: the controller does that.
- Every number in the UI comes from a file in this repository or from `ml/data/why/`; nothing is typed from memory or invented. Anything labelled a teacher or student output is a value computed from the saved arrays.
- Example log excerpts come from LogChunks only (source `lc`, CC BY 4.0, attribution shown in the dialog). No excerpt may contain an e-mail address or a token-shaped string.
- The dashboard stays offline: no external scripts, fonts or requests. Log text reaches the DOM only through `textContent` (the `h()` helper), never `innerHTML`.
- `/ml`, `/docs` and `/tests/ui` are excluded from the published crate (`Cargo.toml` `exclude`), so nothing under `src/` may `include_str!` a file from them, and Rust tests that read them must return early when the file is absent.
- No new Rust or npm dependencies.
- Follow the existing dashboard's look: its CSS variables, `dialog`/`.dlg` pattern, `btn ghost` header buttons, light and dark, usable at 390 px width, keyboard accessible, motion off under `prefers-reduced-motion`.
- `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings` and `cargo test --locked` pass after every task.

## Review checkpoints

- Honesty: is "research experiment, not shipped" visible without scrolling or clicking?
- A test must fail if the soft targets shown do not follow from the teacher probabilities shown, or if a code snippet stops matching its source file.
- The examples include failures, chosen by a fixed rule, not hand-picked successes.

### Task 1: export the recorded data and serve it

**Files:** create `ml/why/export_distill.py`, `src/gui/distill.json` (generated); modify `src/gui_proof.rs` (add `pub fn distill() -> Value` next to `proof()`, same `include_str!` pattern), `src/gui.rs` (route `GET /api/distill`, and add `/api/distill` to the known-path list used for method errors).

The script runs with `python3 -I ml/why/export_distill.py` (numpy, torch and transformers are installed; the data is local) and reuses `train_small.examples`, `train_small.matrix`, `predict_student`, `KINDS`. It reads `ml/data/why/teacher.npz` (`ids`, `probs` of shape seeds x examples x 8; use the mean over seeds, as `student()` does), `ml/data/why/student.npz` (the seed in `shipped`, which means "chosen on validation", not "in the product"), `ml/data/why/codebert`, `ml/data/why/teacher.log`, `ml/results/why_eval.txt` and `ml/results/why_train.txt`.

`src/gui/distill.json`:

```
{
  "kinds": [8 names, KINDS order],
  "teacher": {"name", "parameters": counted from AutoModelForSequenceClassification loaded from ml/data/why/codebert with 8 labels, "seeds": 3, "validation_macro_f1": [3 numbers from teacher.log], "labelled_train_logs"},
  "student": {"layers": [16384, 128, 8], "parameters": counted from the arrays, "temperature": 2, "a", "dropout": the chosen values from why_train.txt, "train_logs", "unlabelled_logs"},
  "results": [{"model", "github": {"macro_f1", "accuracy"}, "logchunks": {"macro_f1", "accuracy"}}] for keyword table, linear classifier, teacher, distilled student, student without teacher; parsed from the two blocks of why_eval.txt that score the picked lines ("GitHub test logs:" and "held-out LogChunks projects:", not the "labelling excerpt" blocks),
  "test": {"github": {"logs", "repositories"}, "logchunks": {"logs", "projects"}, "gain_interval": [low, high], "seed_shown": the student seed, "seed_shown_github_macro_f1"},
  "gates": {"teacher": "FAIL", "student": "FAIL"} as recorded in why_eval.txt,
  "examples": [{"id", "group": "training" | "unseen", "case", "project", "excerpt", "label", "teacher": [8], "soft": [8], "student": [8]}],
  "code": [{"title", "file", "start": first line number, "text": verbatim lines}]
}
```

`soft` is `sqrt(teacher) / sum(sqrt(teacher))`. Round probabilities to 4 decimals.

Examples are chosen deterministically (first by `id` that fits) among `lc` excerpts of at most 2,500 characters that pass the e-mail and token filter:
- `training` (split `train`): two, one where the teacher's top probability is at least 0.8 and agrees with the label, one where the teacher's top probability is below 0.6.
- `unseen` (split `test`): four cases: teacher right and student right; teacher wrong and student right; teacher right and student wrong; both wrong.
If a case does not exist, leave it out and say so in the report.

Code snippets (verbatim, with their first line number): the teacher's fine-tuning loop in `ml/why/teacher.py`; the soft-target lines of `student()` and the network and loss of `one_student` in `ml/why/train_small.py`.

**Tests** (in `src/gui_proof.rs`): the document parses with all sections; each probability vector has 8 entries summing to 1 within 0.01; each `soft` equals the renormalised square root of its `teacher` within 0.002; at least one unseen example has a model wrong; no excerpt matches an e-mail or common token pattern; when the `ml/` files exist, each code snippet is found verbatim at its stated line and each result number appears in `ml/results/why_eval.txt`. Add a request test for `GET /api/distill` in the style of the existing route tests in `src/gui.rs`.

Commit: `Export the recorded distillation run for the dashboard`.

### Task 2: the dialog

**Files:** modify `src/gui/index.html`; add a spec to `tests/ui/` in the style of the existing ones.

Invoke the `frontend-design` skill first, within the constraint that the existing dashboard's look is kept.

A header button `<button class="btn ghost" id="distillBtn">Big model → small model</button>` next to `#evBtn` opens `<dialog id="distill">`, built like the other dialogs, with data from `GET /api/distill` fetched once on first open. Top to bottom:

1. A banner, always first: "Research experiment, not part of PipeChecker. Neither of these two models ships: both missed their quality gates. `pipechecker why` uses rules and linear models. The secret check uses its own 64-neuron network and 200 trees and never used this big model."
2. An example picker in two labelled groups: "Logs the student learned from" and "Logs neither had seen". The excerpt is shown in a scrollable monospace box with "LogChunks, CC BY 4.0".
3. The flow, drawn as connected stages with the chosen example's real numbers: log excerpt → Teacher: CodeBERT, about 125M parameters → its 8 probabilities (bars) → softened, T = 2 (bars) → Student: 16,384 → 128 → 8, about 2.1M → the student's answer (bars) beside the label (marked "AI-assigned"). A "Play" button lights the stages in order; "Step" advances one; with reduced motion all stages show at once. For unseen logs the connection from teacher to student is drawn broken, with "training is over: the student answers alone".
4. "How it was trained": the loss in words, matching `one_student` exactly (`a` x match the label + (1 - `a`) x T squared x match the softened teacher; an unlabelled log has only the teacher term), with `a` = 0.8 from the JSON, the counts (labelled logs, unlabelled logs taught by the teacher alone), then the code snippets in `<details>` blocks with file name and line numbers, and the two commands that reproduce it.
5. "Did it work?": the five-row results table with both test sets side by side, a note that the table shows three-seed averages while the dialog's student answers come from the one seed picked on validation (with its own score), and the plain verdict, all of it: on the main test (GitHub logs) the teacher scored below the linear classifier and neither model passed its gate; on the held-out LogChunks logs the teacher scored above the linear classifier; the teacher added a little to the student, but the interval includes zero and `a` sat at the edge of the values tried, so it is not evidence that distillation helps.

Parameter counts and every number are filled from the JSON, not typed into the HTML.

**Tests (Playwright):** open the dialog; the banner is visible; every exported example is listed; choosing an unseen one updates the bars; "Play" finishes with all stages lit; a code block opens and shows `kl`; the results table has five rows; no console errors; nothing overflows horizontally at 390 px. Save light and dark screenshots and name their paths in the report.

Commit: `Dashboard: show how the big model taught the small one`.

### Task 3: docs and version 0.7.3

**Files:** `CHANGELOG.md` (turn `[Unreleased]` into `[0.7.3] - 2026-12-23`, adding an Added entry for the dialog that says the models do not ship), `Cargo.toml`, `Cargo.lock`, `package.json` (0.7.2 to 0.7.3, the files release commit 97e89d4 touched), `README.md` (one sentence where the dashboard is described), `docs/DEMO.md` (one demo step for the dialog, including the sentence to say: it is an experiment that did not ship), `ml/README.md` (one line pointing to the export script).

Commit: `Release 0.7.3: distillation view and the PC023 fix`.

## After the tasks (controller)

Whole-branch review; push `develop`; pull request to `main`; CI green including macOS; merge; tag `v0.7.3` on the merge commit; watch the Release workflow; confirm npm and crates.io show 0.7.3 and the published binary serves `/api/distill`; rebuild `target/release`.
