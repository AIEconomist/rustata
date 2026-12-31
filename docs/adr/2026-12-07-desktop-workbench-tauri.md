---
title: "ADR: Tauri v2 desktop workbench and rustata-protocol remote web mode"
type: adr
status: accepted
date: 2026-12-07
---

# ADR: Tauri v2 Desktop Workbench and `rustata-protocol` Remote Web Mode

## Context

Workstream 1 establishes Rustata as a standalone 100% pure-Rust Stata engine (`rustata-kernel`) and CLI (`rustata-cli`). Everyday empirical economists also expect a "just install it and open a `.dta` or `.do` file" desktop workbench comparable to Stata or RStudio/Positron — without Stata's ~1.5 GB footprint, commercial license barrier, or legacy UI.

A late-2026 evaluation of Rust desktop UI frameworks (Tauri v2, GPUI, Dioxus, Slint, Iced, egui, Electron) shows:
- **GPUI** delivers native GPU speed on macOS, but remains pre-1.0 with an editor-specific API, lagging Windows polish (critical since a majority of academic and policy Stata users run Windows), and no drop-in ecosystem for code editing, virtualized million-row data grids, or interactive statistical graphics.
- **Dioxus**, **Iced**, **Slint**, and **egui** require hand-building a Stata code editor, virtualized tabular data browser, and interactive chart/table viewer from scratch (and Dioxus desktop still embeds the same OS webview as Tauri).
- **Electron** bundles Chromium (~150–250 MB) and adds an unnecessary Node/IPC runtime in front of an engine already written in Rust.
- **Tauri v2** (`tauri 2.13`, MIT/Apache-2.0, MSRV 1.92) embeds the OS system webview (`WebKit`/`WebView2`/`WebKitGTK`), produces ~10–15 MB native installers (`.dmg`, `.msi`, `.AppImage`), supports native menus, `.dta`/`.do` file associations, and signed auto-updates, and invokes `rustata-kernel` in-process.

## Decision

1. **Adopt Tauri v2 (`crates/rustata-app`) in an excluded standalone Cargo workspace (`exclude = ["crates/rustata-app"]` in root `Cargo.toml`):**
   - `crates/rustata-app` maintains its own `Cargo.toml` and `Cargo.lock` (referencing `rustata-protocol` and `rustata-kernel` by path) and is built/checked by explicit manifest path (`--manifest-path crates/rustata-app/Cargo.toml`) after the locked `ui/` frontend build produces `ui/dist`.
   - This keeps the root pure-Rust workspace (`cargo fmt`, `cargo clippy --workspace`, `cargo test --workspace`, and default `rustata-cli` release builds) **100% independent of Node, `ui/dist`, and GTK/WebKit system libraries**.
2. **Decouple UI transport behind `crates/rustata-protocol`:**
   - Define a narrow, versioned JSON-RPC 2.0 + streaming event protocol wrapping a serialized per-session worker over `StataSession` (cancellable `eval`/`run_file`, bounded paged dataset viewport with dataset revision & cached column histogram summaries, structured `EstimationCard` payloads with LaTeX/Markdown/CSV exporters, `r()`/`e()`/macro/stored-model snapshots, and `PlotSpec` rendering data).
   - `rustata-kernel` remains 100% pure Rust with zero protocol, web, Node, or GUI dependencies.
3. **Ship `rustata-cli serve` (Axum HTTP + WebSocket over the exact same `ui/dist`):**
   - `rustata-cli` stays independent of `ui/dist` at compile time by serving built frontend assets at runtime from `--assets-dir` or the installed sibling path (`../share/rustata/ui` relative to the executable), failing fast if `index.html` is absent (single-binary UI embedding is deferred as a future packaging enhancement rather than adding an unowned W4 Cargo feature).
   - Enforce a browser-compatible client authority contract on `serve`: per-launch/session bearer token verified via `POST /api/auth/session` to mint a short-lived `HttpOnly; SameSite=Strict` session cookie for browser HTTP RPC and WebSocket upgrades (with direct `Authorization: Bearer` also supported for non-browser HTTP/WS clients), strict `Host` validation on all routes and `Origin` validation on authenticated RPC/WS upgrades, loopback-only default (`127.0.0.1`) with explicit protected non-loopback opt-in, bounded request/page/message sizes, and unified `--workspace-root` (defaulting to the canonicalized startup CWD) filesystem confinement applied consistently to RPC file operations AND all file paths reached via evaluated Stata commands (`use`, `save`, `do`, `run`, `include`, `import`, `export`, `merge`, `append`, `file open`, `mkdir`, `erase`, `cd`, `adopath`, `graph export`).
4. **Which files a session reaches (amended 2026-12-30):**
   - `serve` keeps to `--workspace-root`, because its client may be another computer. The browser version keeps to the files its user imports; it has no others.
   - The desktop app reaches every file its user can, like Stata and `rustata run`: published do-files start with `cd` to a folder on any drive, and whoever types the commands already owns the files. A host asks for this with `FileAccess::Everywhere`; the default stays `FileAccess::Workspace`. An installed Stata and `shell` stay closed in the app, and private network addresses are refused in both.
5. **Linux verification boundary:**
   - On Ubuntu 26.04 Linux, verify: (a) clean-checkout pure-Rust workspace + CLI without `ui/dist` inside a temporary git worktree, (b) packaged-asset isolated launch staging ONLY `rustata-cli` + built `ui/dist` into `/tmp/isolated-workbench/{bin,share/rustata/ui}` launched from an empty directory outside the checkout (with checkout assets hidden/missing-asset fail-fast verified), fetching `index.html` plus BOTH its referenced entry `<script type="module">` (`Content-Type` `text/javascript` or `application/javascript`) and `<link rel="stylesheet">` (`Content-Type` `text/css`) with HTTP 200 and non-empty bodies, (c) `ui/` Vite build + Vitest + pinned Playwright Chromium E2E against live `rustata-cli serve`, and (d) standalone `crates/rustata-app` `--locked` check/test/Linux compile with Ubuntu `libwebkit2gtk-4.1-dev` + `libgtk-3-dev`.
   - macOS `.dmg` and Windows `.msi` signing/packaging and OS file-open double-click integration remain explicitly documented native-OS release verification steps.

## Consequences

- Routine `.githooks/pre-push` stays fast and pure-Rust clean even on headless environments without GTK/WebKit or Node.
- Desktop users get a ~10–15 MB single-installer workbench, while remote Linux/HPC users get the identical browser workbench via `rustata-cli serve`.
- All GUI development occurs in Workstream 4 (`W4`), after Workstreams 2 and 3 harden Stata language/wrangling, disk `.ado` execution, Mata VM, and the 10-bundle replication test suite.
