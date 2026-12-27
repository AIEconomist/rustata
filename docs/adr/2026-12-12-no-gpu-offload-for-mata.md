---
title: "ADR: No GPU, Metal, or WebGPU offload for Mata execution"
type: adr
status: accepted
date: 2026-12-12
---

# ADR: No GPU, Metal, or WebGPU Offload for Mata Execution

## Context

While evaluating next-generation compiler and runtime investments for `rustata-mata`, GPU compute offload (CUDA, Metal, Vulkan, WebGPU) was evaluated alongside CPU memory/layout optimization (`MissingState`, blocked transpose), CPU SIMD (`pulp`), a flat register bytecode VM, optional native Cranelift JIT, and multi-core CPU parallelism.

## Decision

Keep GPU, Metal, and WebGPU compute offload **explicitly out of scope** for `rustata-mata` and Rustata's core econometrics runtime.

## Rationale

1. **Workload profile mismatch:** Measured profiles of Rustata's Mata-heavy econometrics **replication workflows** (`#25 sdid`, `#23 regsensitivity`, `#20 rdperm`, `W3-5 randcmd`) are dominated by fine-grained matrix/vector operations, scalar loops, struct member lookups, and resampling iterations where dispatch latency and host↔device data transfer overhead would dominate compute time.
2. **Double-precision (`f64`) requirement:** Stata and Mata parity require IEEE-754 `f64` arithmetic with exact 27-code missing-value semantics throughout. Many consumer GPUs and Apple Silicon Metal GPUs prioritize `f32`/`f16` throughput over native `f64`, eroding theoretical GPU speedups relative to wide CPU SIMD (`AVX2`/`NEON`) + multi-core CPU.
3. **Single-binary portability & maintenance boundary:** Rustata targets a single 100% pure-Rust binary across Linux, macOS, Windows, and Browser WASM (`wasm32-unknown-unknown +simd128`) with zero GPU driver dependencies. Introducing shader pipelines, driver-specific floating-point behavior, and GPU memory-management failure modes adds severe maintenance and parity risk without clear end-to-end gain on econometrics workloads.

## Consequences

- Performance engineering focuses exclusively on CPU layout (`MissingState`, cache-blocked / lazy expression transpose, bounded scratch recycling), deterministic CPU SIMD (`pulp`), register bytecode + bit-identical fusion, evidence-gated native Cranelift JIT, and CPU multi-core parallelism (including auto-parallel Mata loops).
- Revisit only if a future Rustata workload exhibits measured high arithmetic intensity (`f64` dense ops), persistent device-resident data across many iterations, transfer costs amortized below end-to-end gains, and verified CPU multi-core saturation.
