#!/usr/bin/env bash
# Limits how many compiles of `rustata-kernel` run at once on a machine that several checkouts share.
#
# One such compile uses several cores and 4 to 7 GB. Cargo limits the jobs of one build but knows
# nothing about the builds in other worktrees. Every other crate passes straight through.
#
# Install once per machine (see "Shared build machine" in docs/agents/validation-tiers.md):
#
#   install -m 755 scripts/rustc-compile-slots.sh ~/.local/bin/rustc-compile-slots
#   # ~/.cargo/config.toml
#   [build]
#   rustc-wrapper = "/home/<you>/.local/bin/rustc-compile-slots"
#
# Settings, all optional:
#   RUSTC_COMPILE_SLOTS      kernel compiles at once (default 6; 0 turns the limit off)
#   RUSTC_COMPILE_SLOTS_WAIT longest wait in seconds before compiling anyway (default 900)
#   RUSTC_COMPILE_SLOTS_DIR  folder of the lock files (default: one per user, in /run/user or /tmp)
#   RUSTC_COMPILE_SLOTS_NEXT the wrapper to hand over to (default: sccache if installed; empty: none)
set -u

next=${RUSTC_COMPILE_SLOTS_NEXT-$(command -v sccache || true)}
compile=(${next:+"$next"} "$@")

slots=${RUSTC_COMPILE_SLOTS:-6}
case " $* " in
  *" --crate-name rustata_kernel "*) ;;
  *) slots=0 ;;
esac
longest_wait=${RUSTC_COMPILE_SLOTS_WAIT:-900}
[[ $slots =~ ^[1-9][0-9]*$ && $longest_wait =~ ^(0|[1-9][0-9]*)$ ]] || exec "${compile[@]}"

# Not $XDG_RUNTIME_DIR: builds that lack the variable would count in a folder of their own.
base=/run/user/$UID
[[ -w $base ]] || base=/tmp
dir=${RUSTC_COMPILE_SLOTS_DIR:-$base/rustc-compile-slots-$UID}
{ command -v flock && mkdir -p "$dir"; } >/dev/null 2>&1 || exec "${compile[@]}"

deadline=$((SECONDS + longest_wait))
while :; do
  for ((slot = 1; slot <= slots; slot++)); do
    # Any trouble with the locks means compiling without one: a limit must not fail a build.
    { exec {lock}>>"$dir/$slot"; } 2>/dev/null || exec "${compile[@]}"
    if flock --nonblock "$lock"; then
      # This process becomes the compiler, so cargo's signals reach it and its exit code reaches
      # cargo. `tail` holds the lock until this process is gone, however it ends. The compiler must
      # not hold it: a cache server started by it would keep the slot for days.
      tail --pid=$$ --sleep-interval=0.2 -f /dev/null >/dev/null 2>&1 &
      exec {lock}>&-
      exec "${compile[@]}"
    fi
    exec {lock}>&-
  done
  ((SECONDS < deadline)) || exec "${compile[@]}"
  sleep 1
done
