# Rattle experiment: the secret score in a second compiler

**Result (2026-12-26).** [Rattle](https://github.com/anthropics/rattle) compiled `src/main.rs` and `src/score.rs`
without a single change, with its proof checks on, and the program it built gives the same scores as the shipped Rust
detector on all 635 test cases.

This is an experiment. Nothing here is in the released program: PipeChecker is still built with Rust, and the crate
excludes this folder.

## What the proof-checked build means

`secret_score` in `BUILD.bazel` is built with proofs on (the default of `rattle_binary`). The build log shows
`Checking the verdict of //:secret_score` and ends with `Build completed successfully`.

Rattle's threat model (`rattle/docs/THREAT_MODEL.md`, "What a verified build guarantees") says that, if its trusted
base is correct, every run of a verified executable "has no undefined behavior, for any input and any thread
schedule". In its Rust dialect a bad index, an integer overflow or a division by zero stops the program. Our program
has no contracts, so this safety guarantee is all the verdict covers.

## What it does not mean

- **Not that the scores are right.** We wrote no contracts (`requires`, `ensures`) of our own. The scores are tested
  against the Rust build, not proved.
- **Not that the program never stops early.** A `.rs` root makes the crate unconfined, a panic aborts, and Rattle
  says a verified program can still run out of stack or heap.
- **Not a proof about real hardware.** Rattle's proofs end at a model of x86-64 and Linux, and the step that turns the
  Rust dialect into Rattle is trusted and tested, not specified. See Rattle's own README and threat model.
- **Not a port of the detector.** Only the score (the network and the forest) is here. The exact rules, the
  per-project head and the explanations are not.

## Numbers

One run on one machine (16 cores, x86-64 Linux), Rattle at commit `3237c1496bb7566637d2bacf51c67d8c984d4e56`.

| | Rust (`rustc -O`, 1.99.0-nightly) | Rattle, proofs on | Rattle, proofs off |
|---|---|---|---|
| Build time | not measured | 161 s | 20 s |
| Program size | 4,609,008 bytes | 263,608 bytes | 244,424 bytes |
| Time for the 635 cases | 16 ms | 20 ms | 19 ms |
| Largest difference from the shipped detector | 4.99e-07 | 4.99e-07 | 4.99e-07 |
| Printed scores that differ from the `rustc` build | | 0 of 635 | 0 of 635 |

- The bar was 1e-5. A larger difference would have been a finding, not a tolerance problem.
- 4.99e-07 is the rounding of the printed scores, not a measured difference: the program prints six decimals, so
  this check cannot see below 5e-7. Under `cargo test` the same code is compared in memory, with a bar of 1e-6.
- The 161 s include checking Rattle's own library for the first time; they are not the cost of our two files alone.
- The time for the cases is the mean of 10 runs and includes starting the program and reading the 733 KB weight file.
  It is not a tuned speed comparison. The size difference is partly Rust's standard library and debug symbols.
- A damaged weight file, a missing argument and a line without three fields each end with exit code 2 and the same
  message under both compilers.

## Limits

- The 635 cases are 35 golden cases and 600 generated from a fixed seed. They are not real CI files.
- Rattle is a research preview, runs on x86-64 Linux only, is not maintained and is not security audited. Its compiler took 2 h 16 min to
  build on 16 cores.
- No Rattle-specific code was written, so this says nothing about how hard Rattle's own features are to use.

## Files

| File | What it is |
|---|---|
| `src/score.rs` | The scorer, with no dependencies. `tests/rattle_experiment.rs` pins it to the shipped detector under `cargo test`. |
| `src/main.rs` | `secret-score WEIGHTS < cases.tsv` prints one score per line. |
| `BUILD.bazel` | `secret_score` (proofs on) and `secret_score_unproved`. |
| `build.sh` | Builds with a Rattle checkout and runs `check.sh`. It writes `MODULE.bazel` at build time. |
| `check.sh` | Compares a program's scores with `expected.txt`, bar 1e-5. |

## Run it again

On any machine, write the weight file, the cases and the expected scores:

```bash
RATTLE_FIXTURE_DIR=target/rattle cargo test --test rattle_experiment
```

On x86-64 Linux with a built Rattle compiler (`RATTLE_DIR/build/rattle`), Bazelisk as `bazel` and gcc:

```bash
experimental/rattle/build.sh RATTLE_DIR target/rattle                               # proofs on
TARGET=secret_score_unproved experimental/rattle/build.sh RATTLE_DIR target/rattle  # proofs off
```

Each prints a line such as `635 scores, largest difference 4.99e-07 (line 165), 0 over 1e-05, 0 lines without a pair`.

Design: `docs/superpowers/specs/2026-12-26-rattle-secret-score-experiment-design.md`.
