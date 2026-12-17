# Attack and defend: implementation plan (0.6.8)

Design and pass bars: [`../specs/2026-12-17-attack-and-defend-design.md`](../specs/2026-12-17-attack-and-defend-design.md).
Work on `develop`. Each task ends with its tests passing and a commit.

## Task 1: baseline
- `ml/secrets/baseline_068.py`: score the shipped two-voter detector with the real Rust code on test, unseen
  providers and the real held-out values; write `ml/results/attack_defend_baseline.json`.
- Run `crossprovider.py` for the GitLab and CircleCI counts.

## Task 2: explanation
- `ml/secrets/explain_eval.py`: the planted-token hit rate, current method against the window method.
- `src/auditors/secret_model.rs`: `explain_positions(key, value, where) -> Vec<f32>` (window 4, mean drop), tested.
- `src/gui/index.html`, `site/model.js`, `site/app.js`: window method for typed values.
- `src/tui/mod.rs`: heat strip in the `x` view, positions only, with a test that no value character appears.

## Task 3: character network
- `ml/secrets/charcnn.py`: model, training (hard-negative mining as in `train.py`), five seeds, export of seed 0 to
  `src/ml/secret_chars.json`, golden vectors in `tests/data/chars_golden.json`.
- `src/auditors/char_model.rs`: forward pass in plain Rust; golden test.
- `ml/secrets/charcnn.py`: apply the bars; write `ml/results/char_model.json`.
- If it passes: `secret_model::score` averages three logits; `Trace` gains the third score.

Outcome: the bars failed, so no `char_model.rs` was added and `charcnn.py` does its own judging.

Not done: the Evidence page is unchanged (no `proof.json` rebuild), and no golden file ties the live page's unsure mark to the Rust one; both read the band from `secret_trees.json`.

## Task 4: attacker
- `examples/secret_eval.rs` already scores records line by line; the attacker drives it.
- `ml/secrets/attacker.py`: moves, evolution, random-search control, the plain unwrap rule.
- Retrain the voters on disguised training positives; re-judge with all bars; keep the old weights if a bar is missed.

## Task 5: unsure
- `ml/secrets/conformal.py`: calibration split, class-wise thresholds, coverage on test, comparison with the margin.
- Thresholds stored beside the forest; `secret_model::is_unsure(score)`.
- Dashboard `unsure` queue and tag, live page, `x` view.

## Task 6: interfaces and evidence
- Dashboard trace and terminal `x` view show three votes; `site/build.mjs`, `dump_site_golden.rs`,
  `tests/ui/site-model.test.mjs` cover the third model; `ml/dashboard/make_proof.py` refreshes the evidence panel.

## Task 7: documents and version
- README, `docs/ML_SECRET_DETECTOR.md`, `ml/README.md`, `docs/ML_ROADMAP.md`, `docs/START_HERE.md`,
  `docs/PACKAGE_README.md`, site copy, `--explain PC006`, `CHANGELOG.md`.
- Version 0.6.8 in `Cargo.toml`, `Cargo.lock`, `package.json`.

## Task 8: verify and open the pull request
- `cargo fmt --check`, `cargo clippy`, `cargo test`, UI and site tests, `node site/build.mjs`.
- Pull request `develop` to `main`. Merging and tagging need the owner's approval.

## Rules
- A missed bar is reported and that part does not ship.
- No tuning on the test split. Seed 0 ships.
