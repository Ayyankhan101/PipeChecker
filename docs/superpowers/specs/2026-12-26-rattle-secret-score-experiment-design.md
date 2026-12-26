# Rattle experiment: the secret detector's score, in Rattle (design)

Approved by the user on 2026-12-26 ("way 1": score only).

## Intent

The user wants to try Rattle (github.com/anthropics/rattle, a research preview) on PipeChecker. A full port is not
possible today: Rattle has no package manager, so there is no YAML reader, no regular expressions and no JSON reader,
and it produces programs for x86-64 Linux only. The user chose a Linux-only experiment beside the Rust build.

This experiment answers one question: can the learned part of PC006 (feature hashing, the 64-unit network, the
200-tree forest) run as a Rattle program and give the same scores as the Rust build?

## Goals

- A small Rattle program, `secret-score`, in `experimental/rattle/`. It reads cases (where, key, value) and prints one
  score per case, from the same weights as the Rust build (`src/ml/secret_model.json`, `src/ml/secret_trees.json`).
- Its scores match the Python export in `tests/data/secret_golden.json` within 2e-3 (the bar the Rust build already
  meets), and match the Rust build's own scores within 1e-5 on the golden cases and on at least 500 further cases.
- A readme that says how to build it, what was checked, and what Rattle did or did not prove.

## Non-goals

- No exact rules (skip rules, key rule), no YAML reading, no command line of PipeChecker, no dashboard.
- No change to what the Rust crate or the npm package ships. No release, no tag, nothing published.
- No CI job for the Rattle build (there is no hosted compiler). The readme gives the manual steps.

## Anti-goals

- A program whose scores differ from the Rust build and is still called a port.
- A claim of "verified" beyond what the build shows. If the build runs with `--unproved`, or a module is listed as
  unproved, the readme says so in its first lines.

## Constraints

- Rattle: x86-64 Linux with AVX2 and 16 GiB to use; `include_bytes!` and build scripts do not exist; the standard
  library lacks rarer methods.
- The compiler is built once on AWS (in progress). Compiling and testing the experiment uses one small AWS machine,
  under 2 US dollars, approved by the user; it is deleted afterwards.
- Never print or commit real credential values from `ml/data/`.

## Approaches considered

1. **Score only (chosen).** About 300 lines; one clear check (same numbers as the Rust build).
2. **The whole PC006 check.** Needs the pattern rules rewritten by hand; about four times the work and more ways for
   the two builds to disagree.
3. **Score plus a proof that the score lies between 0 and 1.** Shows what Rattle adds over Rust, but it is the
   hardest part. Only after way 1 works, and only with the user's yes.

## Design (my calls, not the user's)

- **One source, two compilers.** The scoring code is plain Rust with no dependencies, in `.rs` files, which Rattle
  reads as its Rust dialect. `cargo test` compiles the same file on any machine (a test in `tests/` includes it by
  path) and compares it with the shipped detector. Rattle compiles it on Linux. Most mistakes are found on the laptop,
  not on a paid machine.
- **Weights as a flat binary file.** The same cargo test can write `weights.bin` (little-endian numbers, a short
  header) from the two JSON files, together with the cases and the Rust build's scores for them. The program reads
  the weights at run time. These files are generated, not committed.
- **Cases as tab-separated text** on standard input: `where`, `key`, `value`, with `\t`, `\n`, `\r` and `\\` escaped.
  One score per line on standard output, six decimals.
- **Build:** Rattle's Bazel rule `rattle_binary` (which proves the code memory-safe) if it goes through; otherwise
  `rattle build --unproved`, reported as such.
- **Not ported:** the user head (`ml_user_weights`), explanations and the trace. The score is the default one.

## Left to the builder

- How the program gets the weight file's path (argument, or a fixed name).
- Replacements for any standard-library method that Rattle lacks.
- The 500 further cases: generated from a fixed seed, never taken from `ml/data/`.
