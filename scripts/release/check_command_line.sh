#!/usr/bin/env bash
# Checks the `rustata` command that an installer of the desktop app carries: its version, a do-file
# in a folder with a space in its name, and the exit code of one that fails.
#
#   check_command_line.sh VERSION PROGRAM [ARG...]
set -euo pipefail

version="$1"
shift
rustata=("$@")

folder="$(mktemp -d)/my papers"
mkdir "$folder"
cd "$folder"

fail() {
  echo "check_command_line: $1" >&2
  exit 1
}

said="$("${rustata[@]}" --version)"
[[ "$said" == *"$version"* ]] || fail "expected version $version, got: $said"

printf 'set obs 3\ngenerate x = _n\nsave "my data.dta"\ndisplay 6*7\n' > "my analysis.do"
said="$("${rustata[@]}" run "my analysis.do")"
grep -qE '^[[:space:]]*42[[:space:]]*$' <<< "$said" || fail "the do-file printed: $said"
[[ -s "my data.dta" ]] || fail "the do-file did not save into the terminal's folder"

printf 'display nothing\n' > wrong.do
code=0
said="$("${rustata[@]}" run wrong.do 2>&1)" || code=$?
[[ $code == 1 ]] || fail "a do-file that fails ended with $code"
[[ "$said" == *"r(111)"* ]] || fail "a do-file that fails printed: $said"

echo "check_command_line: ${rustata[*]} works"
