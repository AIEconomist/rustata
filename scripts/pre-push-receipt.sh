#!/usr/bin/env bash
# Receipts for the cargo gates of .githooks/pre-push: a push whose gate inputs already passed on
# this clone does not run the same gates a second time. The clean-room guard is not covered and
# always runs.
#
# Usage:
#   pre-push-receipt.sh check   (git's ref updates on stdin)
#       exit 0 and a one-line reason when every pushed commit has the gate inputs of a passing run
#       that is less than RECEIPT_MAX_DAYS old; exit 1 otherwise (the gates must run).
#   pre-push-receipt.sh key     print the key of HEAD; exit 1 when a run now must leave no receipt:
#       the working tree is not clean, or a RUSTATA_* variable is set.
#   pre-push-receipt.sh record <key>
#       store a receipt, only when the key of HEAD is still <key>: a commit or an edit made while
#       the gates ran is never recorded as tested.
#
# A key is the SHA-256 of everything the gates read:
#   - every tracked path with its mode and blob id;
#   - the toolchain (`rustc -vV`, installed targets);
#   - every Cargo, rustfmt and clippy settings file outside the tree that these tools would find;
#   - the variables they and the C compiler read (CARGO_BUILD_JOBS and RUST_TEST_THREADS only set
#     the speed).
# RUSTATA_* variables can point the tests at things no key can cover, such as another command-line
# program or a live Stata, so with one of them set the gates always run and leave no receipt.
# `RUSTATA_PREPUSH_FULL=1 git push` runs the gates whatever the receipts say.
# Receipts live in the shared git directory, so all worktrees of a clone use them. They hold no
# content, only the key as a file name and the commit that passed.
set -euo pipefail

RECEIPT_MAX_DAYS=7

repo_root="$(git rev-parse --show-toplevel)"
cd "$repo_root"
receipts="$(git rev-parse --path-format=absolute --git-common-dir)/rustata-gate-receipts"

# The settings files, NUL-separated and whether they exist or not. Cargo, rustfmt and clippy look in
# every folder above the one they run in, and in their own folder under HOME.
settings_files() {
  local dir="$repo_root"
  printf '%s\0' "${CARGO_HOME:-$HOME/.cargo}"/config{,.toml} \
    {"$HOME","${XDG_CONFIG_HOME:-$HOME/.config}/rustfmt"}/{,.}rustfmt.toml
  while true; do
    printf '%s\0' "${dir%/}"/.cargo/config{,.toml} "${dir%/}"/{,.}{rustfmt,clippy}.toml
    if [[ "$dir" == / ]]; then break; fi
    dir="$(dirname "$dir")"
  done
}

# Everything but the tree is the same for all commits of one push.
environment_inputs() {
  rustc -vV || return 1
  if command -v rustup >/dev/null 2>&1; then rustup target list --installed || return 1; fi
  local file
  while IFS= read -r -d '' file; do
    if [[ -e "$file" ]]; then echo "${file##*/} $(sha256sum <"$file")"; fi
  done < <(settings_files)
  env -0 | LC_ALL=C sort -z | tr '\0\n' '\n ' |
    grep -E '^(CARGO|RUST[A-Z0-9_]*|(CARGO|CLIPPY)_[A-Z0-9_]*|((HOST|TARGET)_)?(CC|CXX|AR|CFLAGS|CXXFLAGS)(_[^=]*)?)=' |
    grep -vE '^(CARGO_BUILD_JOBS|RUST_TEST_THREADS|RUSTATA_PREPUSH_FULL)=' || true
}

key_of() {
  local tree
  tree="$(git ls-tree -r --full-tree "$1")" || return 1
  printf 'rustata gate receipt 1\n%s\n%s\n' "$tree" "$environment" | sha256sum | cut -d' ' -f1
}

# The gates test the working tree, so a receipt means something only when that tree is HEAD and
# nothing points the tests elsewhere.
require_plain_run() {
  local name
  for name in $(compgen -e RUSTATA_); do
    if [[ "$name" != RUSTATA_PREPUSH_FULL ]]; then
      echo "PRE-PUSH-RECEIPT: $name is set" >&2
      return 1
    fi
  done
  if [[ -n "$(git status --porcelain --untracked-files=normal)" ]]; then
    echo "PRE-PUSH-RECEIPT: the working tree has uncommitted or untracked files" >&2
    return 1
  fi
}

case "${1:-}" in
check)
  if [[ -n "${RUSTATA_PREPUSH_FULL:-}" ]]; then exit 1; fi
  require_plain_run
  environment="$(environment_inputs)"
  key="$(key_of HEAD)"
  pushed=0
  while read -r _ local_sha _ _ || [[ -n "$local_sha" ]]; do
    if [[ "$local_sha" =~ ^0+$ ]]; then continue; fi
    if [[ "$(key_of "$local_sha")" != "$key" ]]; then
      echo "PRE-PUSH-RECEIPT: a pushed commit differs from the checked-out one" >&2
      exit 1
    fi
    pushed=$((pushed + 1))
  done
  if ((pushed == 0)); then exit 1; fi
  # A receipt from the future (the clock went back) would never expire.
  if [[ -z "$(find "$receipts/$key" -mtime "-$RECEIPT_MAX_DAYS" ! -newermt now 2>/dev/null)" ]]; then
    exit 1
  fi
  echo "PRE-PUSH-RECEIPT: these gate inputs passed at commit $(cat "$receipts/$key")"
  ;;
key)
  require_plain_run
  environment="$(environment_inputs)"
  key_of HEAD
  ;;
record)
  require_plain_run
  environment="$(environment_inputs)"
  key="$(key_of HEAD)"
  if [[ "$key" != "${2:?the key taken before the gates ran}" ]]; then
    echo "PRE-PUSH-RECEIPT: the gate inputs changed while the gates ran" >&2
    exit 1
  fi
  mkdir -p "$receipts"
  find "$receipts" -type f -mtime "+$RECEIPT_MAX_DAYS" -delete
  git rev-parse HEAD >"$receipts/$key.$$"
  mv "$receipts/$key.$$" "$receipts/$key"
  ;;
*)
  echo "usage: pre-push-receipt.sh check|key|record <key>" >&2
  exit 2
  ;;
esac
