# Checks, from fastest to slowest

[CONTRIBUTING.md](../../CONTRIBUTING.md) covers what a pull request needs: the first section below. Maintainers run the rest before speed changes and releases.

## Every push: offline, no Stata

`.githooks/pre-push` runs all of it. While you work, run only the suite you are changing:

```bash
cargo test --locked -p rustata-stata-test --test estimation_parity
cargo test --locked -p rustata-stata-test --test data_parity
cargo test --locked -p rustata-stata-test --test graphics_parity
cargo test --locked -p rustata-stata-test --test mata_lang_parity
cargo test --locked -p rustata-stata-test --test community_parity
cargo test --locked -p rustata-stata-test --test harness_and_manifest
```

- **What the hook checks:** forbidden files (`scripts/pre-push-guard.sh`), formatting, clippy with warnings denied, every workspace test against the saved Stata results, and a WebAssembly build where that target is installed.
- **All tests, faster:** `scripts/run-gates.sh tests` runs the same tests as `cargo test --workspace`, four test programs at a time. The hook uses it too.
- **Repeated pushes:** the guard always runs. The rest is skipped when the working tree is clean and the same files, toolchain and settings passed on this clone in the last 7 days (`scripts/pre-push-receipt.sh`). `RUSTATA_PREPUSH_FULL=1 git push` runs everything anyway.
- **One kernel build for all of these:** `crates/rustata-test-features` gives every test build the same third-party features, so switching between suites reuses the compiled kernel. If `harness_and_manifest one_feature_graph` fails after a dependency change, add the feature it names there. A changed `CARGO_PROFILE_*` or `RUSTFLAGS` value builds everything again, so keep one set of values per checkout.
- **Backtraces:** test builds carry no line numbers. Set `CARGO_PROFILE_DEV_DEBUG=line-tables-only` for one command to get them.

## Speed changes: is every answer still the same?

These compare two builds, or two settings, on many generated do-files. `$BASELINE` is a `rustata-cli` built from the commit before the change.

```bash
cargo build --release --locked --bin rustata-cli --bin rustata-doc-fuzz --bin rustata-mata-fuzz

# Commands, old build against new
target/release/rustata-doc-fuzz --mode diff --suite all --cases 1000 \
  --baseline "$BASELINE" --candidate target/release/rustata-cli

# Mata, bit for bit
target/release/rustata-mata-fuzz --cases 500 \
  --baseline "$BASELINE" --baseline-sha256 "$(sha256sum "$BASELINE" | cut -d' ' -f1)" \
  --candidate target/release/rustata-cli

# One thread against four
target/release/rustata-doc-fuzz --mode mt --suite all --cases 500 --threads 4 \
  --candidate target/release/rustata-cli

# The browser build
scripts/build-wasm.sh
node scripts/test-wasm-mata.mjs --require-depth-200

# Against live Stata
RUSTATA_FUZZ=1 target/release/rustata-doc-fuzz --mode live --suite all --cases 200
```

`rustata-doc-fuzz` makes its do-files from descriptions of commands. Five are in this repository (`crates/rustata-stata-test/doc_specs`). The others were made from Stata's manuals and are not published, so `--suite all` covers less without them, and the program says so. `RUSTATA_DOC_SPECS_DIR` names a folder of your own.

When one of them finds a difference, cut it down to one small do-file, record what Stata does and add it to the suite it belongs to. Don't commit the generated cases.

## Releases: live Stata and published papers

These need Linux, StataNow/SE 19.5 with the add-on packages the papers use, and the papers' files, which are not in this repository. This downloads the files of the ten papers from their public archives and checks them:

```bash
RUSTATA_BUNDLES=1 cargo test -p rustata-stata-test --test harness_and_manifest \
  provision_bundle_cache -- --ignored --nocapture
```

The twenty more, and the sources of the community packages, are in folders only the maintainers have. Tests that need them skip themselves and say so.

```bash
# Every test, with Stata running beside Rustata
RUSTATA_STATA_MODE=live cargo test --workspace

# Ten published papers
cargo build --release --locked -p rustata-cli
RUSTATA_STATA_MODE=live RUSTATA_BUNDLES=1 \
  cargo test -p rustata-stata-test --test replication_w3 -- --nocapture

# Twenty more (maintainers)
RUSTATA_STATA_MODE=live RUSTATA_GAUNTLET_W2=1 \
  cargo test -p rustata-stata-test --test gauntlet_papers_11_30 -- --nocapture

# Command line, workbench, browser tests and desktop app, with timings
scripts/verify-workbench-release.sh --bench
```

Timings count only from an otherwise idle machine, one job at a time. A run on part of the papers is marked `filtered: true` and never counts for a release.

`target/replication-report.{json,md}` holds the result for the ten papers. These variables change that run:

| Variable | Effect |
|---|---|
| `RUSTATA_BENCH=1` | Adds the timed runs. Any missing, failed or timed-out repetition fails the report. |
| `RUSTATA_PARITY_JOBS=<n>` | How many programs run at once when nothing is timed. Default: 4, or the number of cores if lower. |
| `RUSTATA_STATA_REF_CACHE=<folder>` | Where Stata's results are kept between runs. Default: `$HOME/.cache/rustata-stata-ref-cache`; `off` keeps none. Any change to the paper, the test harness, the packages or Stata itself makes an entry invalid. |
| `RUSTATA_REFRESH_STATA_CACHE=1` | Runs Stata again even if a result is saved. |
| `RUSTATA_WORKFLOW_FILTER=W3-1,W3-2` | Runs only these papers. |

## Shared build machine

For a machine where several checkouts build at the same time:

- **One target folder per checkout.** Cargo decides by file times whether a crate is up to date, so a folder shared by two checkouts can link the other one's kernel, and the tests then pass on old code.
- **No builds in a `/tmp` that lives in memory.** Compiling the kernel is large. Use `/var/tmp` for big scratch files.
- **A limit on kernel compiles.** Each one needs 4 to 7 GB. `scripts/rustc-compile-slots.sh` lets six run at once and makes the others wait, for at most 15 minutes. Its header explains how to install it. If a build seems stuck at `rustata-kernel`, it is probably waiting: `RUSTC_COMPILE_SLOTS=0` skips the limit for one command.
