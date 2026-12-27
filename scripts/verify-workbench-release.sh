#!/usr/bin/env bash
# End-to-end non-circular verification for the Rustata CLI, browser workbench,
# and excluded Tauri v2 desktop shell.
#
# Strict order:
#   Step 1: Fresh detached git worktree (mktemp /tmp/rustata-clean.XXXXXX) with
#           NO ui/dist or ui/node_modules -> .githooks/pre-push + release build.
#   Step 2: Build & unit-test ui/ inside that exact compile checkout.
#   Step 3: Isolated packaged launch (mktemp /tmp/rustata-iso.XXXXXX):
#           - Positive probe from an empty cwd (mktemp /tmp/rustata-cwd.XXXXXX)
#             with NO --assets-dir and checkout ui/dist hidden: asserts HTTP 200
#             HTML, module JS (text/javascript or application/javascript), CSS.
#           - Negative anti-fallback probe with checkout ui/dist RESTORED and
#             share/rustata/ui/index.html deleted: asserts a non-zero exit within
#             `timeout 15` and "workbench UI not found" on stderr, from BOTH the
#             empty cwd and the clean checkout.
#   Step 4: Main checkout ui/ build, pinned Playwright Chromium E2E, and
#           excluded crates/rustata-app --locked check + test.
#   Step 5: Exact (package, target) integration test inventory across all
#           Track B crates + crates/rustata-app, plus optional live runs
#           against local StataNow/SE 19.5:
#           --live     RUSTATA_STATA_MODE=live cargo test --workspace
#           --bundles  --live + 10-DOI replication_w3 PARITY (default mode):
#                      1x rustata-cli per workflow vs cached stata-se
#                      reference captures ($RUSTATA_STATA_REF_CACHE), up to
#                      $RUSTATA_PARITY_JOBS concurrent engine captures, no timing
#           --bench    --bundles in BENCHMARK mode (RUSTATA_BENCH=1): adds the
#                      serial (jobs=1) 1 warm-up + 3 rep stata-se vs rustata
#                      timing to target/replication-report.{json,md}
#           The written report is checked for the expected mode and a
#           full-denominator PASS (RUSTATA_WORKFLOW_FILTER is refused).
# Only the temporary paths this run creates are ever removed.
set -euo pipefail

RUN_LIVE=0
RUN_BUNDLES=0
RUN_BENCH=0
for arg in "$@"; do
  case "$arg" in
    --live) RUN_LIVE=1 ;;
    --bundles) RUN_LIVE=1; RUN_BUNDLES=1 ;;
    --bench) RUN_LIVE=1; RUN_BUNDLES=1; RUN_BENCH=1 ;;
    -h|--help)
      sed -n '2,32p' "$0"
      exit 0
      ;;
    *)
      echo "Unknown argument: $arg" >&2
      exit 2
      ;;
  esac
done

if [[ "$RUN_BUNDLES" -eq 1 && -n "${RUSTATA_WORKFLOW_FILTER:-}" ]]; then
  echo "FAIL: RUSTATA_WORKFLOW_FILTER=${RUSTATA_WORKFLOW_FILTER} is set; release verification never runs a filtered subset (unset it)" >&2
  exit 2
fi

REPO_ROOT="$(git rev-parse --show-toplevel)"
cd "$REPO_ROOT"

if [[ -d "$HOME/.cargo/bin" ]]; then
  export PATH="$HOME/.cargo/bin:$PATH"
fi

# Every temporary path is a fresh mktemp directory recorded here; cleanup removes
# exactly these (and the worktree registration this run added), never a fixed
# path that another run or the user might own.
CLEAN_WT=""
CLEAN_WT_ADDED=0
CLEAN_WT_GITDIR=""
ISO_ROOT=""
EMPTY_CWD=""
CLEAN_TARGET=""
SERVE_PID=""

cleanup() {
  if [[ -n "$SERVE_PID" ]] && kill -0 "$SERVE_PID" 2>/dev/null; then
    kill "$SERVE_PID" 2>/dev/null || true
    wait "$SERVE_PID" 2>/dev/null || true
  fi
  SERVE_PID=""
  if [[ "$CLEAN_WT_ADDED" -eq 1 ]]; then
    git -C "$REPO_ROOT" worktree remove --force "$CLEAN_WT" 2>/dev/null || true
  fi
  local dir
  for dir in "$CLEAN_WT" "$ISO_ROOT" "$EMPTY_CWD" "$CLEAN_TARGET"; do
    if [[ -n "$dir" && -d "$dir" ]]; then
      rm -rf -- "$dir"
    fi
  done
  # Never call repository-wide `git worktree prune` (which could purge an
  # unrelated worktree whose path is temporarily unavailable). If `worktree
  # remove` failed above, remove ONLY this invocation's recorded admin dir.
  if [[ "$CLEAN_WT_ADDED" -eq 1 && -n "$CLEAN_WT_GITDIR" && -d "$CLEAN_WT_GITDIR" ]]; then
    local common_dir
    common_dir="$(git -C "$REPO_ROOT" rev-parse --path-format=absolute --git-common-dir 2>/dev/null || true)"
    if [[ -n "$common_dir" && "$CLEAN_WT_GITDIR" == "$common_dir/worktrees/"* ]]; then
      rm -rf -- "$CLEAN_WT_GITDIR"
    fi
  fi
  CLEAN_WT=""
  CLEAN_WT_ADDED=0
  CLEAN_WT_GITDIR=""
  ISO_ROOT=""
  EMPTY_CWD=""
  CLEAN_TARGET=""
}
trap cleanup EXIT

# Keep the fresh build target off /tmp (often a size-bounded tmpfs) so full
# debug + clippy + release link artifacts never SIGBUS tmpfs.
CLEAN_TARGET="$(mktemp -d /var/tmp/rustata-verify-target.XXXXXX)"
CLEAN_WT="$(mktemp -d /tmp/rustata-clean.XXXXXX)"
ISO_ROOT="$(mktemp -d /tmp/rustata-iso.XXXXXX)"
EMPTY_CWD="$(mktemp -d /tmp/rustata-cwd.XXXXXX)"

echo "==> Step 1: Clean detached worktree pure-Rust gate (zero ui/dist or node_modules)"
# `git worktree add` accepts the empty directory mktemp just created.
git worktree add --detach "$CLEAN_WT" HEAD
CLEAN_WT_ADDED=1
CLEAN_WT_GITDIR="$(git -C "$CLEAN_WT" rev-parse --path-format=absolute --git-dir 2>/dev/null || true)"
if [[ -e "$CLEAN_WT/ui/dist" || -e "$CLEAN_WT/ui/node_modules" ]]; then
  echo "FAIL: clean worktree unexpectedly contains ui/dist or ui/node_modules" >&2
  exit 1
fi

(
  cd "$CLEAN_WT"
  export CARGO_TARGET_DIR="$CLEAN_TARGET"
  bash .githooks/pre-push
  cargo build --release --locked -p rustata-cli
)

echo "==> Step 2: Frontend unit tests & production build inside $CLEAN_WT"
(
  cd "$CLEAN_WT/ui"
  npm ci --no-audit --no-fund
  npm run test
  npm run build
)

echo "==> Step 3: Packaged-asset isolated launch (positive HTML+JS+CSS MIME + negative anti-fallback)"
mkdir -p "$ISO_ROOT/bin" "$ISO_ROOT/share/rustata/ui" "$ISO_ROOT/home"
cp "$CLEAN_TARGET/release/rustata-cli" "$ISO_ROOT/bin/rustata-cli"
chmod +x "$ISO_ROOT/bin/rustata-cli"
cp -R "$CLEAN_WT/ui/dist/." "$ISO_ROOT/share/rustata/ui/"

# Positive probe: hide checkout ui/dist and launch from unrelated empty cwd with NO --assets-dir.
mv "$CLEAN_WT/ui/dist" "$CLEAN_WT/ui/dist.hidden-for-smoke"
SERVE_STDOUT="$ISO_ROOT/serve.stdout"
SERVE_STDERR="$ISO_ROOT/serve.stderr"

(
  cd "$EMPTY_CWD"
  HOME="$ISO_ROOT/home" exec "$ISO_ROOT/bin/rustata-cli" serve --bind 127.0.0.1:0 \
    >"$SERVE_STDOUT" 2>"$SERVE_STDERR"
) &
SERVE_PID=$!

SERVE_URL=""
for _ in $(seq 1 100); do
  if ! kill -0 "$SERVE_PID" 2>/dev/null; then
    echo "FAIL: isolated rustata-cli serve exited early:" >&2
    cat "$SERVE_STDERR" >&2 || true
    exit 1
  fi
  if grep -q '^rustata serve listening on ' "$SERVE_STDOUT" 2>/dev/null; then
    SERVE_URL="$(sed -n 's/^rustata serve listening on //p' "$SERVE_STDOUT" | head -n1)"
    break
  fi
  sleep 0.1
done

if [[ -z "$SERVE_URL" ]]; then
  echo "FAIL: timed out waiting for isolated rustata-cli serve URL" >&2
  cat "$SERVE_STDERR" >&2 || true
  exit 1
fi

python3 - "$SERVE_URL" <<'PY'
import sys
import urllib.parse
import urllib.request
from html.parser import HTMLParser

base_url = sys.argv[1].rstrip("/") + "/"

class AssetParser(HTMLParser):
    def __init__(self):
        super().__init__()
        self.module_scripts = []
        self.stylesheets = []

    def handle_starttag(self, tag, attrs):
        attr = {k.lower(): v for k, v in attrs}
        if tag.lower() == "script" and attr.get("type", "").lower() == "module" and attr.get("src"):
            self.module_scripts.append(attr["src"])
        if tag.lower() == "link":
            rels = [r.strip().lower() for r in attr.get("rel", "").split()]
            if "stylesheet" in rels and attr.get("href"):
                self.stylesheets.append(attr["href"])

def fetch(url):
    req = urllib.request.Request(url, method="GET")
    with urllib.request.urlopen(req, timeout=10) as resp:
        status = resp.status
        ctype = resp.headers.get("Content-Type", "")
        body = resp.read()
        return status, ctype, body

status, ctype, html_bytes = fetch(base_url)
assert status == 200, f"expected 200 on /, got {status}"
media = ctype.split(";", 1)[0].strip().lower()
assert media == "text/html", f"expected text/html on /, got {ctype!r}"
assert len(html_bytes) > 0, "empty index.html body"

parser = AssetParser()
parser.feed(html_bytes.decode("utf-8"))
assert parser.module_scripts, "no <script type=\"module\" src=...> found in index.html"
assert parser.stylesheets, "no <link rel=\"stylesheet\" href=...> found in index.html"

js_url = urllib.parse.urljoin(base_url, parser.module_scripts[0])
js_status, js_ctype, js_bytes = fetch(js_url)
js_media = js_ctype.split(";", 1)[0].strip().lower()
assert js_status == 200, f"expected 200 on {js_url}, got {js_status}"
assert js_media in ("text/javascript", "application/javascript"), (
    f"unexpected JS Content-Type {js_ctype!r} for {js_url}"
)
assert len(js_bytes) > 0, f"empty JS body for {js_url}"

css_url = urllib.parse.urljoin(base_url, parser.stylesheets[0])
css_status, css_ctype, css_bytes = fetch(css_url)
css_media = css_ctype.split(";", 1)[0].strip().lower()
assert css_status == 200, f"expected 200 on {css_url}, got {css_status}"
assert css_media == "text/css", f"unexpected CSS Content-Type {css_ctype!r} for {css_url}"
assert len(css_bytes) > 0, f"empty CSS body for {css_url}"

print(
    f"POSITIVE PROBE PASS: / ({media}, {len(html_bytes)} B), "
    f"{parser.module_scripts[0]} ({js_media}, {len(js_bytes)} B), "
    f"{parser.stylesheets[0]} ({css_media}, {len(css_bytes)} B)"
)
PY

kill "$SERVE_PID" 2>/dev/null || true
wait "$SERVE_PID" 2>/dev/null || true
SERVE_PID=""

# Negative anti-fallback probe: restore checkout ui/dist FIRST, then delete packaged index.html.
mv "$CLEAN_WT/ui/dist.hidden-for-smoke" "$CLEAN_WT/ui/dist"
test -f "$CLEAN_WT/ui/dist/index.html"
rm -f "$ISO_ROOT/share/rustata/ui/index.html"

for cwd in "$EMPTY_CWD" "$CLEAN_WT"; do
  set +e
  (
    cd "$cwd"
    HOME="$ISO_ROOT/home" timeout --kill-after=5 15 "$ISO_ROOT/bin/rustata-cli" serve \
      --bind 127.0.0.1:0 >"$ISO_ROOT/neg.stdout" 2>"$ISO_ROOT/neg.stderr"
  )
  rc=$?
  set -e
  if [[ "$rc" -eq 0 ]]; then
    echo "FAIL: negative anti-fallback probe unexpectedly exited 0 from $cwd" >&2
    exit 1
  fi
  if [[ "$rc" -eq 124 || "$rc" -eq 137 ]]; then
    echo "FAIL: negative anti-fallback probe from $cwd was still serving after 15s (exit=$rc)" >&2
    cat "$ISO_ROOT/neg.stdout" "$ISO_ROOT/neg.stderr" >&2 || true
    exit 1
  fi
  if ! grep -q 'workbench UI not found' "$ISO_ROOT/neg.stderr"; then
    echo "FAIL: negative anti-fallback probe from $cwd exited $rc without 'workbench UI not found':" >&2
    cat "$ISO_ROOT/neg.stderr" >&2 || true
    exit 1
  fi
  echo "NEGATIVE ANTI-FALLBACK PROBE PASS (cwd=$cwd, exit=$rc): $(head -n1 "$ISO_ROOT/neg.stderr")"
done

# Remove this run's temporary directories and detached worktree before Step 4.
cleanup

echo "==> Step 4: Main checkout UI build, Playwright Chromium E2E & excluded Tauri v2 app check/test"
(
  cd "$REPO_ROOT/ui"
  npm ci --no-audit --no-fund
  npm run test
  npm run build
)
cargo build --locked -p rustata-cli
(
  cd "$REPO_ROOT/ui"
  npx playwright test e2e/workbench.spec.ts
)
cargo check --locked --manifest-path crates/rustata-app/Cargo.toml
cargo test --locked --manifest-path crates/rustata-app/Cargo.toml

echo "==> Step 5: Exact (package, target) Track B integration test inventory"
verify_target() {
  local pkg="$1"
  local target="$2"
  echo "  inventory: $pkg :: $target"
  cargo test --locked -p "$pkg" --test "$target" -- --list >/dev/null
}

verify_target rustata-kernel algebraic_proptest
verify_target rustata-kernel kernel_core
verify_target rustata-kernel kernel_regressions
verify_target rustata-kernel mata_host
verify_target rustata-kernel workbench_seams
verify_target rustata-mata parser
verify_target rustata-protocol protocol_fixtures
verify_target rustata-protocol dataset_viewport_benchmark
verify_target rustata-protocol security_regressions
verify_target rustata-cli serve_security_and_rpc
for t in \
  estimation_parity \
  data_parity \
  graphics_parity \
  mata_lang_parity \
  community_parity \
  stepner_software_parity \
  oi_replication_pack \
  crater_harness \
  gauntlet_parity \
  gauntlet_papers_11_30 \
  harness_and_manifest \
  replication_w3
do
  verify_target rustata-stata-test "$t"
done
echo "  inventory: rustata-app (excluded) :: ipc_wire_fixtures"
cargo test --locked --manifest-path crates/rustata-app/Cargo.toml --test ipc_wire_fixtures -- --list >/dev/null
echo "  inventory: rustata-app (excluded) :: native_menu_main_thread"
cargo test --locked --manifest-path crates/rustata-app/Cargo.toml --test native_menu_main_thread -- --list >/dev/null

if [[ "$RUN_LIVE" -eq 1 ]]; then
  echo "==> Step 5 (live): RUSTATA_STATA_MODE=live cargo test --workspace"
  RUSTATA_STATA_MODE=live cargo test --workspace
fi

if [[ "$RUN_BUNDLES" -eq 1 ]]; then
  if [[ "$RUN_BENCH" -eq 1 ]]; then
    BUNDLE_MODE="benchmark"
    echo "==> Step 5 (bench): rebuild release rustata-cli & run live 10-DOI replication_w3 parity + serial release benchmark"
  else
    BUNDLE_MODE="parity"
    echo "==> Step 5 (bundles): rebuild release rustata-cli & run live 10-DOI replication_w3 parity (cached stata-se references, no timing)"
  fi
  cargo build --release --locked -p rustata-cli
  RUSTATA_STATA_MODE=live RUSTATA_BUNDLES=1 RUSTATA_BENCH="$RUN_BENCH" \
    cargo test -p rustata-stata-test --test replication_w3 -- --nocapture
  REPORT_TARGET="${CARGO_TARGET_DIR:-target}"
  if [[ "$REPORT_TARGET" != /* ]]; then
    REPORT_TARGET="$REPO_ROOT/$REPORT_TARGET"
  fi
  python3 - "$REPORT_TARGET/replication-report.json" "$BUNDLE_MODE" <<'PY'
import json
import sys

path, mode = sys.argv[1], sys.argv[2]
with open(path, encoding="utf-8") as fh:
    report = json.load(fh)
summary = report["summary"]
problems = []
if report.get("mode") != mode:
    problems.append(f"mode {report.get('mode')!r}, expected {mode!r}")
if report.get("benchmarks_enabled") != (mode == "benchmark"):
    problems.append(f"benchmarks_enabled={report.get('benchmarks_enabled')}")
if report.get("benchmarks_complete") != (mode == "benchmark"):
    problems.append(f"benchmarks_complete={report.get('benchmarks_complete')}")
if report.get("filtered") or report.get("workflow_filter") is not None:
    problems.append("the report is a filtered subset")
if not summary.get("all_passed"):
    problems.append("summary.all_passed is false")
if summary.get("workflows_reported") != report.get("denominator"):
    problems.append(
        f"{summary.get('workflows_reported')} of {report.get('denominator')} workflows reported"
    )
if problems:
    sys.exit(f"FAIL: {path}: " + "; ".join(problems))
print(
    f"REPLICATION REPORT PASS ({mode}): {summary['parity_passed']}/{report['denominator']} "
    f"workflows, {summary['observables_verified']}/{summary['observables_total']} observables, "
    f"{summary['traces_verified']}/{summary['traces_required']} W3 traces, stata-se reference "
    f"cache {summary['reference_cache_hits']} hit / {summary['reference_cache_misses']} miss / "
    f"{summary['reference_cache_refreshed']} refreshed / {summary['reference_cache_disabled']} disabled"
)
PY
fi

echo "WORKBENCH RELEASE VERIFICATION: PASS"
