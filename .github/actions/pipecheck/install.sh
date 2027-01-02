#!/usr/bin/env bash
# Installs the pipechecker binary for the runner: the release the Action is pinned to (or the one named by the
# `version` input), checked against the release's SHA256SUMS. Only if there is no binary for the platform, or the
# download fails, does it build from source with `cargo install`.
#
# Everything comes in through environment variables (the Action's step sets them, see action.yml):
#   OS_NAME, ARCH_NAME      runner.os and runner.arch
#   RUNNER_TEMP             where the binary is put
#   GITHUB_PATH             the folder is appended here
#   GITHUB_OUTPUT           `version=<tag or latest>` and `verified=true|false` are appended here
#   ACTION_REF              github.action_ref (a tag when the Action is used as `...@v0.7.11`)
#   IN_VERSION              the `version` input, empty when not given
#   PIPECHECKER_RELEASE_BASE  tests only: replaces https://github.com/Ayyankhan101/PipeChecker/releases
#                             (action.yml sets it to an empty string, which means the default)
#
# Every curl call starts with -q, so a ~/.curlrc on the runner (for example one with --fail or a proxy) cannot
# change what the script relies on, and has a time limit, so a stalled server cannot hold the job.
#
# Written for bash 3.2 (macOS) as well as bash 5: no empty arrays, no ${var,,}.
set -euo pipefail

: "${OS_NAME:?pipecheck: OS_NAME is not set}"
: "${ARCH_NAME:?pipecheck: ARCH_NAME is not set}"
: "${RUNNER_TEMP:?pipecheck: RUNNER_TEMP is not set}"
: "${GITHUB_PATH:?pipecheck: GITHUB_PATH is not set}"
: "${GITHUB_OUTPUT:?pipecheck: GITHUB_OUTPUT is not set}"
ACTION_REF="${ACTION_REF:-}"
IN_VERSION="${IN_VERSION:-}"
RELEASES="${PIPECHECKER_RELEASE_BASE:-https://github.com/Ayyankhan101/PipeChecker/releases}"

# Say which ref the Action is used at, so the log shows what the choice below saw. Printable characters only, so the
# value cannot start a workflow command on a line of its own. LC_ALL=C because BSD tr (macOS) fails on a byte that is
# not valid UTF-8 in a UTF-8 locale; if the filter fails anyway, the ref is not shown, and the install goes on.
# printf, not echo: bash in POSIX mode (xpg_echo) would read a backslash-n in the value as a line break.
if [ -n "$ACTION_REF" ] && REF_SHOWN=$(printf '%s' "$ACTION_REF" | LC_ALL=C tr -cd '[:print:]'); then
  printf "pipecheck: Action ref '%s'\n" "$REF_SHOWN"
else
  echo "pipecheck: Action ref not set"
fi

DEST="$RUNNER_TEMP/pipechecker-bin"
BIN="$DEST/pipechecker"
if [ "$OS_NAME" = "Windows" ]; then BIN="$BIN.exe"; fi
PART="$BIN.part"                              # the download lands here and is renamed only once it has passed
SUMS="$RUNNER_TEMP/pipechecker-SHA256SUMS"
# Start clean: a binary from an earlier use of the Action in this job must not survive a failed install here.
# And whatever happens, no half-finished download and no list stay behind.
trap 'rm -f "$PART" "$SUMS"' EXIT
rm -f "$BIN" "$PART" "$SUMS"

# Which release: the input, else the tag the Action is pinned to, else the latest.
INPUT_RE='^v?[0-9]+\.[0-9]+\.[0-9]+$'
REF_RE='^v[0-9]+\.[0-9]+\.[0-9]+$'
TAG=""
if [ -n "$IN_VERSION" ]; then
  if ! [[ "$IN_VERSION" =~ $INPUT_RE ]]; then
    # printable characters only, so the value cannot start a workflow command on a line of its own
    SHOWN=$(printf '%s' "$IN_VERSION" | tr -cd '[:print:]')
    echo "pipecheck: version must look like v0.7.5, got '$SHOWN'" >&2
    exit 1
  fi
  TAG="v${IN_VERSION#v}"
elif [[ "$ACTION_REF" =~ $REF_RE ]]; then
  TAG="$ACTION_REF"
else
  echo "pipecheck: not pinned to a release tag, installing the latest release"
fi

# Where it is downloaded from.
if [ -n "$TAG" ]; then
  BASE="$RELEASES/download/$TAG"
  LABEL="$TAG"
else
  BASE="$RELEASES/latest/download"
  LABEL="latest"
fi

# Which file for this platform.
case "$OS_NAME-$ARCH_NAME" in
  Linux-X64)     ASSET=pipechecker-linux-x64 ;;
  Linux-ARM64)   ASSET=pipechecker-linux-arm64 ;;
  macOS-ARM64)   ASSET=pipechecker-darwin-arm64 ;;
  macOS-X64)     ASSET=pipechecker-darwin-x64 ;;
  Windows-X64)   ASSET=pipechecker-x64.exe ;;
  Windows-ARM64) ASSET=pipechecker-arm64.exe ;;
  *)             ASSET="" ;;
esac

# The way out when there is no prebuilt binary: build it. Never used after a failed check.
build_from_source() {
  echo "pipecheck: $1, building from source with cargo install"
  if [ -n "$TAG" ]; then
    cargo install pipechecker --locked --version "${TAG#v}"
  else
    cargo install pipechecker --locked
  fi
  echo "version=$LABEL" >> "$GITHUB_OUTPUT"
  echo "verified=false" >> "$GITHUB_OUTPUT"
  echo "pipecheck: installed pipechecker built from source ($LABEL)"
}

if [ -z "$ASSET" ]; then
  build_from_source "no prebuilt binary for $OS_NAME-$ARCH_NAME"
  exit 0
fi

mkdir -p "$DEST"

if ! curl -q -fsSL --connect-timeout 15 --max-time 300 --retry 2 -o "$PART" "$BASE/$ASSET"; then
  rm -f "$PART"
  build_from_source "could not download $ASSET"
  exit 0
fi

# Which tool hashes the download: sha256sum, else shasum (a macOS runner may have only that one).
if command -v sha256sum > /dev/null 2>&1; then
  HASH_TOOL=sha256sum
elif command -v shasum > /dev/null 2>&1; then
  HASH_TOOL=shasum
else
  HASH_TOOL=""
fi

# The hash of a file, lower case. The file goes in on stdin: given by name, sha256sum on Windows would write
# a backslash in front of the hash, because the path of RUNNER_TEMP contains backslashes.
sha256_of() {
  local line
  case "$HASH_TOOL" in
    sha256sum) line=$(sha256sum < "$1") ;;
    shasum)    line=$(shasum -a 256 < "$1") ;;
    *)
      echo "pipecheck: neither sha256sum nor shasum was found, so the download cannot be checked" >&2
      return 1
      ;;
  esac
  printf '%s\n' "${line%% *}" | tr 'A-F' 'a-f'
}

# The hash SHA256SUMS lists for exactly $ASSET. A line is "<hash>  <name>" (text mode) or "<hash> *<name>" (binary
# mode); a longer name that starts like $ASSET is not a match.
listed_hash() {
  local hash name
  while read -r hash name || [ -n "$hash" ]; do
    name="${name%$'\r'}"
    name="${name#\*}"
    if [ "$name" = "$ASSET" ]; then
      printf '%s\n' "$hash" | tr 'A-F' 'a-f'
      return 0
    fi
  done < "$SUMS"
  return 1
}

# Fetch SHA256SUMS of the same release. curl is not run with -f: the HTTP status is read instead, so that "the
# release has no list" can be told apart from every other failure. Only a list that is not there (HTTP 404) lets
# the install go on unverified; any other failure stops it, and nothing is built from source in its place.
no_list() {
  echo "pipecheck: could not download SHA256SUMS ($1), not installing an unverified binary" >&2
  exit 1
}
HAVE_SUMS=no
RC=0
CODE=$(curl -q -sSL --connect-timeout 15 --max-time 60 --retry 2 -o "$SUMS" -w '%{http_code}' "$BASE/SHA256SUMS") || RC=$?
CODE="${CODE: -3}"
if [ "$RC" -eq 37 ] && [[ "$BASE" == file://* ]]; then
  : # a file:// base (tests only) and the file is not there; curl gives no HTTP status for it
elif [ "$RC" -ne 0 ]; then
  no_list "curl exit $RC"
elif [ "$CODE" = "404" ]; then
  : # the release has no list
elif [[ "$CODE" =~ ^2[0-9][0-9]$ ]] || { [ "$CODE" = "000" ] && [[ "$BASE" == file://* ]]; }; then
  if [ ! -s "$SUMS" ]; then no_list "empty reply"; fi
  HAVE_SUMS=yes
else
  no_list "HTTP $CODE"
fi

if [ "$HAVE_SUMS" = "yes" ]; then
  WANT=$(listed_hash) || {
    echo "pipecheck: $ASSET is not listed in SHA256SUMS" >&2
    exit 1
  }
  GOT=$(sha256_of "$PART")
  if [ "$GOT" != "$WANT" ]; then
    echo "pipecheck: checksum mismatch for $ASSET" >&2
    exit 1
  fi
  echo "pipecheck: checked with $HASH_TOOL"
  STATE="verified"
else
  echo "pipecheck: this release has no SHA256SUMS (releases before 0.7.5), the download was not verified"
  STATE="not verified"
fi

# Install.
chmod +x "$PART"
mv -f "$PART" "$BIN"
echo "$DEST" >> "$GITHUB_PATH"
echo "version=$LABEL" >> "$GITHUB_OUTPUT"
if [ "$STATE" = "verified" ]; then
  echo "verified=true" >> "$GITHUB_OUTPUT"
else
  echo "verified=false" >> "$GITHUB_OUTPUT"
fi
echo "pipecheck: installed $ASSET ($LABEL, $STATE)"
