#!/usr/bin/env bash
# check.sh PROGRAM DIR
#
# Runs PROGRAM (a build of secret-score) on DIR/cases.tsv with DIR/weights.bin and compares every score with
# DIR/expected.txt, the Rust build's scores. Fails if a score differs by more than 1e-5 or a line is missing.
# The three files come from: RATTLE_FIXTURE_DIR=DIR cargo test --test rattle_experiment
set -euo pipefail

program=$1
dir=$2

"$program" "$dir/weights.bin" < "$dir/cases.tsv" > "$dir/got.txt"

paste "$dir/got.txt" "$dir/expected.txt" | awk -F'\t' -v bar=1e-5 '
  NF != 2 || $1 == "" || $2 == "" { missing++; next }
  {
    d = $1 - $2; if (d < 0) d = -d
    if (d > worst) { worst = d; at = NR }
    if (d > bar) over++
    n++
  }
  END {
    printf "%d scores, largest difference %.2e (line %d), %d over %g, %d lines without a pair\n", n, worst, at, over, bar, missing
    exit (over > 0 || missing > 0 || n == 0)
  }'
