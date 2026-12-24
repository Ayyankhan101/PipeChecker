# Calm style and plain words Implementation Plan

> **For agentic workers:** carry out the two tasks in order, one commit each. Steps use checkbox (`- [ ]`) syntax.

**Goal:** Make the dashboard friendlier: a calm visual style everywhere, and plain words in the experiment dialog.

**Architecture:** Only `src/gui/index.html` changes behaviour or look. It is compiled into the binary, so rebuild before testing.

**Tech Stack:** HTML, CSS and plain JavaScript; Playwright tests in `tests/ui`.

**Spec:** the Design section below. It was chosen from a live preview of four looks (current, calm, friendly, bold): calm, with plain wording.

## Design

Calm style: neutral background, white cards with a soft shadow, indigo accent, more space, underlined tabs. System fonts only. Light and dark. Plain words replace machine-learning jargon in labels and short sentences; the proof of how the model was trained (formula, code, commands, results table) keeps its exact terms.

The preview's larger type and padding push the big-model part of Try it 87 px below the fold at 1440x900. So the experiment dialog keeps today's text size, line height and padding, and takes the colours, shapes, shadows and tabs.

## Global Constraints

- No new dependencies, web fonts or external requests. The Content-Security-Policy in `src/gui.rs` does not change.
- Text contrast is at least 4.5:1 in light and in dark.
- The existing layout checks at 1440x900 and 390x844 keep passing: no horizontal scroll, and on Try it the big-model part stays above the fold at 1440x900. Do not loosen them.
- Numbers and limits stay true. Exact parameter counts stay in the Explanation tab. The "experiment, not used by `pipechecker why`" statements stay.
- Every existing behaviour check stays in the tests. Only expected wording changes.
- No version bump. CHANGELOG text goes under `[Unreleased]`; the `[0.7.3]` section does not change.
- Work on `develop`. Do not push, tag, merge or publish. No person's name, e-mail or token-shaped string in committed files.

## Review Focus

- At 1280x720 and 390x844 the larger type must not cause horizontal scroll or cut off a label.
- In dark mode every reworded box stays readable, including the Teach it sliders and the amber score box.
- With no text counted, neither the screen nor a screen reader shows a bare dash for the clue count.
- While the label-weight slider is dragged it keeps its width.
- Replay, Step, reopening the dialog and reduced motion behave as before.

---

### Task 1: Calm style

**Files:**
- Modify: `src/gui/index.html` (the `<style>` block)
- Test: `tests/ui/style.test.mjs` (new, using `tests/ui/harness.mjs` like the other test files)

- [ ] **Step 1: Write the failing test.** In light and in dark (`colorScheme`), read the custom properties from the root element. Assert `--accent` is `#4338ca` (light) and `#a5b4fc` (dark), and a WCAG contrast of at least 4.5 for `ink/bg`, `ink/panel`, `muted/bg`, `muted/panel`, `muted/code`, `accent/panel`, `on/accent`, `bad/bad-bg`, `ok/ok-bg`, `warn/warn-bg` (foreground/background). Run `npm test` in `tests/ui`; expect the new test to fail on the accent.
- [ ] **Step 2: Set the colour tokens** in `:root` and in both dark blocks, and `--r:14px`.

| token | light | dark |
|---|---|---|
| bg | #f6f7f9 | #0f1115 |
| panel | #ffffff | #171a21 |
| ink | #111827 | #e8eaef |
| muted | #4b5563 | #a2a9b8 |
| line | #e3e6eb | #2a2f3a |
| accent | #4338ca | #a5b4fc |
| on | #ffffff | #1e1b4b |
| bad / bad-bg | #b91c1c / #fef2f2 | #fca5a5 / #3b1719 |
| ok / ok-bg | #047857 / #ecfdf5 | #6ee7b7 / #0f2e24 |
| warn / warn-bg | #92400e / #fffbeb | #fcd34d / #33260b |
| code | #f1f3f6 | #11141a |

- [ ] **Step 3: Change these rules** (edit the existing rules, so later, more specific rules such as `.dloss` and `#distill .dnode.now` still win):

| selector | values |
|---|---|
| body | `font-size:clamp(14px,1.12vw,16px)`, `line-height:1.55`, `gap:14px` |
| .panel | `box-shadow:0 1px 2px rgba(16,24,40,.06),0 6px 16px rgba(16,24,40,.06)` |
| .frow | `padding:11px 14px`, `gap:4px` |
| .vr | `padding:13px 16px`, `gap:7px` |
| .sh | `padding:12px 14px` |
| .btn | `font-weight:600`, `border-radius:10px`, `padding:.5em 1.1em` |
| .icon | `border-radius:10px` |
| dialog | `border-radius:18px`, `box-shadow:0 30px 60px rgba(0,0,0,.28)` |
| .dlg header | `padding:16px 22px` |
| .dlg .in | `padding:14px 22px` |
| .tabs button | no border except `border-bottom:3px solid transparent`, `border-radius:0`, `font-size:1em`, `padding:.2em`, `margin-right:14px`; selected: `border-bottom-color:var(--accent)`, `color:var(--accent)`, `font-weight:700`, no box-shadow |
| .dnode | `border-width:1px`, `background:var(--panel)`, `box-shadow:0 1px 3px rgba(16,24,40,.10)` (padding unchanged) |
| .dbar i | `border-radius:999px` |

- [ ] **Step 4: Keep the experiment dialog compact.**
  - `#distill{font-size:clamp(13px,1.05vw,16px);line-height:1.4}`
  - `#distill .dlg header,#distill .dlg .in{padding:12px 16px}`, placed before the `@media(max-width:600px){#distill .dlg .in{padding:10px}` rule so the narrow rule still wins.
  - `gap:5px` (today 8px) in the `#distill #tryBody` rule and the `#useView,#teachView` rule.
- [ ] **Step 5: Run** `cargo build`, then `npm test` in `tests/ui`. Expect all tests to pass, including the layout checks.
- [ ] **Step 6: Commit** `feat: give the dashboard a calmer style`.

### Task 2: Plain words in the experiment dialog

**Files:**
- Modify: `src/gui/index.html` (the `#tryNote` paragraph and the functions `dNet`, `dFlow`, `dSteps`, `dPick`, `dBuild`, `tDraw`, `tRun`, `tBig`, `tBuild`, `tShow`, `tLoad`, `tTeachBuild`)
- Modify: `docs/DEMO.md` (lines 27 and 29: step 9 and its Try it paragraph), `CHANGELOG.md` (`[Unreleased]`, under Changed)
- Test: `tests/ui/testvalue.test.mjs`, `tests/ui/distill.test.mjs`

- [ ] **Step 1: Change the tests.**
  - Expected wording follows the tables below.
  - The `#tryBig` check that looks for the exact teacher count (testvalue.test.mjs, "the big model part lacks") looks for `about {round(parameters/1e6)} million learned numbers` instead.
  - Add to `distill.test.mjs`: the Explanation tab shows both exact parameter counts.
  - Add to `testvalue.test.mjs`:
    - before a run and after an edit, `#tryLit` reads `none counted yet` and the slot drawing's `aria-label` is `No clues counted yet`;
    - below label weight 1 the column 3 sub-line reads `compared with 2, softened the same way`, at 1 it reads `only the expected answer counts now`;
    - at 1440x900, `#tA` is at least 100 px wide and equally wide at 0.85 and at 0.9.
  - Run `npm test`; expect these to fail.
- [ ] **Step 2: Apply the copy.** `…` marks text that stays as it is. Values in `{}` are the ones already computed.

Try it, Run it:

| now | new |
|---|---|
| Research experiment: both models missed their quality gates. … | Research experiment: neither model passed its quality check. … |
| Small model (student), running here | Small model, on your computer |
| about {2.1}M parameters ({2,098,312}) | about {2.1} million learned numbers |
| {16,384} slots | Clues from your text |
| {n} lit by this text | {n} found in your text |
| (the same line when nothing was counted) | none counted yet |
| (new small line under it) | every word, word pair and 3-character piece counts |
| aria: {n} of {16,384} slots lit | {n} of {16,384} clue slots filled |
| (the same label when nothing was counted) | No clues counted yet |
| {128} hidden units | Its thinking |
| aria: {128} hidden units: the brighter, the more active | {128} inner units: the brighter, the busier |
| {8} failure kinds | Its answer |
| Unsure. Best guess {kind} {p}, under its {bar} bar from validation. | Not sure. Best guess: {kind}, {p}. It answers only at {bar} or more. |
| {kind} {p}: the experiment's answer, not pipechecker why's. | Answer: {kind}, {p}. This is the experiment, not pipechecker why. |
| Nothing to count in that text. | No clues found in that text. |
| Big model (teacher), {name} | Big model, the teacher |
| about {125}M parameters ({124,651,784}) | about {125} million learned numbers |
| Recorded answer, mean of {3} runs | Recorded answer, average of {3} runs |
| Cannot read new text here: its fine-tuned weights were not saved. | Cannot read new text here: its learned numbers were not saved. |

If the new small line under the clue count makes the fold check fail, put that sentence in the slot drawing's `<title>` element instead and say so in the report.

Try it, Teach it:

| now | new |
|---|---|
| aria: The big model's answer, softened, and the toy's answer | The big model's answer, made less certain, and the practice model's answer |
| 1 Big model says | 1 Big model's answer |
| 2 Softened, T | 2 Made less certain |
| 3 Toy small model | 3 Practice model |
| compared with 2 after the same softening | label weight below 1: compared with 2, softened the same way |
| (the same sub-line when label weight is 1; `tShow` switches it) | only the expected answer counts now |
| Label (AI-assigned in the presets) | Expected answer (chosen by an AI in the examples) |
| no label (unlabelled log) | none (a log with no expected answer) |
| beside the sliders: a = {a} and T = {T} | the number alone: {a} and {T} (narrow the `.tdial b` minimum width to match) |
| slider ends: teacher / label | big model / expected answer |
| aria: a: how much the label counts, against the teacher | Label weight: how much the expected answer counts against the big model |
| aria: T: how much the answer is softened | Softness: how much the answer is made less certain |
| loss {value} | mismatch score {value} |
| The teacher counts for nothing and there is no label: nothing to learn. | The big model counts for nothing and there is no expected answer: nothing to learn. |
| … This is a toy: 8 adjustable scores stand in for the small model. The loss is the one used in training, without its class weights. | … This is a toy: 8 numbers you can watch stand in for the small model. The mismatch score is the one used in training, without extra weight for rare kinds. First slider: how much the expected answer counts. Second slider: how much the big model's answer is made less certain. |
| recorded teacher answer: {project} | recorded answer of the big model: {project} |

Explanation:

| now | new |
|---|---|
| … it uses rules and linear models. … | … it uses fixed rules and simpler models. … |
| … Both models missed their quality gates. … | … Neither model passed its quality check. … |
| … its own 64-neuron network and 200 trees … | … its own 64-neuron network and 200 decision trees … |
| Logs the student learned from | Logs the small model learned from |
| The {n} unlabelled logs, the part only the teacher could teach, are not shown. | {n} more logs had no expected answer, so only the big model could teach them. They are not shown. |
| Training log: the teacher was fine-tuned on this very log, so it looks better here than on new logs. | Training log: the big model learned from this very log, so it looks better here than on new logs. |
| Big model (teacher) / Small model (student) (branch heads) | Big model, the teacher / Small model, the student |
| about {125}M parameters ({124,651,784}) | about {125} million learned numbers ({124,651,784}) |
| reads the text itself, all of it (limit {512} tokens) | reads the whole text (up to {512} word pieces) |
| {16,384} hashed word and character features | {16,384} clue slots |
| counted from the same excerpt. This is all the student reads. | counted from the words and letters of the same text. The small model sees only these counts. |
| {8} probabilities | {8} chances, one per kind |
| mean of {3} training runs | average of {3} training runs |
| about {2.1}M parameters ({2,098,312}) | about {2.1} million learned numbers ({2,098,312}) |
| drawing labels: {16,384} inputs / {128} hidden / {8} outputs | {16,384} clue slots / {128} inside / {8} answers |
| drawing aria: … inputs, … hidden units, … outputs, fully connected. Only a few inputs and hidden units are drawn. | … clue slots, … inner units, … answers, all connected. Only a few of the slots and units are drawn. |
| Softened, T = {T} | Made less certain (softness {T}) |
| what the student is taught to match | what the small model learns to copy |
| The student's answer | The small model's answer |
| seed {s}, the one picked on validation | one training run (seed {s}), picked on separate check logs |
| Label: {label} | Expected answer (label): {label} |
| AI-assigned, from a different excerpt of this log, … | Chosen by an AI from a different part of this log, … |
| Loss, training only | Mismatch score, used only in training |
| … × match the softened teacher (flow box only) | … × match the big model's softened answer |
| training is over: the student answers alone | training is over: the small model answers alone |
| No loss is computed and nothing is adjusted. | No mismatch score, and nothing is changed. |
| adjusts the student's weights | changes the small model's numbers |
| Outlined row: the label | Outlined row: the expected answer (label) |
| Step 1: One log excerpt is the input to both models. | Both models get the same piece of a log. |
| Step 2 | The big model reads the text itself. The small model only sees clue counts taken from it. |
| Step 3 | The big model gives {8} chances, one per kind. The small model feeds its clues into its own network. |
| Step 4 | The big model's answer is made less certain. The small model gives its own answer. |
| Step 5, training log | While training only: the mismatch score compares the small model's answer with the expected answer and with the big model's softer one. |
| Step 5, new log | Neither model trained on this log, so there is no mismatch score. |
| Step 6, training log | The mismatch score changes the small model's numbers. The big model's answers are never part of the small model's input. |
| Step 6, new log | The small model answers alone. Nothing is changed. |
| (new first line under "Did it work?") | In short: the big model's help may have made the small model a little better, but that is not certain. Neither model passed its quality check, so pipechecker why uses neither. |

The "How it was trained" section, the code listings, the commands, the results table and its notes do not change.

- [ ] **Step 3: Update `docs/DEMO.md` lines 27 and 29** to the new labels, and add one `[Unreleased]` Changed line to `CHANGELOG.md` for both tasks.
- [ ] **Step 4: Run** `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked`, `cargo build`, then `npm test` in `tests/ui`, then `cargo package --locked` after the commit. Expect all to pass.
- [ ] **Step 5: Commit** `feat: use plain words in the experiment dialog`.
