---
title: "ADR: Bit-identical numerical parity contract for Mata Track 1 SIMD, fusion, and bytecode"
type: adr
status: accepted (revised 2026-12-12 after triple-model convergence review)
date: 2026-12-12
---

# ADR: Bit-Identical Numerical Parity Contract for Mata

## Context

The Mata performance work introduces `MissingState` tracking, `pulp` SIMD kernels, expression fusion, tiny-kernel specializations, a flat register bytecode VM, and (if gated in) a native Cranelift JIT in `crates/rustata-mata/`. Review demonstrated that floating-point reassociation—even in a fixed 4-lane tree on `sum()`, `rowsum()`, `mean()`, or 1D dot products—causes catastrophic-cancellation discrepancies exceeding `1e-12` (e.g., `(1e16, 1, -1e16, 1)` gives `1` sequentially vs. `0` in a 4-lane fold), leaks into single-column `colsum()` via `sum_reals_fast` in `crates/rustata-mata/src/stdlib.rs`, breaks four bitwise identities currently relied on across Mata (`(X*b)[i] == X[i,.]*b`, `x'y == cross(x,y)`, `sum(x) == colsum(x)`, `mean(X)[j] == mean(X[.,j])`), conflicts with black-box-pinned BLAS lane order (`lanes_dot` in `crates/rustata-mata/src/linalg.rs`), risks colliding with the `rdperm` parity work, and complicates cross-ISA (`AVX-512` / `AVX2` / `NEON` / `WASM SIMD128`) and lazy-transpose `to_bits()` equivalence. Meanwhile, **100% of Track 1's core optimizations** (`MissingState` branch/allocation elimination, elementwise & output-vectorized `i-p-j` SIMD, per-operator-masked fusion, expression-level lazy transpose, register bytecode, zero-alloc structs, and tiny-kernel specialization) can be implemented **strictly bit-identically**.

## Decision

Adopt a **100% bit-identical (`to_bits()`) numerical parity contract** for all of its first track (Track 1) at `threads = 1` across native (x86-64, ARM64) and Browser WASM (`wasm32-unknown-unknown +simd128`):

1. **Bit-identical invariant across every Track 1 kernel, layout, fusion, and runtime path:**
   - **Missing & out-of-range propagation at every virtual operator boundary:** All 27 Stata missing codes and total ordering (`finite < . < .a < … < .z`) are preserved identically. NaN, `±Inf`, and `|x| > MAX_MATA_DOUBLE` (including IEEE finite values in `[2^1023, 2^1024)`) coerce to `.` at every operator boundary. Because `MataReal::MISSING` (`2^1023`) is a finite IEEE double, fused SIMD chains MUST carry explicit per-lane missing masks (or internal `f64::NAN` arithmetic propagation with explicit lane masks for comparisons/select/reductions) so overflowed intermediates propagate missingness through subsequent operations (e.g., `(6e307 + 6e307) :* 0` MUST yield `.`, never `0`). Never contract cross-operator FMA or fold an addition into an unclamped product accumulator.
   - **Exact special semantics:** `0 * .` = `.`; `1/0` = `.`; any missing term in a matrix product yields `.`; exact signed-zero bits (`+0.0` accumulator seeding in `matmul`; first-value tie preservation in `min`/`max`); exact integer/comparison/truncation semantics; pass-by-reference aliasing; `isfleeting()` lvalue introspection; unset-local `0×0` creation on calls; structural `st_view` invalidation (`r(3498)`); recoverable OOM (`r(3900)`); and exact `mt64` RNG draw count and sequence.
   - **Bit-identical SIMD & preserved sequential reductions:**
     - Elementwise binary ops (`+`, `-`, `:*`, `:/`), correctly rounded unary ops (`-`, `abs`, `sqrt`), broadcasts, and `colon_compare` vectorize across lanes with exact per-lane missing/band checking (transcendental unary ops stay on their existing scalar routines so cross-platform bits stay untouched).
     - Output-vectorized `i-p-j` `matmul`, `cross`, `colsum`, and multi-column `mean(k >= 2)` vectorize across output columns `j` while preserving **exact `p` / `i` sequential accumulation order**, exact `X'X` / `cross(X, X)` symmetry (`issymmetric()`), and bit-identical results across x86-64, ARM64, and WASM.
     - Single-output reductions (`sum`, `rowsum`, `mean` for `k == 1`, and 1D dot) retain **exact left-to-right sequential accumulation order** in Track 1 (still gaining `MissingState::None` branch and complete-row-index allocation elimination), preserving all four bitwise identities (`(X*b)[i] == X[i,.]*b`, `x'y == cross(x,y)`, `sum(x) == colsum(x)`, `mean(X)[j] == mean(X[.,j])`) and allowing lazy-transpose reductions (`colsum(A')`, `rowsum(A')`, `mean(A')`) to remain bit-identical to unfused execution.
     - Black-box-pinned linear-algebra primitives (`lanes_dot`, `reflector_dot`, `dnrm2`) and all 10 `quad*` functions (`quadsum`, `quadcolsum`, `quadrowsum`, `quadrunningsum`, `quadcross`, `quadcrossdev`, `quadmean`, `quadvariance`, `quadmeanvariance`, `quadcorrelation`) are **explicitly excluded by name** from SIMD reassociation and retain their exact existing accumulation order (`QuadSum` in logical row-major order for `quad*`).
   - **Exact algorithm specialization for tiny kernels:**
     - `n <= 2` `polyroots()` specializes the complete existing `eigen::dgeev` path on fixed stack storage: `dgebal` isolation (`ilo == ihi` short-circuit), the exact 2×2 `dlahqr` subdiagonal deflation predicate, `dlanv2`, and `eigen_order`, preserving missing-before-trimming, trailing zeros, and `1×0` constant output.
     - `2×2`/`3×3` `invsym()` (`order.is_none()`) and `cholinv()` unroll the exact existing lower-triangle sweep/Cholesky operations (preserving `1e-9`/`1e-19` tolerances and tie-breaking).
     - No algorithm substitution (`Citardauq`, `ad - bc`, Cardano cubics) without measured demand and a separate ADR amendment.
   - **End-to-end pivot invariance:** Exact `p` / `i` accumulation order keeps pivot selection and tie-breaking for `hqrdp()`/`qrsolve()`, `invsym()`, and `eigensystem()` bit-invariant across identical inputs (verified on a collinear non-integer design corpus).
   - **Zero unsafe fast-math:** Never enable `-ffast-math` or NaN-assuming contractions.

2. **Deferred reassociation (out of scope for Track 1):**
   - Any future non-bit-identical optimization—whether large-matrix blocked `faer` GEMM or fixed-lane multi-accumulator 1D reductions—is **excluded from Track 1**. Admitting one later requires: (a) idle-host profile evidence, taken after Track 1, showing material remaining cost, (b) the `rdperm` parity fixes already landed, (c) a separate ADR amendment specifying exact symmetry/pivot/lane rules (where any black-box-pinned order always overrides a generic tree), and (d) explicit live gauntlet verification on `#20`, `#23`, `#25`, and Track B.

3. **Verification tolerances & independent oracle axis:**
   - **Independent reference-vs-optimized Mata equivalence oracle:** Fuzzes the 2D matrix `(engine ∈ {Ast, Fast, Bytecode} × kernels ∈ {Ref, Opt})` **and** cross-binary against a frozen earlier `rustata-cli` (`$BASELINE_CLI`, SHA-pinned, never rolling). Every comparison across Track 1 MUST be **strictly bit-identical (`to_bits()`, exact missing tags, exact signed zeros, exact shapes/types, exact RNG state, exact return codes)** across x86-64, ARM64, and Node WASM `+simd128`.
   - **Live differential & corpus parity against StataNow/SE 19.5:** General differential schema default `rtol = 1e-7, atol = 1e-8` (`crates/rustata-stata-test/src/schema.rs:8-9`), Papers 11–30 gauntlet `rtol = 1e-6, atol = 1e-8` (with per-case overrides where declared).

## Consequences

- Eliminates cross-CPU nondeterminism, `issymmetric(X'X)` drift, collinear pivot flips, bitwise-identity regressions, and permutation-test threshold flips across all of Track 1 (`threads = 1`).
- Provides a single, zero-exception `to_bits()` regression oracle against both an independent scalar reference kernel mode and a frozen earlier baseline binary across native and Browser WASM (`+simd128`).
- Avoids any risk of colliding with the `rdperm` parity fixes while leaving an explicit, evidence-gated path for future reassociating reductions or large-matrix GEMM if later profiling ever justifies them.
