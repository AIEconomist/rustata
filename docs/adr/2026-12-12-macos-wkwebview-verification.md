---
title: "ADR: macOS Apple Silicon WKWebView verification (Tauri v2 GO)"
type: adr
status: accepted
date: 2026-12-12
supersedes: null
related:
  - docs/adr/2026-12-07-desktop-workbench-tauri.md
---

# ADR: macOS Apple Silicon `WKWebView` Verification

## Context

`docs/adr/2026-12-07-desktop-workbench-tauri.md` adopted Tauri v2 (`crates/rustata-app`) over Electron/CEF and GPUI for the Rustata desktop workbench, with Linux verification completed and native macOS Apple Silicon `WKWebView` verification required before the first private-beta release.

On 2026-12-12, we built an unsigned `arm64` release bundle (`Rustata.app`) natively on Apple Silicon hardware and executed a head-to-head benchmark and functional audit comparing:
1. **Tauri v2 `Rustata.app`** (real macOS system `WKWebView` / WebKit `21624.5.1.11.3`),
2. **Google Chrome `159.0.8154.59`** against `rustata-cli serve` (measuring the Chromium / Electron performance & memory floor), and
3. **Playwright WebKit `27.2`** against `rustata-cli serve` (measuring standalone WebKit engine scrolling / rAF behavior).

### Hardware & Toolchain

| Property | Measured Environment |
|---|---|
| Hardware | Apple M1 Max (10-core `arm64`), 64 GiB RAM, 120 Hz ProMotion / 4K display |
| OS & System WebView | macOS 26.6.2 (Build `25G83`), Safari / `WebKit.framework` `21624.5.1.11.3` |
| Comparison Browsers | Google Chrome `159.0.8154.59`; Playwright WebKit `27.2` (`webkit-2388`) |
| Toolchain | `rustc 1.94.1`, Node `v22.23.4`, `@tauri-apps/cli@^2.9` |
| Stress Fixtures | `big_1m.dta` (`78.2 MiB`, 1,000,000 obs × 10 vars), `big_5000.do` (`168 KiB`, 5,000 lines), `plot_demo.do` |
| Bundle Size (pre-strip thin `arm64`) | `Rustata.app`: **36.29 MiB** uncompressed / **15 MiB** `.tar.gz` (`ui/dist`: `1.3 MiB`) |

## Measured Evidence

### 1. Cold Launch & Memory Footprint (macOS `footprint -f bytes` + RSS, summed across full process trees)

| Metric | Tauri v2 `Rustata.app` (4 procs) | Chrome `159` + `serve` (8 procs) | PW WebKit `27.2` + `serve` (6 procs) | Tauri vs Chrome |
|---|---:|---:|---:|---|
| **Cold launch to Ready (p50)** | **500.0 ms** (`open -n`: **571.7 ms**) | 765.4 ms | 1,057.5 ms | **35% faster** |
| **Cold launch + `big_1m.dta` arg (p50)** | **863.0 ms** | — | — | Live 1M-row grid < 1s |
| **Idle RSS / Physical Footprint** | **222.8 / 141.7 MiB** | 716.5 / 336.1 MiB | 425.2 / 163.9 MiB | **3.2× less RSS · 2.4× less FP** |
| **Loaded `big_1m.dta` RSS / FP** | **567.2 / 522.8 MiB** | 1,083.3 / 707.1 MiB | 777.9 / 494.4 MiB | **1.9× less RSS · 1.4× less FP** |
| **Peak 1M Scroll + `summarize` RSS / FP** | **710.9 / 650.4 MiB** | 1,483.9 / 1,185.9 MiB | 1,098.0 / 650.4 MiB | **2.1× less RSS · 1.8× less FP** |
| **Post-`clear all` + Plot RSS / FP** | **542.9 / 320.0 MiB** | 1,313.3 / 926.9 MiB | 1,255.2 / 738.8 MiB | **2.4× less RSS · 2.9× less FP** |

### 2. Core Workbench Operations

| Check | Tauri v2 `Rustata.app` (`WKWebView`) | Chrome `159` (`serve`) | PW WebKit `27.2` (`serve`) |
|---|---|---|---|
| **Open `big_1m.dta` → row 1 rendered** | **414.9 ms** | 340.6 ms | 367.3 ms |
| **1M-row virtual grid accuracy (1..1M)** | **5/5 PASS** (`rows 999,993–1,000,000`) | **5/5 PASS** | **5/5 PASS** |
| **`summarize` on 1M rows** | **31.9 ms** | 33.1 ms | 64.2 ms |
| **Continuous wheel scroll rAF** | Smooth (`+67 rows/burst`) | 120.0 FPS (p50 8.3 ms) | 60.0 FPS (WebKit 60 Hz cap) |
| **Open & execute `big_5000.do` (5,000 lines)** | **207.3 ms** open / **170.4 ms** exec | 49.8 ms / 98.2 ms | 74.4 ms / 127.4 ms |
| **Clipboard & Undo/Redo (`Cmd+C/V/Z/⇧Z`)** | **PASS** (native `NSPasteboard`) | **PASS** | **PASS** |
| **SVG plot + PNG (1440×900) / SVG / PDF export** | **PASS** (`Graph.svg` 13.9 KB, `Graph.png` 99 KB, PDF 99 KB) | **PASS** | **PASS** |
| **Native menus & shortcuts (`Cmd+Enter/O/S`)** | **PASS** (no double-fire, native `NSOpenPanel`, live `rustata_menu_state`) | **PASS** | **PASS** |
| **Cancel (`Cmd+.`, Menu, Button, CPU loop)** | **2.5–28.3 ms** (`sleep`), **14.8 ms** (5M loop) | 16.7–34.3 ms | 8.9–62.6 ms |
| **CSP & local network isolation** | **PASS** (`0` TCP/UDP sockets across all 4 PIDs via `lsof -i`) | Loopback only | Loopback only |

## Findings Resolved Before Beta Release

Verification surfaced two macOS P0 defects and one P1 latency quirk, all resolved in the same commit as this ADR:

1. **P0 — macOS `muda` main-thread panic in `cargo test`:** `native_menu_builds_with_every_item_for_this_platform` failed on macOS even under `-- --test-threads=1` because Rust's `libtest` always spawns a worker thread while AppKit/`muda::PlatformMenuItem` asserts `NSThread.isMainThread`.
   - **Fix:** Moved the test into a dedicated `harness = false` integration target (`crates/rustata-app/tests/native_menu_main_thread.rs`) so `cargo test --manifest-path crates/rustata-app/Cargo.toml --locked` executes it directly on `main()` across macOS, Linux, and Windows, and isolated test telemetry storage via `TelemetryConfigStorage::MemoryOnly` so integration runs never mutate the host user's `~/.config/rustata/telemetry.json`.
2. **P0 — `WKWebView`-only DataGrid sticky-header overscan bleed:** In `ui/src/data/DataGrid.tsx`, negative-translated overscan rows (`transform: translateY(${rows.top}px)`) rendered as a sibling after the `z-20` column header inside `dataGrid`, causing WebKit CoreAnimation to composite rows `n-2` and `n-1` on top of the column header in both Dark and Paper themes.
   - **Fix:** Wrapped the transformed rows container in `<div data-testid="data-grid-body" className="absolute inset-x-0 bottom-0 z-0" style={{ top: HEADER_HEIGHT, overflow: "clip", isolation: "isolate" }}>` with `top: 0` on the inner rows layer. Using `overflow: clip` (rather than `overflow: hidden`) clips overscan rows strictly below `HEADER_HEIGHT` without creating a scroll container, preserving horizontal `position: sticky; left: 0` on row headers.
3. **P1 — Cold `goto` jump latency in WebKit (128–161 ms vs Chrome's 42 ms):** Pure `dataset.page` RPC took 0.8–2.0 ms; the extra ~80–100 ms came from `DataGrid.tsx`'s 80 ms scroll-ensure throttle stamping `lastEnsure` on the outgoing render right before the `goto` offset applied.
   - **Fix:** Tracked `urgentOffset` on explicit `goto` ticks so the outgoing viewport skips stale fetches and the target slice invokes `cache.ensure` immediately at 0 ms.
4. **Release size hygiene:** Added `strip = "symbols"` to `[profile.release]` in `crates/rustata-app/Cargo.toml` to keep universal macOS `.dmg` artifacts lean.

## Decision

**GO on Tauri v2 (`Rustata.app`) for the beta and beyond.** Retain `docs/adr/2026-12-07-desktop-workbench-tauri.md` without switching to Electron/CEF or GPUI.

- **Why not Electron / CEF:** Even without Electron's extra Node runtime, Chromium already incurs **2.4× higher idle memory**, **2.1× higher peak RSS**, **2.9× higher post-clear resident footprint**, **+265 ms slower cold launch**, and ~150–250 MiB of installer payload. `WKWebView`'s only real gaps (60 Hz rAF cap on synthetic full-dataset sweeps and the 2-line CSS overscan clip fixed above) do not justify Electron's footprint or cold-start cost.
- **Why not GPUI:** The shared React/TypeScript workbench (`ui/dist`) already delivers sub-second 1M-row browsing, CodeMirror 6 Stata editing, publication SVG/PNG/PDF charts, and identical UX across Desktop (`Tauri v2`), remote servers (`rustata-cli serve`), and Browser WASM (`/play`).

## Consequences

- `crates/rustata-app` remains the canonical desktop shell for macOS Universal (`.dmg`), Windows x64 (`.msi`), and Linux x64 (`.deb`/`.AppImage`).
- `.github/workflows/workbench-release.yml` runs `cargo test --manifest-path crates/rustata-app/Cargo.toml --locked` uniformly across macOS, Windows, and Linux with main-thread native menu verification enabled on every platform.
- Minor non-blocking macOS UX polish items from the audit (non-empty `Help` submenu on macOS, native `NSSavePanel` for PlotCard SVG/PNG export) remain optional post-beta polish items.
