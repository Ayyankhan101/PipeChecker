# "Try it" Tab Implementation Plan

> Update 2026-12-24: 0.7.3 was released without this tab; its CHANGELOG entries are under [Unreleased] and it ships in a later release.

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add a second, graphical tab to the experiment dialog: a typed value runs through the small model, and a big-model answer set by the user teaches a toy small model.

**Architecture:** The student's int8 weights become an embedded data file; a small Rust forward pass over the existing `why` featuriser serves `POST /api/student`; the page (still one offline file) draws the result. The teaching view is arithmetic in the page with the training loss.

**Tech Stack:** Rust (no new crates), plain JS and SVG in `src/gui/index.html`, the Python export script, `node --test` with Playwright in `tests/ui`.

**Spec:** the Design section below. The Global Constraints of `docs/superpowers/plans/2026-12-23-distillation-view.md` still apply unless a line here replaces them.

## Design

Request (paraphrased): a concise, graphical, animated way to enter a value and see how the big model works, what it passes to the small model, and how the small model answers. The explanation view stays.

The tab is called **Try it**: "Test a value" already names the secret panel.

Approaches considered: (A) a live small model: true, but the big model cannot join. (B) sliders for the big model's answer: shows distillation, with invented numbers. (C) both, with a switch. **Chosen: C.**

Two limits shape it. The fine-tuned teacher weights were never saved, so the teacher cannot read new text. The teacher passes something to the student only during training.

```
[ Explanation ] [ Try it ]                                          ( Run it | Teach it )

RUN IT
  [ your log line ............................ ] [Run]     example lines · recorded logs
  Big model    text → 12 layers → 8 scores       recorded answer for recorded logs, else "cannot read new text"
  Small model  text → ▦ 16,384 slots → ○ 128 units → ▇ 8 answers       live

TEACH IT            1 big model says   ⇢   2 softened (T)   ⇢   3 toy small model
  one row per kind     slider + %              bar + %              bar + % (moves as it learns)
  label ▾            a ──●──    T ──●──    loss 1.234    [Teach] [Step] [Reset]
```

## Global Constraints

- Every number on screen is computed from the input, read from `/api/distill`, or set by the user and labelled as theirs.
- The teacher is never shown answering typed or edited text. Its answers appear only for the five recorded excerpts, unchanged, marked "recorded".
- `pipechecker why` never calls the student; its output does not change.
- Wording: the student is in the program only for this tab, and `why` does not use it. Never say "not shipped" or "not in the program" about the student. The teacher is still not in the program.
- Offline page, one file, no new dependency (Rust or npm), Content-Security-Policy unchanged.
- Typed and log text enters the page only through `textContent`, `h()` or `.value`, never `innerHTML`.
- `/api/student` takes at most 4,000 characters. The text is not stored or logged.
- LogChunks excerpts: the credit line (title, creators, DOI, licence, changes) is visible in any view that shows an excerpt.
- 390 px wide without horizontal scrolling, keyboard operable, `prefers-reduced-motion` respected, light and dark.
- At 1440×900, "Run it" and "Teach it" each show their controls and result without scrolling (the credit line may scroll).
- Keep the dialog's existing look: its CSS variables, `.dnode`, `.dbar`, amber for training only. Little text; the drawing carries the meaning.
- Version stays 0.7.3. `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked`, `npm test` in `tests/ui` and `cargo package --locked` pass.
- The repository is public: no verbatim user text, no e-mail or token-shaped strings in committed files.
- Implementers commit on `develop` and do not push, tag, merge or publish.

## Review Focus

- Empty, whitespace-only or uncountable input (`!`): says there is nothing to count; no confident answer.
- A paste over 4,000 characters: a clear message, no freeze.
- Run or Teach pressed again, or a tab or mode switch, while an animation runs: no stale bars, no stray timers.
- All sliders zero, `a` = 0 or 1, `T` = 1 or 5, "no label": no `NaN` anywhere.
- HTML or non-English text: shown as text, featurised exactly as the training script does.

---

### Task 1: Live student model, endpoint and honest wording

**Files:**
- Modify: `ml/why/export_distill.py` (write the weight file; add `teacher.layers` from `ml/data/why/codebert/config.json` `num_hidden_layers`)
- Create (generated): `src/ml/why_student.bin`
- Create: `src/why/student.rs`; Modify: `src/why/mod.rs` (`pub(crate) mod student;`)
- Modify: `src/gui.rs` (route, 405 list, tests), `src/gui_proof.rs` (doc comment on `distill()`)
- Regenerate: `src/gui/distill.json`
- Wording: `src/gui/index.html` (title, banner), `tests/ui/distill.test.mjs`, `README.md`, `docs/PACKAGE_README.md`, `docs/DEMO.md` (step 9), `CHANGELOG.md` `[0.7.3]`, `ml/README.md`

**Interfaces (Produces):**
- `pub(crate) struct Prediction { pub probabilities: [f32; 8], pub hidden: Vec<f32>, pub features: Vec<usize> }` (`hidden` has 128 values after ReLU)
- `pub(crate) fn predict(text: &str) -> Option<Prediction>`: `None` when `text.trim()` is empty or `model::features` returns nothing; otherwise featurises `text` exactly as given, not trimmed
- `src/ml/why_student.bin`, seed `shipped` of `student.npz` (write each array with `np.ascontiguousarray(x).astype(dtype).tobytes()`), little-endian, in this order: `q1` 16384×128 `int8` (row = feature), `s1` 128 `f32`, `b1` 128 `f32`, `q2` 128×8 `int8` (row = hidden unit), `s2` 8 `f32`, `b2` 8 `f32`: 2,099,264 bytes. Forward pass as `predict_student` in `ml/why/train_small.py`.
- `POST /api/student` `{"text": string}` → 200 `{"kinds": [...], "probabilities": [8] | null, "hidden": [128] | null, "features": [indices < 16384]}`; non-string or missing text → 400; more than 4,000 characters (`chars().count()`) → 400; errors use the existing `Response::error` shape
- `distill.json` gains `teacher.layers` (12) and `student.threshold` (the `threshold` of `student.npz`, 0.3883: the lowest confidence at which the answered validation logs were 85% right)

- [ ] **Step 1: Write the failing tests** in `src/why/student.rs`

```rust
#[test]
fn matches_the_recorded_run() {
    let doc: serde_json::Value = serde_json::from_str(include_str!("../gui/distill.json")).unwrap();
    for e in doc["examples"].as_array().unwrap() {
        let p = predict(e["excerpt"].as_str().unwrap()).unwrap();
        for (got, want) in p.probabilities.iter().zip(e["student"].as_array().unwrap()) {
            assert!((f64::from(*got) - want.as_f64().unwrap()).abs() < 1e-4, "{}", e["id"]);
        }
    }
    assert_eq!(serde_json::json!(super::model::META.kinds), doc["kinds"]);
}

#[test]
fn matches_the_training_script_on_typed_text() {
    // Expected values computed with ml/why/features.py and student.npz, 2026-12-24.
    for (text, count, want) in [
        ("FAILED tests/test_login.py::test_bad_password - assert 200 == 401", 74,
         [0.14672, 0.00865, 0.01898, 0.00521, 0.03682, 0.75638, 0.01824, 0.009]),
        ("Ünïcode ✓ ERROR at line 42: héllo", 54,
         [0.10192, 0.1218, 0.07751, 0.13928, 0.19653, 0.09898, 0.18413, 0.07985]),
    ] {
        let p = predict(text).unwrap();
        assert_eq!((p.features.len(), p.hidden.len()), (count, 128));
        for (got, want) in p.probabilities.iter().zip(want) {
            assert!((got - want).abs() < 1e-4, "{text}: {:?}", p.probabilities);
        }
    }
}

#[test]
fn nothing_to_count_has_no_answer() {
    for text in ["", "   \n ", "!"] {
        assert!(predict(text).is_none(), "{text:?}");
    }
}
```

In `src/gui.rs` tests, `runs_the_small_model_on_typed_text`: POST `{"text":"FAILED tests/x.py - assert 1 == 2"}` → 200 and the body has `"probabilities":[`; POST `{"text":"!"}` → 200 with `"probabilities":null` and `"features":[]`; POST `{"text":5}` → 400; POST 4,001 `a` characters → 400; GET `/api/student` → 405.

- [ ] **Step 2: Run them and see them fail** — `cargo test --locked student` and `cargo test --locked runs_the_small_model` (compile errors count).
- [ ] **Step 3: Implement.** The export writes the file from the same `m` arrays it already scores with; `python3 -I ml/why/export_distill.py`; `include_bytes!("../ml/why_student.bin")` typed `&[u8; 2_099_264]`.
- [ ] **Step 4: Check the export is reproducible.** Run it twice: the second run changes nothing (`git status --short`). The only new content in `distill.json` is `teacher.layers` and `student.threshold`.
- [ ] **Step 5: Update the wording.** Dialog title: `Experiment, not used by pipechecker why: a big model teaching a small one`. Banner, with the bold lead kept: **Research experiment.** `pipechecker why` does not use it: it uses rules and linear models. This explanation is a recorded run (trained {trained}, scored {scored}) and nothing in it runs live. Both models missed their quality gates. The big model is not inside this program; the small one is, only so that the Try it tab can run it. The secret check uses its own 64-neuron network and 200 trees and never used this big model. Update the assertions in `distill.test.mjs` to match. Fix the comments that become false (`src/gui/index.html` above `DSTEPS`: "Nothing here runs a model"; `ml/why/export_distill.py` where the seed is read: "neither model is in the product"). In the documents, replace every claim that neither model is in the program or ships with the wording rule in Global Constraints; in `ml/README.md` say the export also writes `src/ml/why_student.bin`, and that the file holds no CodeBERT weights: the student has its own, learned from CodeBERT's probabilities and the labels. Check the documents for a stated binary or package size and correct it if the new file changes it.
- [ ] **Step 6: All checks** in Global Constraints. Report the `.crate` size from `cargo package --locked`.
- [ ] **Step 7: Commit** `feat: run the experiment's small model in the dashboard`

---

### Task 2: Tabs and the "Run it" view

**Files:**
- Modify: `src/gui/index.html`
- Create: `tests/ui/testvalue.test.mjs` (same harness style as `distill.test.mjs`)

**Interfaces:**
- Consumes: `POST /api/student` (Task 1); `/api/distill` (`kinds`, `teacher.{parameters,layers,max_tokens,seeds}`, `student.{layers,threshold}`, `examples[].{id,project,group,excerpt,teacher,student,label}`, `source`); existing `h`, `se`, `api`, `dBars`, `dNum`, `reduce`
- Produces (ids Task 3 builds on): tablist `#dTabs` with `#dTabExplain` ("Explanation", selected on open) and `#dTabTry` ("Try it"), panels `#distillBody` and `#tryBody`; mode switch `#tryMode` with `#tryUse` ("Run it", default) and `#tryTeach` ("Teach it"), panels `#useView` and `#teachView` (Task 2 leaves `#teachView` empty)

**Behaviour:**
- Top of `#tryBody`, seen in both modes, one line `#tryNote`: `Research experiment: both models missed their quality gates. pipechecker why uses neither.`
- `#tryText` textarea, `#tryRun`; Enter runs (not while `isComposing`), Shift+Enter makes a new line. The value is sent as it is, not trimmed. More than 4,000 characters (`[...value].length`) says so without a request.
- `#tryChips`, four example lines, each runs on click: `FAILED tests/test_login.py::test_bad_password - assert 200 == 401` + newline + `1 failed, 41 passed`; `error[E0308]: mismatched types` + newline + ``error: could not compile `app` due to previous error``; `npm ERR! 404 Not Found - GET https://registry.npmjs.org/left-pad-x`; `hello, how are you?`. No chip claims to be right or wrong.
- `#tryRecorded`: the five recorded logs by project; a click puts the excerpt in the textarea unchanged, scrolls it to the end and runs.
- `#tryBig`: a small drawing (text → `layers` layers → 8 scores) with the parameter count. When the textarea equals a recorded excerpt: `dBars` with `data-bars="big"` headed `Recorded answer, mean of 3 runs` (the number is `teacher.seeds`), plus `Both models were trained on this log.` when the example's `group` is `training`, or `Neither model was trained on this log.` when it is `unseen`. Otherwise the drawing is dimmed with: "Cannot read new text here: its fine-tuned weights were not saved." Editing the text returns to this state.
- `#trySlots`: SVG with one `rect.lit` per returned feature, at column `i % 128`, row `floor(i / 128)`, visible dot size. `#tryHidden`: 128 SVG circles, `fill-opacity` = `min(1, value / 0.8)`, a fixed scale so that input the model barely reacts to looks dim. `data-bars="live"`: `dBars` of the live answer.
- `#trySay` (`aria-live="polite"`): `{kind} {pct}: the experiment's answer, not pipechecker why's.` Below `student.threshold`: `Unsure. Best guess {kind} {pct}, under its {threshold as %} bar from validation.` No countable text: `Nothing to count in that text.` A server error: its message. In both cases the bars and dots are cleared.
- Animation: slots, hidden units, then answers appear one after another (about 350 ms apart) with a moving connector; reduced motion shows all at once; a new run cancels the old one, and a late reply to an older request paints nothing. Closing the dialog (Escape or the button) stops every timer in it, the explanation's `dTimers` included.
- The credit line from `source` sits at the bottom of the tab.
- Tabs and the mode switch follow the ARIA tab pattern (arrow keys, `aria-selected`).

- [ ] **Step 1: Write the failing tests** in `testvalue.test.mjs`, one `it` each:
  - `explanation is the default tab and is unchanged` (`#distillBody` visible, `#tryBody` hidden)
  - `a typed line runs the small model` (bar percentages equal `dPct` of a direct `/api/student` call; `rect.lit` count equals `features.length`; 128 circles)
  - `changing the value changes the dots and the bars`
  - `the big model never answers typed text` (no `[data-bars=big]`, note visible)
  - `a recorded log shows the recorded big answer, and the live small answer equals the recorded one` (the textarea value sent to `/api/student` returns `examples[].student` within 1e-4, for all five)
  - `editing a recorded log removes the big answer`
  - `nothing to count, too long and server errors clear the drawing`
  - `HTML in the input stays text`
  - `a second run during the animation leaves no stale stage`
  - `a late reply to an older request paints nothing` (delay the first `/api/student` with `page.route`)
  - `the gate line is visible in both modes`
  - `a low confidence says unsure` (`hello, how are you?`)
  - `closing the dialog stops the timers`
  - `arrow keys switch tabs, Enter runs, Shift+Enter does not`
  - `reduced motion shows every stage at once`
  - `no horizontal overflow at 390 px; input and answers fit at 1440x900`
- [ ] **Step 2: See them fail** — `cargo build && cd tests/ui && node --test testvalue.test.mjs`
- [ ] **Step 3: Build the tabs and the view.** Stage reveal may reuse the `.lit` class idea of the explanation flow.
- [ ] **Step 4: Run the tests and `npm test`; look at the view** at 1440×900 and 390×844 in light and dark, save screenshots to the scratchpad path given in the dispatch.
- [ ] **Step 5: Commit** `feat: add the Try it tab with a live small model`

---

### Task 3: The "Teach it" view

**Files:**
- Modify: `src/gui/index.html`, `tests/ui/testvalue.test.mjs`, `docs/DEMO.md` (step 9 walk-through), `CHANGELOG.md` `[0.7.3]`, `README.md` (dashboard paragraph)

**Interfaces:**
- Consumes: `#teachView`, `#tryMode` (Task 2); `/api/distill` (`kinds`, `student.{a,temperature}`, `examples[].{project,teacher,label}`, `source`)
- Produces page functions (plain top-level `function`s, tests call them): `tProbs(sliders) -> p`, `tSoft(p, T) -> q`, `tLoss(z, p, {label, a, T}) -> number`, `tStep(z, p, {label, a, T, lr}) -> z`; `label` is a kind index or `null`

**The math (exact):**
```
p      = s / Σs, uniform when Σs = 0, then floored at 1e-9
q      = p^(1/T) / Σ p^(1/T)
p1     = softmax(z)          pT = softmax(z / T)
loss   = (label ≠ null ? a · −ln p1[label] : 0) + (1 − a) · T² · Σ q · ln(q / pT)
grad   = (label ≠ null ? a · (p1 − onehot(label)) : 0) + (1 − a) · T · (pT − q)
z     := z − lr · grad,   lr = label ≠ null ? 1.5 : 1.5 / max(1 − a, 0.05)
Teach  : from the current z, one step per 60 ms, until max |Δp1| < 2e-4 or 200 steps
```

**Behaviour:**
- Rows, one per kind: kind, `input[type=range]` 0–100 with `step="any"` (`aria-label` = kind) with its share `p`, softened bar and `%` (`q`), small model bar and `%` (`p1`). Column heads `1 Big model says`, `2 Softened, T`, `3 Toy small model`, joined by amber arrows. The third column is never called the small model: the real one answers in "Run it".
- `#tPresets`: the five recorded answers (label = the example's label). Until a slider moves, `p` is the recorded `teacher` array itself; the sliders only show it (`value` = `p` × 100). The view opens with the first one loaded. `#tSource` reads `recorded teacher answer: {project}`, or `your numbers` after any slider move.
- `#tLabel`, shown as `Label (AI-assigned in the presets)` (eight kinds and `no label (unlabelled log)`), `#tA` 0–1 step 0.05 (default `student.a`), `#tT` 1–5 step 0.5 (default `student.temperature`), `#tTeach`, `#tStepBtn`, `#tReset`, `#tLoss` (3 decimals).
- The small model starts flat (`z` = 0). Changing a slider, preset, label, `a` or `T` stops Teach and resets it.
- With no label and `a` = 1 say: `The teacher counts for nothing and there is no label: nothing to learn.`
- Caption, exact: `Training is the only time the big model passes anything to the small one. This is a toy: 8 adjustable scores stand in for the small model. The loss is the one used in training, without its class weights.`
- Reduced motion: Teach jumps to the final state. The credit line stays visible below (the presets are LogChunks logs).

- [ ] **Step 1: Write the failing tests**, one `it` each:
  - `softened bars follow p^(1/T)` (compare with the formula; at `T` = 1 softened equals the slider shares; with each preset at `T` = 2, `tSoft` equals `examples[].soft` within 1e-4)
  - `the step follows the loss` (in `page.evaluate`, `(z − tStep(z, …, lr 1)) ` equals a finite-difference gradient of `tLoss` within 1e-4, with and without a label)
  - `teach lowers the loss; with a = 0 the small model reaches the big model's answer` (each kind within 0.01)
  - `with a = 1 the small model goes to the label` (label probability > 0.95)
  - `no label and a = 1 says there is nothing to learn`
  - `extremes stay finite` (all sliders at zero, `T` = 5, `a` = 0 and 1: no `NaN` in the view)
  - `a preset loads the recorded answer and label; moving a slider marks the numbers as yours and resets the small model`
  - `switching mode or tab stops Teach`
  - `reduced motion, 390 px and 1440x900`
- [ ] **Step 2: See them fail** — `cargo build && cd tests/ui && node --test testvalue.test.mjs`
- [ ] **Step 3: Build the view.**
- [ ] **Step 4: Update the documents:** CHANGELOG lists the tab with both modes and their limits; DEMO step 9 gets a short walk-through (Try it: run a line, then Teach it with `a` = 0).
- [ ] **Step 5: All checks** in Global Constraints; screenshots of "Teach it" at 1440×900 and 390×844, light and dark.
- [ ] **Step 6: Commit** `feat: add the Teach it view to the experiment dialog`
