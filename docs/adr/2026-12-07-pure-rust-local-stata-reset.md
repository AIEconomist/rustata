---
title: "ADR: Pure-Rust Stata runtime reset with local Stata differential testing"
type: adr
status: accepted
date: 2026-12-07
---

# ADR: Pure-Rust Stata Runtime Reset With Local Stata Differential Testing

## Context

The first design (August 2026) checked results against a remote Stata 14.2 IC install, ran estimation in Python subprocesses, admitted commands through YAML evidence files, measured progress on a fixed set of 25 workflows, and deferred Mata and the desktop app to later stages. That process slowed work down far more than the runtime itself did, and 13 of the 25 sampled workflows already required Stata 15 or later.

Development now happens on Linux with a licensed local copy of modern Stata, fast local pre-push gates, and mature pure-Rust econometrics and Stata I/O crates available (`fixreg-core`, `faer`, `statrs`, `argmin`, `polars`, `dta`).

## Decision

1. **100% pure Rust runtime (single-binary goal).** Retire all Python subprocess delegates (`.venv-delegate`, `scripts/delegates/`) and build directly on pure-Rust crates: `polars` + `dta` / upgraded `polars-readstat-rs` for data and `.dta`/CSV/Excel I/O, `fixreg-core` (MIT, `leoliu0/fixreg`) for OLS/FE/IV/PPML/FE-logit + VCEs, and `faer` + `statrs` + `argmin` for linear algebra, distributions, optimization, and future Mata execution. Standard OSI-licensed crates (MIT/Apache-2.0) are the default.
2. **Real replication bundles as demand pull; no artificial feature bans.** Priorities are driven by running real open **replication bundles** end-to-end, including public AEA and World Bank **replication workflows**. Start with CLI + clean library API (`StataSession`), while keeping Mata, ado execution, TUI, and GUI unlocked whenever engineering or user value justifies them.
3. **Direct local Stata differential testing; remove 14.2 and YAML compliance bureaucracy.** Verify behavior directly by running the same `.do` programs in a licensed local Stata and in Rustata and comparing datasets, returns, and estimates (saving lightweight JSON golden snapshots where useful for offline checks). Remove the retired remote Stata 14.2 artifacts and broker wrappers, YAML command/workflow/evidence admission walls (`CompatibilityMatrix`, `RuntimeClaimScope`, `evidence`), and the fixed 25-workflow progress measure. If a Stata feature is implemented, it runs; if not, it returns a clear "not implemented" error.
4. **Lightweight clean-room hygiene.** Keep one simple rule instead of multi-layer containment machinery: test Stata black-box by inputs and outputs; never copy StataCorp shipped `.ado`/Mata source files or `set trace`/`viewsource` output into the repository.

## Consequences

- Workstream 1 removes the remote Stata, YAML admission, Python delegate and fixed-workflow layers, adds a local Stata differential test harness, and wires `fixreg-core` + `faer` + `statrs` + `dta` so core estimation and I/O run in 100% pure Rust.
- Workstream 2 drives 3–5 real public **replication bundles** end-to-end to prioritize Stata data commands, control flow, ado loading, and Mata primitives.
- `GLOSSARY.md` remains the sole domain vocabulary authority; active plans stay out of git.
