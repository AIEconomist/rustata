# ADR: Multi-Core CPU Parallelism (Free Stata/MP) & Determinism Policy

- **Status:** Accepted
- **Date:** 2026-12-13

## Context

Before this decision, Rustata executed single-threaded across estimators (`fixreg_bridge::make_ctx(&cancel, 1)`), dense linear algebra (`faer::Par::Seq`), and dataset wrangling (`sort`, `gsort`, `bysort`, `collapse`, `merge`, `egen`, `gtools`). Modern developer workstations and compute nodes provide 8–32+ CPU cores; Stata/MP charges a substantial license premium for multi-core execution while Rustata already links `rayon` via `faer` and `fixreg-core`.

At the same time, Rustata's differential parity gates (saved Stata results, ten published papers, twenty more, and `rustata-doc-fuzz`) require bit-reproducible serial baseline parity against StataNow/SE 19.5 (`threads = 1`).

## Decision

### 1. Single-Owner Session Processor State

`StataSession` is the single owner of processor configuration:

- `c(processors_max)`, `c(processors_lic)`, and `c(processors_mach)` equal host `std::thread::available_parallelism()` on native targets (`1` on `wasm32-unknown-unknown`).
- `c(MP)` is `1` when `processors_max > 1` on native targets (`0` on single-core hosts and `wasm32`).
- `c(processors)` is initialized with strict precedence:
  1. Explicit CLI `--threads <N>` (or programmatic `StataSession::set_processors(n)`)
  2. `RUSTATA_THREADS` environment variable
  3. `RAYON_NUM_THREADS` environment variable
  4. Default: `c(processors_max)` on native (`1` on `wasm32`).
- `set processors <#>` (min abbrev `proc`, accepting `, permanently`) clamps valid positive integers into `1..=c(processors_max)` (emitting a note if clamped) and rejects `0`, negative, fractional, or non-numeric arguments with `r(198)`.

### 2. Bounded Scoped Pools & Zero Global Pool Pollution

- `faer`'s global parallelism stays initialized to `Par::Seq` (via `std::sync::Once`) so `threads == 1` sessions and small matrix solves never contend on Rayon's global thread pool.
- Parallel Rustata kernel operations run ONLY inside a bounded single-slot cached `rayon::ThreadPool` (`crate::parallel::try_run_in_pool(threads, ...)`). Changing thread count replaces the previous pool and resetting to `set processors 1` drops it, bounding retained workers to at most `c(processors_max)` rather than `O(P^2)`. If thread-pool creation fails (for example under a tight `RLIMIT_NPROC`), `try_run_in_pool` returns `None` and callers fall back to genuine serial code without ever invoking Rayon's global pool.
- `fixreg-core` receives `session.processors()` directly through `fixreg_bridge::make_ctx(&cancel, session.processors())` and manages its own scoped worker pool per solver call (capped to `work.div_ceil(16_384)` threads), preserving cooperative `CancelToken` interruption and fixed-chunk (`CHUNK = 16_384`) bit-identical reductions across `reghdfe`, `areg`, `ppmlhdfe`, `ivreghdfe`, and `ivreg2`.
- All `rayon` and `Par::rayon` paths are `#[cfg(not(target_arch = "wasm32"))]` gated so `crates/rustata-wasm` compiles cleanly for `wasm32-unknown-unknown` with zero threading dependencies.

### 3. Determinism & Floating-Point Reduction Tolerance Policy

Tolerances below apply to well-conditioned datasets (floating-point rounding of `f64` summation order can always be magnified by adversarial catastrophic cancellation when non-compensated serial sums lose low-order bits).

| Operation | `threads = 1` vs `threads > 1` | `threads = N` vs `threads = M` (`N, M >= 2`) |
|---|---|---|
| `sort` / `bysort` / `gsort` / `permute_rows` | **Bit-for-bit identical** (unique `row_idx` tie-breakers for numeric keys; stable parallel merge sort for string/multi-key) | **Bit-for-bit identical** |
| `group_rows_sorted` / `merge` / `gtools` grouping | **Bit-for-bit identical** (including deterministic variable-order error reporting on `merge`) | **Bit-for-bit identical** |
| `egen` (`total`/`mean`/`count`/`min`/`max`/`sd`/`median`/`pctile`) | **Bit-for-bit identical** (each group reduces its rows in exact ascending row order; parallelized across groups when `n_groups >= 2`) | **Bit-for-bit identical** |
| `collapse` row-picking (`first`/`last`/`min`/`max`/`count`) | **Bit-for-bit identical** | **Bit-for-bit identical** |
| `collapse` float reductions (`mean`/`sum`/`sd`/`percent`) | **Bit-for-bit identical** (identical per-group order and group-subtotal denominator for `(percent)`) | **Bit-for-bit identical** |
| `regress` tall-skinny TSQR (`n >= 32,768`, `k < 64`) | Within `rtol = 1e-11` on well-conditioned designs (`e(b)`, `e(V)`) | **Bit-for-bit identical** (fixed `16_384`-row chunks stacked in chunk order) |
| `regress` wide `faer` QR (`n*k^2 >= 250,000`, `n < 32,768` or `k >= 64`) | Within `rtol = 1e-11` on well-conditioned designs (`e(b)`, `e(V)`) | Within `~1e-14` (`faer::Par::rayon` dynamic tile reduction order depends on thread count) |
| `reghdfe` / `areg` / `ppmlhdfe` / `ivreghdfe` / `ivreg2` (`fixreg-core`) | **Bit-for-bit identical** for `fixreg-core` projections (fixed `16_384`-row chunks combined in chunk order; note: multi-way clustered `ivreg2` `e(rkf)` uses a pre-existing `HashMap` accumulation outside `fixreg-core`) | **Bit-for-bit identical** for `fixreg-core` projections |
| `ColumnSummary` (`min`/`max`/`count`/`missing_tags`/histogram bins) | **Bit-for-bit identical** (tall columns `>= 262,144` rows always use the same fixed-chunk `16_384` Neumaier-compensated scan across `threads == 1`, `threads >= 2`, and pool-creation fallback) | **Bit-for-bit identical** |

### 4. Mandatory Serial Parity Pinning

All StataNow/SE 19.5 parity harnesses (`rustata_adapter`, `report/bench`, `gauntlet_w2`, and `doc_fuzz` in `live`/`diff`/`capture` modes) explicitly pin `RUSTATA_THREADS=1` and `RAYON_NUM_THREADS=1` (and `--threads 1` where the target binary is guaranteed current; `doc_fuzz` uses env vars so `--mode diff` stays compatible with older baseline binaries). Multi-thread equivalence is verified separately by `rustata-doc-fuzz --mode mt --threads <N>` (`rtol = 1e-12, atol = 1e-12`, including threshold-crossing cases for wide QR, TSQR, `fixreg-core`, `sort`, `collapse`, `egen`, and `merge`) and `crates/rustata-kernel/tests/kernel_regressions/mp_scaling.rs`.
