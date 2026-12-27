#!/usr/bin/env bash
# The cargo gates of .githooks/pre-push: fmt, clippy, every workspace test and the WASM compile
# check.
#
# Clippy, the test build and the WASM check each have a target folder of their own, so none waits
# for another. In one folder, clippy started only after the test build and then queued again for the
# machine's few `rustata-kernel` compiles (scripts/rustc-compile-slots.sh).
#
# `cargo test --workspace` runs its test programs one after another, and each waits for the slowest
# test of the one before it. This script builds the same programs with the same command, then runs
# several at a time. After fmt, every gate runs to its end, so one run shows every failure.
#
# Usage: scripts/run-gates.sh [tests]
#   tests                only build and run the workspace tests
#   RUST_TEST_THREADS    tests at a time within one program (default: a quarter of the cores)
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

PROGRAMS=4
only="${1:-}"
GATE_LOGS="$(mktemp -d)"
export GATE_LOGS
trap 'rm -r "$GATE_LOGS"' EXIT
trap 'kill $(jobs -p) 2>/dev/null || true; exit 130' INT TERM
failed=()

if [[ -z "$only" ]]; then
  echo "GATES: cargo fmt --all -- --check"
  cargo fmt --all -- --check

  echo "GATES: cargo clippy --workspace --all-targets -- -D warnings, in the background"
  cargo clippy --target-dir "${CARGO_TARGET_DIR:-target}/clippy" --workspace --all-targets \
    -- -D warnings >"$GATE_LOGS/clippy" 2>&1 &
  clippy=$!

  if [[ -f crates/rustata-wasm/Cargo.toml ]] && command -v rustup >/dev/null 2>&1 &&
    [[ "$(rustup target list --installed)" == *wasm32-unknown-unknown* ]]; then
    echo "GATES: wasm32-unknown-unknown compile guard (crates/rustata-wasm), in the background"
    RUSTFLAGS='--cfg getrandom_backend="wasm_js" -C target-feature=+simd128' \
      cargo check --target wasm32-unknown-unknown --manifest-path crates/rustata-wasm/Cargo.toml \
      --locked >"$GATE_LOGS/wasm" 2>&1 &
    wasm=$!
  fi
fi

# One program, from its package folder as under cargo. A line when it passes, its failures when not.
run_program() {
  local log="$GATE_LOGS/test-${2##*/}" start=$SECONDS
  cd "$1" || return 1
  if CARGO_MANIFEST_DIR="$1" "$2" >"$log" 2>&1 </dev/null; then
    echo "GATES: ${2##*/}: $(grep '^test result' "$log") ($((SECONDS - start)) s)"
  else
    grep -v ' \.\.\. ok$' "$log" || true
    echo "GATES: FAILED: ${2##*/}"
    return 1
  fi
}
export -f run_program

echo "GATES: cargo test --workspace: build"
artifacts="$(cargo test --workspace --no-run --message-format=json-render-diagnostics)" ||
  failed+=("cargo test (build)")
# A line for every test program: its package folder, a bar, its path. The longest programs start
# first, so that none of them is left to run alone at the end.
programs="$(sed -n '/"profile":{[^}]*"test":true}/s/.*"manifest_path":"\([^"]*\)\/Cargo\.toml".*"executable":"\([^"]*\)".*/\1|\2/p' <<<"$artifacts" |
  awk -F/ -v longest="estimation_parity community_parity harness_and_manifest data_parity mata_lang_parity aie279_perf_parity" '
    BEGIN { n = split(longest, names, " "); for (i = 1; i <= n; i++) rank[names[i]] = i }
    { name = $NF; sub(/-[0-9a-f]*$/, "", name); print (name in rank ? rank[name] : n + 1) "|" $0 }
  ' | sort -s -n -t '|' -k 1,1 | cut -d '|' -f 2-)"
if ((${#failed[@]})); then
  echo "GATES: the tests did not build and do not run"
elif [[ -z "$programs" ]]; then
  echo "GATES: cargo reported no test program"
  failed+=("cargo test")
else
  # The tests start the command-line program that was just built. Without this, every test program
  # asks cargo for it again.
  RUSTATA_CLI_BIN="$(sed -n '/"name":"rustata-cli".*"test":false}/s/.*"executable":"\([^"]*\)".*/\1/p' <<<"$artifacts")"
  export RUSTATA_CLI_BIN
  cores="$(getconf _NPROCESSORS_ONLN)"
  export RUST_TEST_THREADS="${RUST_TEST_THREADS:-$(((cores + PROGRAMS - 1) / PROGRAMS))}"
  echo "GATES: cargo test --workspace: $PROGRAMS programs at a time, $RUST_TEST_THREADS threads each"
  # Cargo runs the doc tests apart from the test programs, and rustdoc finds them in more places than
  # a search for code fences would.
  cargo test --workspace --doc >"$GATE_LOGS/doc" 2>&1 &
  doc=$!
  tr '|\n' '\0\0' <<<"$programs" | xargs -0 -n 2 -P "$PROGRAMS" bash -c 'run_program "$@"' _ ||
    failed+=("cargo test")
  if ! wait "$doc"; then
    cat "$GATE_LOGS/doc"
    failed+=("cargo test --doc")
  fi
fi

if [[ -n "${clippy:-}" ]] && ! wait "$clippy"; then
  cat "$GATE_LOGS/clippy"
  failed+=("cargo clippy")
fi
if [[ -n "${wasm:-}" ]] && ! wait "$wasm"; then
  cat "$GATE_LOGS/wasm"
  failed+=("WASM check")
fi
if ((${#failed[@]})); then
  printf 'GATES: FAILED: %s\n' "${failed[@]}" >&2
  exit 1
fi
