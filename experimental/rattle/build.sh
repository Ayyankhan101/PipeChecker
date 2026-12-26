#!/usr/bin/env bash
# build.sh RATTLE_DIR [FIXTURE_DIR]
#
# Builds secret-score with Rattle (x86-64 Linux only) and, with FIXTURE_DIR, checks its scores against the Rust
# build's. RATTLE_DIR is the `rattle/` folder of a Rattle checkout whose compiler is already built
# (RATTLE_DIR/build/rattle). TARGET=secret_score_unproved builds without proofs.
# The result is experimental/rattle/build/secret-score (or WORK/secret-score).
set -euo pipefail

rattle=$(realpath "$1")
fixture=${2:-}
here=$(cd "$(dirname "$0")" && pwd)
target=${TARGET:-secret_score}
work=${WORK:-$here/build}

[ -x "$rattle/build/rattle" ] || { echo "no compiler at $rattle/build/rattle: build Rattle first" >&2; exit 2; }

# A Bazel module of its own that uses Rattle's rules, after rattle/tests/outside.
module=$work/module
mkdir -p "$module"
rm -rf "$module/src"
cp -R "$here/src" "$here/BUILD.bazel" "$module/"
cp "$rattle/.bazelversion" "$module/"
cat > "$module/MODULE.bazel" <<EOF
bazel_dep(name = "rattle")
local_path_override(
    module_name = "rattle",
    path = "$rattle",
)
EOF

cd "$module"
bazel build ":$target"
built=$(bazel cquery --output=files ":$target" 2> /dev/null | head -n 1)
cp -f "$built" "$work/secret-score"
echo "built $work/secret-score ($target, $(wc -c < "$work/secret-score") bytes)"

if [ -n "$fixture" ]; then
  "$here/check.sh" "$work/secret-score" "$fixture"
fi
