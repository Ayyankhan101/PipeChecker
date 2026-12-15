# Functional terminal UI and ML follow-ups

**Goal** — Give PipeChecker a terminal UI that people use to find, understand and fix problems, not only watch. Separately, test whether a smaller PC006 model can keep the shipped model's recall on unseen providers, and decide whether any failed ML roadmap stage has a new angle worth a pre-registered retry.

**Status at planning time (2026-12-15)** — v0.6.4 is released and `develop` equals `main` at `08588d5`. npm serves 0.6.4. Dashboard and Coverage passed on PR #40. The old `feat/usable-tui` branch and its Codex worktree hold no commits or plan, so the TUI starts from nothing. The three workstreams below are independent: different files, each ends in its own PR.

| Workstream | Touches | Ends in |
| --- | --- | --- |
| A. Functional TUI (`pipechecker tui`) | new `src/tui/`, `src/main.rs`, docs | PR to `main`, release 0.6.5 |
| B. Smaller PC006 model, honest selection | `ml/secrets/`, `ml/results/`, `ml/README.md` | PR with results; shipped model changes only if the gate passes |
| C. Roadmap revisits (graph, duration, artifact ranker) | `docs/ML_ROADMAP.md` | Written gates first; likely "stays closed" |

## Decisions already made

- Scope of "functional" (chosen by the maintainer): browse and detail; fix with preview; suppress and baseline; label secret hits and rescan.
- `pipechecker hack` stays the animated demo, unchanged. The working UI is a **new command, `pipechecker tui`**.
- The maintainer decides before each merge.

## Workstream A. `pipechecker tui`

### Principles

- **Reuse, do not reimplement.** The dashboard already has the operations as library calls: `audit_file` / `audit_content` and `discover_workflows` in `src/lib.rs`, `fix_content` / `fix_file(dry_run)` in `src/fix.rs`, the baseline in `src/baseline.rs`, suppression in `src/suppress.rs`, and `save_label` / `feedback_path` in `src/gui_ops.rs`. The TUI calls them. A behaviour difference between the dashboard, the CLI and the TUI is a bug.
- **Nothing writes without a preview and a confirmation**, and every write makes the same backup the dashboard makes under `.pipechecker-backups/` first.
- **Same ratatui 0.26 and crossterm 0.27 dependencies.** No new crates.
- **Reuse the existing test style**: `TestBackend` frame checks and direct `App::key` tests, as in `src/hack.rs`.

### Screens

1. **Files** (left): discovered workflows, each with a finding count by severity. Enter opens one.
2. **Findings** (centre): sorted by severity, then line. Filter by severity (`1`-`4`), by rule (`/` then code), free-text search.
3. **Detail** (right or bottom): rule, message, severity, `ml_score` when present, the source lines around the finding with the line highlighted, and the fix hint.
4. **Confirm dialog**: shows a unified diff for a fix, or the exact change a suppression makes, with `y` / `n`.
5. **Status bar**: current file, counts, last action and key hints. Narrow terminals collapse to one pane at a time. The 100x34 minimum of the demo does not apply here (target 80x24).

### Keys (first draft)

`↑↓/jk` move, `enter` open, `tab` switch pane, `esc` back, `/` search, `1-4` severity filter, `f` fix preview, `s` suppress, `b` add to baseline, `l` label a PC006 hit (`y` real secret, `n` false alarm), `r` rescan, `e` open the line in `$EDITOR`, `?` help, `q` quit.

### Phases

Each phase is a separate, reviewable commit with its own tests. Stop after any phase if the result is good enough.

- [x] **A1. Read-only browser.** `src/tui/` module with `App`, a files/findings/detail layout and filters. Audits through `audit_file` with the same options as the CLI, so counts match `pipechecker .` exactly. Test: the finding list for each fixture in `tests/fixtures/` equals the CLI JSON, and frames render at 80x24 and 120x40 without panics.
- [x] **A2. Rescan and watch.** `r` rescans. A cheap mtime poll every second rescans the open file and keeps the cursor on the same rule and line when it survives. Test: edit a temp file between ticks.
- [x] **A3. Fix with preview.** `f` builds the fix with `fix_content`, shows the diff, and on `y` writes through the dashboard's backup path. Test: the written file equals `pipechecker fix` output and the backup exists. A declined fix leaves the file byte-identical.
- [x] **A4. Suppress and baseline.** `s` adds the suppression the CLI documents; `b` records the finding in the baseline file and rescans. Test: after each action the finding is gone and the CLI agrees.
- [x] **A5. Label secrets.** `v` (verdict; `l` already moves to the findings pane) on a PC006 finding appends a verdict through `save_label`, so `train-feedback` can use it. Only the masked value is shown or stored, never the raw secret. Test: the feedback file gets one line with no raw value.
- [x] **A6. Polish and release.** Help overlay, `$EDITOR` jump, non-TTY behaviour (print an error and exit 2 like `hack` does), `docs/TUI_GUIDE.md` covering both commands, README table row, changelog, `0.6.5`. Run format, Clippy, the Rust tests, `cargo publish --dry-run`, and a pseudo-terminal smoke test (`script` or `tmux`) that opens the UI, moves, and quits.
- [ ] **A7. Explain (`x`).** A popup with the rule's explanation (the same text as `--explain`, moved into the library). On a PC006 finding it also shows the detector's parts from `secret_model::trace`: network, forest, team head, combined, and the forest's top five reasons. Test: the popup's numbers equal the trace's.
- [ ] **A8. Undo (`u`).** Restore the selected file from `.pipechecker-backups/` with a diff first, a backup of the current file, and the stale-file guard. Covers `f`, `s` and dashboard saves, not `b` or `v`. Needs backup names that cannot collide within one second.
- [ ] **A9. Show hidden (`H`).** Toggle back in what suppression comments, the baseline and rule levels hide, each tagged. CLI output stays byte-identical. On a baselined finding `b` previews removing it from the baseline.
- [ ] **A10. Batch (`S`, `B`).** Silence or baseline every finding of the selected rule in the current file with one preview. Test: exactly those findings disappear.

### Risks

- **Scope creep into the dashboard.** The dashboard is the full editor. The TUI stays a triage tool: no free-form YAML editing, no config editor. Editing goes to `$EDITOR`.
- **Terminal handling.** Raw mode must always be restored, including on panic. Add a panic hook and a test that the restore path runs.
- **Duplicate logic drift.** If a needed operation lives only inside `gui_ops.rs` HTTP handlers, extract it to a shared function in a small preparatory commit, with the dashboard's existing tests (`tests/ui`) as the safety net.

## Workstream B. Smaller PC006 model, selection that cannot leak

### What the first benchmark showed

`ml/secrets/benchmark_light.py` selected the 200-tree forest alone (323 KB against 1,198 KB). It wins validation and test F1 (0.967 and 0.969 against 0.957 and 0.959), but loses unseen-provider recall (0.880 against 0.931) and flags 9 of 2,875 real test values against 4. Selection used validation only, so it could not see the loss.

### Fix the protocol, not the number

Tuning against the unseen-provider split would leak it. Instead:

- [ ] **B1. Provider-grouped validation fold.** Carve a fold from the training providers (each provider held out as a whole) and use it for threshold calibration and eligibility. Add an eligibility floor: fold recall within 0.01 of the shipped pair, and real-value flags per 1,000 no higher than shipped.
- [ ] **B2. Diagnostic only: shipped thresholds.** Score forest-alone at the shipped `0.2 / 0.5` thresholds. Calibration chose `0.4 / 0.4`, which may explain most of the recall gap. Label this run diagnostic; it must not become a selected result.
- [ ] **B3. Read the unseen split once**, at the end, for the final candidates. Report it beside the shipped numbers with the same caveats as `ml/README.md` (31 held-out providers; real-value counts are single digits).

**Gate (written before running):** a candidate replaces the shipped pair only if it is smaller, its unseen-provider recall is within 0.01 of shipped, its real-value flags are no higher, and the Rust golden vectors and the 35 built-in test decisions all pass. Otherwise write it up as a size-versus-recall trade-off and stop. The shipped model stays.

If the gate passes: export with `--export-dir`, rebuild golden vectors, run the PC006 tests, and ship in a separate release the maintainer approves.

## Workstream C. Roadmap revisits

The roadmap's own rule applies: a stage reopens only with something new. For each row, the first deliverable is a short note, not a model.

| Stage | Failed because | What would have to be new | Default |
| --- | --- | --- | --- |
| Graph model (G) | 0.2% error gain (95% -0.9% to +1.3%) on 1,444 workflows | A different target than wall-clock time, for example artifact and cache hand-offs between jobs, where the earlier graph study already saw F1 0.36 to 0.83 | Closed unless a new target and labels exist |
| Job duration | ranks well (Spearman 0.65) but half the jobs are off by more than 2x | Real run-history labels (the shipped timing pilot collects them) instead of config-only features | Closed until the pilot has enough opt-in history |
| Artifact ranker | ties word matching (top-1 0.959 each) on 49 queries in 6 repositories | More repositories and more mismatched names, with mirrors deduplicated | Closed until at least 200 queries from 40 repositories exist |

Deliverable: one short section per row in `docs/ML_ROADMAP.md` saying what is new, the gate written before any data is read, and an explicit "stays closed" if nothing is new. No training runs before that note is agreed.

## Order and ownership

1. A1 to A6 is the main work and the only one users see. Start here.
2. B can run in parallel in its own session. It shares no files with A.
3. C is a short writing task; do it after B so the protocol lessons carry over.

Each workstream opens its own PR from `develop` (or a branch off it) to `main`. No merge happens without the maintainer's go-ahead.

## Done means

- A: `pipechecker tui` triages, fixes, suppresses, baselines and labels with preview and backup; tests pass; docs and release notes written; checked by hand in a real terminal.
- B: gate result recorded in `ml/README.md` and `ml/results/`; shipped model unchanged unless the gate passed.
- C: three roadmap notes merged.
