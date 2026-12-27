# ADR: Cross-Target Numeric Serialization & ULP Policy (`x86_64` / `aarch64` vs. `wasm32`)

- **Status:** Accepted
- **Date:** 2026-12-13

## Context

Comparing a shared CSV fixture exported via `export delimited` between native `x86_64` (`rustata-cli`) and `wasm32-unknown-unknown +simd128` (`crates/rustata-wasm`) showed a 1-digit difference in the final decimal place of an exported floating-point cell.

Root-cause investigation shows two independent properties interacting:

1. **Exact shortest-roundtrip serialization:** `format_stata_number(v: f64)` (`crates/rustata-kernel/src/session/types.rs`) formats finite non-integer `f64` values with Rust's IEEE-754 shortest-roundtrip `Display` formatter (Dragonbox/Ryū-equivalent), normalizes `-0.0` to `"0"`, formats exact integers with `|v| < 1e15` via `{:.0}`, and maps non-finite values to `"."`. For **identical `f64` bit patterns**, this mapping is a 100% deterministic bijection across `x86_64`, `aarch64`, and `wasm32`.
2. **Legitimate 1–5 ULP hardware / `libm` variance:**
   - Native Linux `x86_64` links host glibc `libm` for elementary transcendentals (`sin`, `cos`, `exp`, `ln`, `powf`, `tan`, etc.) and uses AVX2/FMA instructions inside dense linear algebra (`faer`), whereas `wasm32-unknown-unknown +simd128` uses Rust's portable `libm` and non-FMA IEEE-754 multiply-add.
   - A 1-ULP difference in `f64` (e.g., `0.32261591253339855` vs. `0.3226159125333985`, `5.55e-17` relative) is faithfully surfaced in the 16th–17th decimal digit by shortest-roundtrip CSV serialization.

Truncating CSV exports to fewer decimal digits would hide 1-ULP differences at the cost of breaking lossless `export delimited` → `import delimited` round-trips for double-precision empirical datasets.

## Decision

### 1. Preserve Lossless Shortest-Roundtrip Serialization

- `format_stata_number(f64)` and `export delimited` retain full IEEE-754 shortest-roundtrip decimal serialization (with `-0.0 -> "0"`, exact integer formatting for `fract() == 0.0 && abs() < 1e15`, and non-finite `-> "."`).
- `.dta` binary serialization writes exact IEEE-754 little-endian `f64`/`f32` payloads with canonical Stata missing-value bit patterns.
- `format_macro_number(f64)` retains Stata's fixed-field / scientific macro formatting rules deterministically across all targets.

### 2. Three-Tier Cross-Target Numeric Contract (`threads = 1`)

All comparisons between native (`x86_64` / `aarch64`, `threads = 1`) and browser WebAssembly (`wasm32-unknown-unknown +simd128`) obey the following tiered contract:

| Tier | Operations & Artifacts | Cross-Target Tolerance | CSV / `.dta` Comparison Rule |
|---|---|---|---|
| **Tier 0 — Exact IEEE-754 & Serialization** | `+`, `-`, `*`, `/`, `sqrt`, integer arithmetic, `abs`/`floor`/`ceil`/`round`/`mod`/`min`/`max`, serial `sum`, `import delimited` decimal parsing, `export delimited` & `.dta` serialization of identical bit patterns, `format_stata_number` / `format_macro_number` | **0 ULP (bit-for-bit identical)** | **Byte-for-byte identical** CSV and `.dta` outputs |
| **Tier 1 — Transcendentals & Special Functions** | `sin`, `cos`, `tan`, `asin`, `acos`, `atan`, `exp`, `ln`, `log10`, `^` (`powf`), `normal`, `invnormal`, `lnnormal`, `rnormal` / `runiform` transforms | **≤ 4 ULP** (`≤ 2 ULP` typical for single elementary calls; empirically `max_ulp = 1` across 2,160-cell probe) | Numeric cell comparison (`ulp <= 4`); never naive raw CSV SHA-256 |
| **Tier 2 — Dense Linear Algebra & Estimators** | `regress`, `reghdfe`, `ivreghdfe`, `ppmlhdfe`, `logit`, `probit`, `margins`, `ml`, Mata `qrsolve`/`cholesky`/`svd` on well-conditioned problems | **`rtol <= 1e-12`, `atol <= 1e-12`** (empirically `max_ulp = 5`, `max_rel = 7.09e-16` across OLS/FE/IV/logit probe) | Numeric cell comparison within `rtol = 1e-12, atol = 1e-12` |

### 3. Automated Enforcement

1. **Offline pure-Rust golden serialization tests (`crates/rustata-kernel/src/session/types.rs`):** Pin exact IEEE-754 bit patterns (`f64::from_bits`) to expected `format_stata_number` and `format_macro_number` strings, running under native `cargo test --workspace` and `crates/rustata-wasm` host tests so serialization cannot drift across Rust toolchain upgrades.
2. **Cross-target live verifier (`scripts/verify-cross-target-numeric-policy.mjs`):** Runs identical scripts against both `target/release/rustata-cli --threads 1` (`x86_64`) and `ui/public/wasm/rustata_wasm_bg.wasm` (`wasm32-unknown-unknown +simd128` via Node V8), enforcing byte-for-byte Tier 0 identity (CSV + `.dta` + lossless `import delimited, asdouble` round-trip + macro formatting), `<= 4 ULP` on Tier 1 transcendentals and Tutorial 1 `synthetic_auto.csv`, and `rtol <= 1e-12, atol <= 1e-12` on Tier 2 estimators (`regress`, `reghdfe`, `ivreghdfe`, `logit`).

## Consequences

- Double-precision `export delimited` → `import delimited` round-trips remain bit-exact on every target.
- Any unexpected regression in serialization, decimal parsing, or exact IEEE-754 arithmetic fails Tier 0 immediately.
- Cross-target parity tests and release harnesses distinguish genuine numerical regressions from expected 1-ULP `libm` / FMA differences in the final decimal digit.
