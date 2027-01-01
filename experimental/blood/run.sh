#!/usr/bin/env bash
# run.sh [NAME=FOLDER ...]
#
# Tests and builds the Blood program, writes the cases and compares it with target/release/pipechecker. Each
# NAME=FOLDER adds a folder of GitHub workflows to the comparison. Exits 1 if any file differs.
#
# Needs Blood 0.0.30 in target/blood/toolchain (README.md says how) and `cargo build --release`. It installs nothing.
# Everything it writes goes to target/blood. BLOOD_CC picks another C compiler than Apple's.
set -euo pipefail

cd "$(dirname "$0")/../.."
root=$PWD
out=$root/target/blood
blood=$out/toolchain/toolchains/v0.0.30/blood
rust=$root/target/release/pipechecker

[ -x "$blood" ] || { echo "no Blood at $blood: see experimental/blood/README.md" >&2; exit 2; }
[ -x "$rust" ] || { echo "no Rust program at $rust: run cargo build --release" >&2; exit 2; }

# Blood's home and caches stay in target/blood. Set for these commands only.
run_blood() {
  (cd experimental/blood && env HOME="$out/home" XDG_CACHE_HOME="$out/home/.cache" BLOOD_TOOLCHAIN=local \
    BLOOD_TOOLCHAIN_AUTO=0 BLOOD_CALLS=off BLOOD_CC="${BLOOD_CC:-/usr/bin/clang}" "$blood" "$@")
}

mkdir -p "$out/home"
run_blood test
run_blood check
run_blood lint
run_blood build -o "$out/pc005"

python3 -I experimental/blood/gen_cases.py "$out/cases"
sets=(fixtures=tests/fixtures/github)
for name in dag generated scalars odd; do sets+=("$name=$out/cases/$name"); done
python3 -I experimental/blood/compare.py --rust "$rust" --blood "$out/pc005" "${sets[@]}" "$@"
