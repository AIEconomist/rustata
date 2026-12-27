//! Replication parity (+ optional release benchmark) reporting.
//!
//! One engine for every locked replication denominator. A second suite reports five
//! distinct-DOI workflows into `target/replication-report-w2.{json,md}`; reuses the same
//! entry points ([`run_replication`], [`write_report`]) with its own slot prefix, denominator and
//! [`REPLICATION_REPORT_STEM`].
//!
//! Two explicit modes, recorded in the report so neither can be mistaken for the other:
//! - **parity** (default, [`ReportMode::Parity`]): each selected workflow runs ONCE in Rustata
//!   against its stata-se reference (served from the fail-closed local reference capture cache,
//!   [`ref_cache`], or captured live on a miss), with at most `RUSTATA_PARITY_JOBS` engine
//!   captures (workflow full runs and estimate probes alike) in flight; no timing is run or
//!   reported;
//! - **benchmark** (`RUSTATA_BENCH=1`, [`ReportMode::Benchmark`]): parity, then the interleaved
//!   release benchmark, strictly one workflow at a time (`jobs = 1`), failing closed on any
//!   missing / failed / timed-out repetition.
//!
//! Per workflow the report records, fail closed:
//! - **parity**: the full locked run in stata-se and Rustata (clean EOF, every declared output
//!   freshly produced and verified against its frozen semantic reference in BOTH engines, the
//!   recorded terminal estimation, and [`compare_runs`] over every output and `e()` observable),
//!   the manifest-qualification consistency of the reference run, and one probe per declared
//!   named estimate ([`estimate_probe`]: ordered `(eq, term)` `e(b)` stripes, `e(V)`, `e(sample)`,
//!   every `e()` / `r()` scalar, or the dataset for a stripe-less checkpoint), plus where each
//!   stata-se reference came from (cache hit / miss / refresh / disabled, key prefix);
//! - **release benchmark** ([`bench`], benchmark mode only): one warm-up plus three timed
//!   repetitions per engine of `target/release/rustata-cli run --execution-policy <policy>
//!   <entry>` vs `stata-se -q -b do <entry>` on identical clean bubblewrap staging (the timed
//!   Rustata run enforces the same admitted-source policy as the differential capture, and every
//!   run's declared outputs must match their frozen semantic references), on the paper-only
//!   clock ([`clock`]): medians, per-workflow speedups, total stata-se against total Rustata time,
//!   and speedup by paper length;
//! - **provenance**: git SHA and clean status, the release binary path / SHA-256 / content-based
//!   freshness (embedded source fingerprint == live workspace bytes), the binary parity ran with
//!   (which must BE the verified release binary, unchanged until the end of the run), the
//!   reference engine and reference cache, the workflow filter (a filtered run is never a
//!   full-denominator release result), and the fixed denominator.

pub mod bench;
pub mod clock;
pub mod estimate_probe;
pub mod ref_cache;
pub mod trace;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::bundles::{
    self, BundleManifest, CandidatesFrozen, CorpusCache, FrozenCandidate, LockedWorkflow,
    ManifestAmendment, MultisetDigests, StagedWorkflow,
};
use crate::compare::compare_runs;
use crate::schema::CapturedRun;
use crate::{DifferentialEngine, DifferentialError, RustataEngine};

pub use bench::{
    BENCH_REPS, BENCH_WARMUPS, BenchBinaries, BenchEngine, BenchExecutionPolicy, BuildFingerprint,
    EngineTiming, FingerprintFile, OutputVerifier, ReleaseBinaryEvidence, WorkflowTiming,
    accept_outputs, bench_entry_script, bench_workflow, binary_evidence_for_profile,
    binary_path_for_profile, fingerprint_drift, geometric_mean, manifest_digest, median,
    parse_dep_info, read_build_fingerprint, release_binary_evidence, release_binary_path,
    run_bench_once, speedup, workspace_source_manifest,
};
pub use clock::{
    EngineClocks, MatchedTiming, PaperClocks, PaperEnd, PaperLengthBucket, PaperTime, TimingBasis,
    render_paper_length_table, speedup_by_paper_length,
};
pub use estimate_probe::{
    BATCHED_PROBE_DUMPER_DO, EstimateProbeSpec, HitRange, LoopBinding, PROBE_HIT_BLOCK_CAP,
    PROBE_HIT_BLOCK_ROWS, PROBE_SENTINEL_RC, ProbeOutcome, ResultFamily,
    batched_probe_dumper_script, batched_probe_output_file, build_batched_probe_case,
    build_probe_case, evaluate_batched_probes, evaluate_probe, hit_block_name, hook_statements,
    instrument_source, instrument_source_batched, is_batchable_probe, parse_batched_probe_snapshot,
    probe_harness_script, probe_placement, probe_spec, probe_specs,
};
pub use ref_cache::{
    CacheStatus, ENV_REFRESH_STATA_CACHE, ENV_STATA_REF_CACHE, REFERENCE_CAPTURE_SCHEMA,
    REFERENCE_CAPTURE_SCHEMA_VERSION, ReferenceCache, ReferenceCacheEntry, ReferenceCacheEvidence,
    ReferenceCacheKey, ReferenceCacheKeyComponents, ReferenceOverlay, ReferenceSession,
    STATA_REF_CACHE_DIR, StataSeIdentity, WorkflowCacheProvenance,
};
pub use trace::{
    RequiredTrace, TraceVerification, mata_owner, verify_trace, verify_workflow_trace,
    workflow_trace_requirements,
};

pub const REPORT_SCHEMA: &str = "rustata.replication_report";
/// v2: parity binary identity, content-based release freshness, policy-enforced timing.
/// v3: W3 per-workflow execution-trace proof (`trace` observable, [`TraceVerification`]).
/// v4: recorded manifest amendments and row-order-invariant outputs.
/// v5: explicit `parity` / `benchmark` mode, workflow filter, parity jobs and per-workflow
/// stata-se reference cache provenance.
/// v6: two-phase benchmark mode (`parity_jobs` for Phase 1 untimed parity/cache-fill, explicit
/// `benchmark_jobs = 1` for strictly serial Phase 2 timing after barrier drain) + single-pass
/// batched estimate probes.
/// v7: `reps_ms`, `warmup_ms`, medians and speedups are paper-only times (`timing_basis`); the whole
/// engine process moves to `reps_process_ms`; speedup by paper length.
pub const REPORT_SCHEMA_VERSION: u32 = 7;
/// `target/replication-report-w2.{json,md}` (W2 denominator).
pub const W2_REPORT_STEM: &str = "replication-report-w2";
/// `target/replication-report.{json,md}` (full denominator).
pub const REPLICATION_REPORT_STEM: &str = "replication-report";

/// `1` opts into benchmark mode (parity + the serial release benchmark).
pub const ENV_BENCH: &str = "RUSTATA_BENCH";
/// Parity concurrency: concurrent engine captures across all workflows (parity mode only).
pub const ENV_PARITY_JOBS: &str = "RUSTATA_PARITY_JOBS";
/// Alias of [`ENV_PARITY_JOBS`].
pub const ENV_WORKFLOW_JOBS: &str = "RUSTATA_WORKFLOW_JOBS";
/// Comma-separated slots / workflow IDs selecting a subset (never a release result).
pub const ENV_WORKFLOW_FILTER: &str = "RUSTATA_WORKFLOW_FILTER";
/// Default parity jobs: `min(available_parallelism, DEFAULT_PARITY_JOBS_CAP)`.
pub const DEFAULT_PARITY_JOBS_CAP: usize = 4;
/// Upper bound on explicitly requested parity jobs.
pub const MAX_PARITY_JOBS: usize = 16;
/// Threads each engine capture runs on: every capture is one single-threaded engine process (the
/// kernel pins its linear algebra to `Par::Seq`), and at most `parity_jobs` captures — workflow
/// full runs and estimate probes alike, across every workflow — execute at once
/// ([`EngineSlots`]), so a parity run never uses more than `parity_jobs` cores.
pub const ENGINE_THREADS_PER_CAPTURE: usize = 1;

/// The run-wide budget of concurrently executing engine captures (`RUSTATA_PARITY_JOBS`).
///
/// Workflows run on up to `capacity` workers, and each workflow fans its independent captures
/// (the full run and every estimate probe) out over up to `capacity` threads, but a capture only
/// executes while it holds one of the `capacity` slots: workers never hold a slot while waiting
/// for their captures, so the nesting cannot deadlock and never oversubscribes the cores.
#[derive(Debug)]
pub struct EngineSlots {
    capacity: usize,
    free: std::sync::Mutex<usize>,
    released: std::sync::Condvar,
}

impl EngineSlots {
    /// A budget of `capacity` concurrent captures (at least 1).
    #[must_use]
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            capacity,
            free: std::sync::Mutex::new(capacity),
            released: std::sync::Condvar::new(),
        }
    }

    #[must_use]
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Number of captures currently executing inside this slot budget (`0` when completely drained).
    #[must_use]
    pub fn in_flight(&self) -> usize {
        let free = *self
            .free
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.capacity.saturating_sub(free)
    }

    /// Run `f` while holding one slot, blocking until one is free (released on unwind too).
    pub fn run<R>(&self, f: impl FnOnce() -> R) -> R {
        let _slot = self.acquire();
        f()
    }

    fn acquire(&self) -> EngineSlot<'_> {
        let mut free = self
            .free
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while *free == 0 {
            free = self
                .released
                .wait(free)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        *free -= 1;
        EngineSlot(self)
    }
}

struct EngineSlot<'a>(&'a EngineSlots);

impl Drop for EngineSlot<'_> {
    fn drop(&mut self) {
        *self
            .0
            .free
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) += 1;
        self.0.released.notify_one();
    }
}

/// What a replication report run executed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportMode {
    /// One Rustata parity run per workflow against its stata-se reference; NO timing.
    Parity,
    /// Parity plus the serial interleaved release benchmark (timings and speedups).
    Benchmark,
}

impl ReportMode {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Parity => "parity",
            Self::Benchmark => "benchmark",
        }
    }
}

/// An explicit opt-in subset of the denominator (`RUSTATA_WORKFLOW_FILTER`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowFilter {
    /// Requested slots (`W3-1`) or workflow IDs, in the order given.
    pub tokens: Vec<String>,
}

impl WorkflowFilter {
    /// Parse a comma / whitespace separated list (`None` when it names nothing).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let mut tokens: Vec<String> = Vec::new();
        for token in raw.split(|c: char| c == ',' || c.is_whitespace()) {
            let token = token.trim();
            if !token.is_empty() && !tokens.iter().any(|t| t.eq_ignore_ascii_case(token)) {
                tokens.push(token.to_string());
            }
        }
        (!tokens.is_empty()).then_some(Self { tokens })
    }

    fn token_matches(token: &str, locked: &LockedWorkflow) -> bool {
        token.eq_ignore_ascii_case(&locked.slot) || token.eq_ignore_ascii_case(&locked.workflow_id)
    }

    /// The in-scope workflows the filter selects, in their canonical (manifest) order. Fails
    /// closed on a token that matches no in-scope workflow.
    pub fn select<'m>(
        &self,
        in_scope: &[&'m LockedWorkflow],
    ) -> Result<Vec<&'m LockedWorkflow>, DifferentialError> {
        let unknown: Vec<&str> = self
            .tokens
            .iter()
            .filter(|t| !in_scope.iter().any(|w| Self::token_matches(t, w)))
            .map(String::as_str)
            .collect();
        if !unknown.is_empty() {
            return Err(DifferentialError::InvalidEnv {
                var: ENV_WORKFLOW_FILTER.to_string(),
                value: self.tokens.join(","),
                expected: format!(
                    "slots or workflow IDs of this denominator ({}); unknown: {}",
                    in_scope
                        .iter()
                        .map(|w| w.slot.as_str())
                        .collect::<Vec<_>>()
                        .join(", "),
                    unknown.join(", ")
                ),
            });
        }
        Ok(in_scope
            .iter()
            .copied()
            .filter(|w| self.tokens.iter().any(|t| Self::token_matches(t, w)))
            .collect())
    }
}

/// Optional Cargo profile selector for Track B parity-only runs (`"release"` or
/// `"release-parity"`). Benchmark mode (`RUSTATA_BENCH=1`) always requires `"release"`.
pub const ENV_PARITY_PROFILE: &str = "RUSTATA_PARITY_PROFILE";

/// Resolve the Cargo profile for a replication run from the process environment.
/// Fails closed on unknown profile names or if `"release-parity"` is combined with benchmark mode.
pub fn parity_profile_from_env(mode: ReportMode) -> Result<String, DifferentialError> {
    parity_profile_from_vars(|name| std::env::var(name).ok(), mode)
}

/// Resolve the Cargo profile from `get`. Fails closed on invalid profile values or any
/// non-`"release"` profile in [`ReportMode::Benchmark`].
pub fn parity_profile_from_vars(
    get: impl Fn(&str) -> Option<String>,
    mode: ReportMode,
) -> Result<String, DifferentialError> {
    let profile = match get(ENV_PARITY_PROFILE).as_deref().map(str::trim) {
        None | Some("" | "release") => "release",
        Some("release-parity") => "release-parity",
        Some(other) => {
            return Err(DifferentialError::InvalidEnv {
                var: ENV_PARITY_PROFILE.to_string(),
                value: other.to_string(),
                expected: "release or release-parity".to_string(),
            });
        }
    };
    if mode == ReportMode::Benchmark && profile != "release" {
        return Err(DifferentialError::InvalidEnv {
            var: ENV_PARITY_PROFILE.to_string(),
            value: profile.to_string(),
            expected: "release in benchmark mode (unset RUSTATA_BENCH to use release-parity)"
                .to_string(),
        });
    }
    Ok(profile.to_string())
}

/// Run settings of a replication report (from the environment).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplicationSettings {
    pub mode: ReportMode,
    /// Effective concurrent engine captures for Phase 1 (untimed parity + stata-se reference cache
    /// fill). In benchmark mode, Phase 1 runs at `jobs` and drains completely before Phase 2 timed
    /// repetitions run strictly serially at `benchmark_jobs = 1`.
    pub jobs: usize,
    /// Jobs explicitly requested via `RUSTATA_PARITY_JOBS` / `RUSTATA_WORKFLOW_JOBS`.
    pub requested_jobs: Option<usize>,
    pub filter: Option<WorkflowFilter>,
}

impl ReplicationSettings {
    /// Effective Phase 2 timed-benchmark concurrency (`Some(1)` in benchmark mode, `None` in
    /// parity mode).
    #[must_use]
    pub const fn benchmark_jobs(&self) -> Option<usize> {
        match self.mode {
            ReportMode::Benchmark => Some(1),
            ReportMode::Parity => None,
        }
    }

    /// Settings from the process environment.
    pub fn from_env() -> Result<Self, DifferentialError> {
        let available = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        Self::from_vars(|name| std::env::var(name).ok(), available)
    }

    /// Settings from `get` with `available` hardware threads. Fails closed on an invalid
    /// `RUSTATA_BENCH`, a zero / non-numeric job count, or conflicting job variables.
    pub fn from_vars(
        get: impl Fn(&str) -> Option<String>,
        available: usize,
    ) -> Result<Self, DifferentialError> {
        let invalid = |var: &str, value: &str, expected: &str| DifferentialError::InvalidEnv {
            var: var.to_string(),
            value: value.to_string(),
            expected: expected.to_string(),
        };
        let mode = match get(ENV_BENCH).as_deref().map(str::trim) {
            None | Some("" | "0") => ReportMode::Parity,
            Some("1") => ReportMode::Benchmark,
            Some(other) => return Err(invalid(ENV_BENCH, other, "1 (benchmark mode) or 0")),
        };
        let parse_jobs = |var: &str| -> Result<Option<usize>, DifferentialError> {
            match get(var).as_deref().map(str::trim) {
                None | Some("") => Ok(None),
                Some(raw) => match raw.parse::<usize>() {
                    Ok(n) if (1..=MAX_PARITY_JOBS).contains(&n) => Ok(Some(n)),
                    _ => Err(invalid(
                        var,
                        raw,
                        &format!("an integer between 1 and {MAX_PARITY_JOBS}"),
                    )),
                },
            }
        };
        let requested_jobs = match (parse_jobs(ENV_PARITY_JOBS)?, parse_jobs(ENV_WORKFLOW_JOBS)?) {
            (Some(a), Some(b)) if a != b => {
                return Err(invalid(
                    ENV_WORKFLOW_JOBS,
                    &b.to_string(),
                    &format!("the same value as {ENV_PARITY_JOBS}={a} (it is an alias)"),
                ));
            }
            (a, b) => a.or(b),
        };
        let jobs = requested_jobs.unwrap_or_else(|| available.clamp(1, DEFAULT_PARITY_JOBS_CAP));
        Ok(Self {
            mode,
            jobs,
            requested_jobs,
            filter: get(ENV_WORKFLOW_FILTER)
                .as_deref()
                .and_then(WorkflowFilter::parse),
        })
    }
}

/// The workflow filter of a run, as recorded in the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowFilterEvidence {
    pub env: String,
    pub tokens: Vec<String>,
    /// Selected slots in canonical (manifest) order.
    pub selected_slots: Vec<String>,
    /// In-scope workflows before filtering.
    pub in_scope: usize,
}

/// Run `f` over `items` on up to `jobs` worker threads; results come back in `items` order
/// whatever order the workers finish in (deterministic, order-invariant reports).
pub fn execute_ordered<T, R, F>(items: &[T], jobs: usize, f: F) -> Vec<R>
where
    T: Sync,
    R: Send,
    F: Fn(&T) -> R + Sync,
{
    let jobs = jobs.clamp(1, items.len().max(1));
    if jobs == 1 {
        return items.iter().map(&f).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<std::sync::Mutex<Option<R>>> =
        items.iter().map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|scope| {
        for _ in 0..jobs {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    let result = f(item);
                    *slots[i]
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(result);
                }
            });
        }
    });
    slots
        .into_iter()
        .map(|slot| {
            slot.into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .expect("every item ran exactly once")
        })
        .collect()
}

/// Two-phase barrier execution: run `phase1` over `items` concurrently on up to `phase1_jobs`
/// worker threads, join and drain every Phase 1 worker completely, then run `phase2` strictly
/// serially (`jobs = 1`) in canonical `items` order.
pub fn run_two_phase_ordered<T, P, R, F1, F2>(
    items: &[T],
    phase1_jobs: usize,
    phase1: F1,
    mut phase2: F2,
) -> Vec<R>
where
    T: Sync,
    P: Send,
    F1: Fn(&T) -> P + Sync,
    F2: FnMut(&T, P) -> R,
{
    // Phase 1 runs inside `execute_ordered`'s `std::thread::scope`, which joins every worker
    // thread before returning (strict Phase 1 -> Phase 2 barrier).
    let intermediate = execute_ordered(items, phase1_jobs, phase1);
    items
        .iter()
        .zip(intermediate)
        .map(|(item, state)| phase2(item, state))
        .collect()
}

/// Git provenance of the tested tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitEvidence {
    pub sha: String,
    /// `git status --porcelain --untracked-files=all` is empty.
    pub clean: bool,
    /// Porcelain status lines when the tree is dirty.
    pub dirty_entries: Vec<String>,
}

/// The reference engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceEngineEvidence {
    pub engine: String,
    pub binary: String,
}

/// How the benchmark was run (recorded verbatim in the report).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BenchmarkProtocol {
    pub warmups: usize,
    pub reps: usize,
    pub rustata_command: String,
    pub stata_se_command: String,
    pub staging: String,
    pub timing: String,
}

impl BenchmarkProtocol {
    #[must_use]
    pub fn standard(warmups: usize, reps: usize) -> Self {
        Self {
            warmups,
            reps,
            rustata_command: format!(
                "target/release/rustata-cli run --execution-policy {} --working-directory <stage> {}",
                bench::BENCH_POLICY_FILE,
                bench::BENCH_ENTRY_DO
            ),
            stata_se_command: format!("stata-se -q -b do {}", bench::BENCH_ENTRY_DO),
            staging: "fresh bubblewrap-confined stage per run with exactly the verified workflow inputs (no pre-shipped outputs); the entry script is `clear all` (so stata-se has started Java before the clock starts), then the locked harness without its @OBSERVE marker, with a start marker file written directly before the paper's `do` line and a done marker file directly after it".to_string(),
            timing: "paper only: from the start marker to the done marker (file modification times, 1 ms kernel ticks), or to the process exit when the paper ends the session itself in both engines; the whole engine process is recorded separately; no constant is subtracted; warm-ups untimed; repetitions interleaved stata-se / rustata; a run counts only with exit status 0, the start marker, and every declared output freshly produced AND matching its frozen semantic reference; the timed rustata-cli run enforces the differential capture's admitted-source execution policy (staged .do inputs, SHA-256-pinned sources and the entry script; anything else is refused)".to_string(),
        }
    }
}

/// One verified (or failed) observable of a workflow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservableCheck {
    /// `qualification`, `eof`, `output`, `terminal_estimation`, `run_parity`, `trace` (W3),
    /// `estimate`.
    pub kind: String,
    pub name: String,
    pub passed: bool,
    pub detail: String,
}

/// Parity + benchmark of one locked workflow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkflowReport {
    pub slot: String,
    pub workflow_id: String,
    pub doi: String,
    pub title: String,
    pub entrypoint: String,
    pub parity_passed: bool,
    pub observables: Vec<ObservableCheck>,
    pub observables_verified: usize,
    pub observables_total: usize,
    pub declared_outputs: usize,
    pub declared_estimates: usize,
    /// Estimate probes the declared estimates expand to (a declared depvar-list loop yields one
    /// probe per iteration; an unparseable declaration still counts as one failing probe).
    #[serde(default)]
    pub expected_estimate_probes: usize,
    pub failures: Vec<String>,
    /// Benchmark timings (benchmark mode only; always `None` in a parity report).
    pub timing: Option<WorkflowTiming>,
    /// Where the stata-se reference captures came from (`None` when the workflow never reached
    /// its reference engine, e.g. a staging failure).
    #[serde(default)]
    pub reference_cache: Option<WorkflowCacheProvenance>,
}

/// Longest observable detail kept in the report: a mismatch list can run to hundreds of
/// thousands of entries (row-order drift over a whole dataset), and the report must stay
/// readable. The head (which carries the mismatch count) is kept and the cut is stated.
pub const MAX_DETAIL_CHARS: usize = 4000;

/// `detail` cut to [`MAX_DETAIL_CHARS`] characters on a char boundary, noting what was dropped.
#[must_use]
pub fn bounded_detail(detail: String) -> String {
    let total = detail.chars().count();
    if total <= MAX_DETAIL_CHARS {
        return detail;
    }
    let mut kept: String = detail.chars().take(MAX_DETAIL_CHARS).collect();
    let _ = write!(
        kept,
        " … [{} of {total} characters truncated]",
        total - MAX_DETAIL_CHARS
    );
    kept
}

impl WorkflowReport {
    /// An empty report for `locked`, with its declared outputs / estimates and the estimate
    /// probes those declarations expand to.
    #[must_use]
    pub fn new(locked: &LockedWorkflow) -> Self {
        Self {
            slot: locked.slot.clone(),
            workflow_id: locked.workflow_id.clone(),
            doi: locked.doi.clone(),
            title: locked.title.clone(),
            entrypoint: locked.entrypoint.clone(),
            parity_passed: false,
            observables: Vec::new(),
            observables_verified: 0,
            observables_total: 0,
            declared_outputs: locked.expected_outputs.len(),
            declared_estimates: locked.expected_estimates.len(),
            expected_estimate_probes: locked
                .expected_estimates
                .iter()
                .map(|e| probe_specs(e).map_or(1, |specs| specs.len().max(1)))
                .sum(),
            failures: Vec::new(),
            timing: None,
            reference_cache: None,
        }
    }

    /// The W3 execution-trace observable (`None` for W2 or when the run never got that far).
    #[must_use]
    pub fn trace_check(&self) -> Option<&ObservableCheck> {
        self.observables.iter().find(|c| c.kind == "trace")
    }

    fn check(&mut self, kind: &str, name: impl Into<String>, result: Result<String, String>) {
        let name = name.into();
        let (passed, detail) = match result {
            Ok(detail) => (true, bounded_detail(detail)),
            Err(detail) => {
                let detail = bounded_detail(detail);
                self.failures.push(format!("{kind} {name}: {detail}"));
                (false, detail)
            }
        };
        self.observables.push(ObservableCheck {
            kind: kind.to_string(),
            name,
            passed,
            detail,
        });
    }

    /// Tally the observables and decide parity: every declared output and every expanded
    /// estimate probe must have been checked and passed, and a W3 workflow must carry a passing
    /// execution-trace proof. Call once, after the last observable.
    pub fn finish(&mut self) {
        self.observables_total = self.observables.len();
        self.observables_verified = self.observables.iter().filter(|c| c.passed).count();
        // Every declared output and estimate must have been checked (and pass).
        let outputs = self
            .observables
            .iter()
            .filter(|c| c.kind == "output")
            .count();
        let estimates = self
            .observables
            .iter()
            .filter(|c| c.kind == "estimate")
            .count();
        if outputs != self.declared_outputs {
            self.failures.push(format!(
                "{outputs} of {} declared outputs were verified",
                self.declared_outputs
            ));
        }
        // Every declared estimate is probed: one probe per declaration, or one per iteration of
        // a declared depvar-list loop (so the probe count, not the declaration count, must match).
        if estimates != self.expected_estimate_probes {
            self.failures.push(format!(
                "{estimates} of {} estimate probes ({} declared estimates, loop iterations expanded) were checked",
                self.expected_estimate_probes, self.declared_estimates
            ));
        }
        // A W3 workflow must carry its execution-trace proof.
        if self.slot.starts_with("W3")
            && !self
                .observables
                .iter()
                .any(|c| c.kind == "trace" && c.passed)
        {
            self.failures
                .push("no passing execution-trace proof for a W3 workflow".to_string());
        }
        self.parity_passed = self.failures.is_empty()
            && self.observables_total > 0
            && self.observables_verified == self.observables_total;
    }

    /// Benchmark completed (warm-ups + every repetition of both engines).
    #[must_use]
    pub fn benchmark_complete(&self) -> bool {
        self.timing.as_ref().is_some_and(WorkflowTiming::complete)
    }
}

/// Aggregates over the reported workflows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ReportSummary {
    pub denominator: usize,
    pub workflows_reported: usize,
    pub parity_passed: usize,
    pub parity_failed: usize,
    /// Denominator slots without a report (never silently dropped; a filtered run reports them
    /// missing too).
    pub missing_workflows: usize,
    pub observables_verified: usize,
    pub observables_total: usize,
    /// W3 workflows whose execution trace proves every pinned disk ado / Mata function.
    pub traces_verified: usize,
    /// W3 workflows in the report (each must carry a trace proof).
    pub traces_required: usize,
    /// Workflows with a complete benchmark (always 0 in parity mode).
    pub benchmarks_completed: usize,
    pub benchmark_failures: usize,
    pub benchmark_timeouts: usize,
    /// Sum of per-workflow stata-se medians (ms) over completed benchmarks.
    pub stata_se_total_median_ms: Option<f64>,
    /// Sum of per-workflow Rustata medians (ms) over completed benchmarks.
    pub rustata_total_median_ms: Option<f64>,
    /// Median of the per-workflow speedups.
    pub median_speedup: Option<f64>,
    /// Geometric mean of the per-workflow speedups.
    pub geometric_mean_speedup: Option<f64>,
    /// `stata_se_total_median_ms / rustata_total_median_ms`.
    pub aggregate_speedup: Option<f64>,
    /// What every time and speedup above covers (`None` when nothing was timed).
    #[serde(default)]
    pub timing_basis: Option<TimingBasis>,
    /// Speedups by the length of the paper's stata-se run (empty when nothing was timed).
    #[serde(default)]
    pub speedup_by_paper_length: Vec<PaperLengthBucket>,
    /// Workflows whose every stata-se reference capture came from the cache.
    pub reference_cache_hits: usize,
    /// Workflows with at least one live stata-se reference capture.
    pub reference_cache_misses: usize,
    /// Workflows re-captured live under `RUSTATA_REFRESH_STATA_CACHE=1`.
    pub reference_cache_refreshed: usize,
    /// Workflows that did not use the cache.
    pub reference_cache_disabled: usize,
    /// Every SELECTED workflow passed (parity, and its benchmark in benchmark mode) with
    /// consistent provenance; says nothing about denominator coverage.
    pub selected_workflows_passed: bool,
    /// Full-denominator release result: [`Self::selected_workflows_passed`], every denominator
    /// workflow reported, no workflow filter, and a clean committed tree.
    pub all_passed: bool,
}

/// The complete parity (+ benchmark) report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplicationReport {
    pub schema: String,
    pub schema_version: u32,
    pub scope: String,
    pub generated_at_utc: String,
    /// `parity` (no timing) or `benchmark` (`RUSTATA_BENCH=1`).
    pub mode: ReportMode,
    /// Benchmarks were run (exactly in benchmark mode).
    pub benchmarks_enabled: bool,
    /// Every denominator workflow carries a complete timed benchmark (never in parity mode or
    /// a filtered run): only such a report is a timed release benchmark.
    pub benchmarks_complete: bool,
    /// An explicit `RUSTATA_WORKFLOW_FILTER` subset ran (never a full-denominator result).
    pub filtered: bool,
    pub workflow_filter: Option<WorkflowFilterEvidence>,
    /// Engine captures (workflow full runs and estimate probes, across all workflows) that run
    /// concurrently during Phase 1 (untimed parity + stata-se reference cache fill).
    pub parity_jobs: usize,
    /// Engine captures running concurrently during Phase 2 timed benchmark repetitions (`Some(1)`
    /// strictly serial after Phase 1 workers drain in benchmark mode; `None` in parity mode).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub benchmark_jobs: Option<usize>,
    /// Threads each engine capture runs on ([`ENGINE_THREADS_PER_CAPTURE`]).
    pub engine_threads_per_capture: usize,
    pub git: GitEvidence,
    pub release_binary: ReleaseBinaryEvidence,
    /// The `rustata-cli` binary every parity / probe run executed (must be the release binary).
    pub parity_binary: String,
    /// SHA-256 of the release binary re-hashed after the run (must be unchanged).
    pub release_binary_sha256_after_run: String,
    pub reference_engine: ReferenceEngineEvidence,
    /// The stata-se reference capture cache configuration and identity.
    pub reference_cache: ReferenceCacheEvidence,
    /// How the benchmark was run (`None` in parity mode: nothing was timed).
    pub benchmark_protocol: Option<BenchmarkProtocol>,
    /// Fixed denominator (W2: 5).
    pub denominator: usize,
    /// The recorded manifest amendments of the reported workflows, verbatim.
    #[serde(default)]
    pub manifest_amendments: Vec<ManifestAmendment>,
    pub workflows: Vec<WorkflowReport>,
    pub summary: ReportSummary,
}

impl ReplicationReport {
    /// Whether every denominator workflow carries a complete benchmark (the value
    /// [`Self::benchmarks_complete`] must hold).
    #[must_use]
    pub fn computed_benchmarks_complete(&self) -> bool {
        self.benchmarks_enabled
            && !self.filtered
            && self.workflow_filter.is_none()
            && self.workflows.len() == self.denominator
            && self
                .workflows
                .iter()
                .all(WorkflowReport::benchmark_complete)
    }

    /// Recompute [`Self::summary`] and [`Self::benchmarks_complete`] from the workflows.
    pub fn summarize(&mut self) {
        let workflows = &self.workflows;
        let complete: Vec<&WorkflowTiming> = workflows
            .iter()
            .filter(|w| w.benchmark_complete())
            .filter_map(|w| w.timing.as_ref())
            .collect();
        let speedups: Vec<f64> = complete.iter().filter_map(|t| t.speedup).collect();
        let total = |pick: fn(&WorkflowTiming) -> Option<f64>| -> Option<f64> {
            if complete.is_empty() {
                return None;
            }
            complete.iter().map(|t| pick(t)).sum::<Option<f64>>()
        };
        // `benchmark_complete` admits paper-only timings, so every ratio here is on one basis.
        let timings: Vec<MatchedTiming> = complete
            .iter()
            .filter_map(|t| {
                Some(MatchedTiming {
                    basis: t.timing_basis,
                    stata_ms: t.stata_se.median_ms?,
                    rustata_ms: t.rustata.median_ms?,
                })
            })
            .collect();
        let stata_total = total(|t| t.stata_se.median_ms);
        let rustata_total = total(|t| t.rustata.median_ms);
        let cache_count = |status: CacheStatus| {
            workflows
                .iter()
                .filter(|w| {
                    w.reference_cache
                        .as_ref()
                        .is_some_and(|c| c.status == status)
                })
                .count()
        };
        let summary = ReportSummary {
            denominator: self.denominator,
            workflows_reported: workflows.len(),
            parity_passed: workflows.iter().filter(|w| w.parity_passed).count(),
            parity_failed: workflows.iter().filter(|w| !w.parity_passed).count(),
            missing_workflows: self.denominator.saturating_sub(workflows.len()),
            observables_verified: workflows.iter().map(|w| w.observables_verified).sum(),
            observables_total: workflows.iter().map(|w| w.observables_total).sum(),
            traces_verified: workflows
                .iter()
                .filter(|w| w.trace_check().is_some_and(|c| c.passed))
                .count(),
            traces_required: workflows
                .iter()
                .filter(|w| w.slot.starts_with("W3"))
                .count(),
            benchmarks_completed: complete.len(),
            benchmark_failures: workflows
                .iter()
                .filter_map(|w| w.timing.as_ref())
                .map(|t| t.stata_se.failures.len() + t.rustata.failures.len())
                .sum(),
            benchmark_timeouts: workflows
                .iter()
                .filter_map(|w| w.timing.as_ref())
                .map(|t| t.stata_se.timeouts + t.rustata.timeouts)
                .sum(),
            stata_se_total_median_ms: stata_total,
            rustata_total_median_ms: rustata_total,
            median_speedup: median(&speedups),
            geometric_mean_speedup: geometric_mean(&speedups),
            aggregate_speedup: match (stata_total, rustata_total) {
                (Some(s), Some(r)) => speedup(s, r),
                _ => None,
            },
            timing_basis: timings.first().map(|t| t.basis),
            speedup_by_paper_length: speedup_by_paper_length(&timings),
            reference_cache_hits: cache_count(CacheStatus::Hit),
            reference_cache_misses: cache_count(CacheStatus::Miss),
            reference_cache_refreshed: cache_count(CacheStatus::Refreshed),
            reference_cache_disabled: cache_count(CacheStatus::Disabled),
            selected_workflows_passed: false,
            all_passed: false,
        };
        self.benchmarks_complete = self.computed_benchmarks_complete();
        self.summary = summary;
        self.summary.selected_workflows_passed = self.selection_problems().is_empty();
        self.summary.all_passed = self.problems().is_empty();
    }

    /// Why this run is not a full-denominator release result: a workflow filter, an unreported
    /// denominator workflow, or a dirty tree (empty when it is one).
    #[must_use]
    pub fn coverage_problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if self.filtered || self.workflow_filter.is_some() {
            let filter = self.workflow_filter.as_ref();
            problems.push(format!(
                "filtered run ({ENV_WORKFLOW_FILTER}={}): {} of {} denominator workflows selected; a filtered run is never a full-denominator release result",
                filter.map_or_else(|| "?".to_string(), |f| f.tokens.join(",")),
                filter.map_or(self.workflows.len(), |f| f.selected_slots.len()),
                self.denominator
            ));
        }
        if self.workflows.len() != self.denominator {
            problems.push(format!(
                "{} workflows reported for a denominator of {}",
                self.workflows.len(),
                self.denominator
            ));
        }
        if !self.git.clean {
            problems.push(format!(
                "{} ran on a dirty tree at {} (the report must cover a committed SHA): {:?}",
                self.mode.label(),
                self.git.sha,
                self.git.dirty_entries
            ));
        }
        problems
    }

    /// Every reason the SELECTED workflows do not pass (parity, benchmark-mode timings, mode
    /// consistency, binary provenance); empty when they do.
    #[must_use]
    pub fn selection_problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        let benchmark = self.mode == ReportMode::Benchmark;
        if benchmark != self.benchmarks_enabled {
            problems.push(format!(
                "mode {} contradicts benchmarks_enabled={}",
                self.mode.label(),
                self.benchmarks_enabled
            ));
        }
        match (&self.benchmark_protocol, self.benchmarks_enabled) {
            (None, true) => {
                problems.push(
                    "benchmarks are enabled but no benchmark protocol is recorded".to_string(),
                );
            }
            (Some(_), false) => problems.push(
                "a parity-only report records a benchmark protocol (it timed nothing)".to_string(),
            ),
            _ => {}
        }
        if self.benchmarks_complete != self.computed_benchmarks_complete() {
            problems.push(format!(
                "benchmarks_complete={} contradicts the reported timings",
                self.benchmarks_complete
            ));
        }
        if self.benchmarks_enabled && self.benchmark_jobs != Some(1) {
            problems.push(format!(
                "benchmark mode timed with {:?} jobs (timing must be uncontended: benchmark_jobs = 1)",
                self.benchmark_jobs
            ));
        }
        if !self.benchmarks_enabled && self.benchmark_jobs.is_some() {
            problems.push(format!(
                "a parity-only report records benchmark_jobs={:?} (it timed nothing)",
                self.benchmark_jobs
            ));
        }
        if self.parity_jobs == 0 {
            problems.push("parity_jobs is 0".to_string());
        }
        if self.engine_threads_per_capture != ENGINE_THREADS_PER_CAPTURE {
            problems.push(format!(
                "{} engine threads per capture (the single-threaded engine invariant requires {ENGINE_THREADS_PER_CAPTURE})",
                self.engine_threads_per_capture
            ));
        }
        if !self.release_binary.fresh {
            problems.push(format!(
                "release binary {} is stale: {:?}",
                self.release_binary.path, self.release_binary.stale_inputs
            ));
        }
        if self.parity_binary != self.release_binary.path {
            problems.push(if benchmark {
                format!(
                    "parity ran with {} but the benchmark timed {} (the tested binary must be the benchmarked binary)",
                    self.parity_binary, self.release_binary.path
                )
            } else {
                format!(
                    "parity ran with {} instead of the verified release binary {} (the tested binary must be the verified release binary)",
                    self.parity_binary, self.release_binary.path
                )
            });
        }
        if self.release_binary_sha256_after_run != self.release_binary.sha256 {
            problems.push(format!(
                "release binary {} changed during the run (sha256 {} -> {})",
                self.release_binary.path,
                self.release_binary.sha256,
                self.release_binary_sha256_after_run
            ));
        }
        for w in &self.workflows {
            if !w.parity_passed {
                problems.push(format!(
                    "{} {}: parity failed: {:?}",
                    w.slot, w.workflow_id, w.failures
                ));
            }
            match (&w.timing, self.benchmarks_enabled) {
                (None, true) => problems.push(format!(
                    "{} {}: not benchmarked (benchmark mode fails closed on missing timings)",
                    w.slot, w.workflow_id
                )),
                (Some(t), true) if t.timing_basis != TimingBasis::PaperOnly => {
                    problems.push(format!(
                        "{} {}: timed the {} (a release benchmark reports paper-only times)",
                        w.slot,
                        w.workflow_id,
                        t.timing_basis.label()
                    ));
                }
                (Some(t), true) if !t.complete() => problems.push(format!(
                    "{} {}: benchmark incomplete (stata-se failures {:?}; rustata failures {:?})",
                    w.slot, w.workflow_id, t.stata_se.failures, t.rustata.failures
                )),
                (Some(_), false) => problems.push(format!(
                    "{} {}: a parity-only report carries benchmark timings",
                    w.slot, w.workflow_id
                )),
                _ => {}
            }
        }
        problems
    }

    /// Every reason the report is not a passing full-denominator release result (empty when it
    /// is): [`Self::coverage_problems`] plus [`Self::selection_problems`].
    #[must_use]
    pub fn problems(&self) -> Vec<String> {
        let mut problems = self.coverage_problems();
        problems.extend(self.selection_problems());
        problems
    }
}

/// `CARGO_TARGET_DIR` (relative to the workspace root when relative) or `<workspace>/target`.
#[must_use]
pub fn report_target_dir() -> PathBuf {
    let root = bundles::workspace_root();
    match std::env::var_os("CARGO_TARGET_DIR").filter(|v| !v.is_empty()) {
        Some(dir) => {
            let dir = PathBuf::from(dir);
            if dir.is_absolute() {
                dir
            } else {
                root.join(dir)
            }
        }
        None => root.join("target"),
    }
}

fn run_git(repo_root: &Path, args: &[&str]) -> Result<String, DifferentialError> {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(args)
        .output()?;
    if !out.status.success() {
        return Err(DifferentialError::InvalidCase(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// HEAD SHA and clean status of `repo_root`.
pub fn git_evidence(repo_root: &Path) -> Result<GitEvidence, DifferentialError> {
    let sha = run_git(repo_root, &["rev-parse", "HEAD"])?
        .trim()
        .to_string();
    let status = run_git(
        repo_root,
        &["status", "--porcelain", "--untracked-files=all"],
    )?;
    let dirty_entries: Vec<String> = status
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect();
    Ok(GitEvidence {
        sha,
        clean: dirty_entries.is_empty(),
        dirty_entries,
    })
}

/// The reference run, then the candidate run of `case`, holding one [`EngineSlots`] slot.
fn run_both(
    reference: &(dyn DifferentialEngine + Sync),
    candidate: &(dyn DifferentialEngine + Sync),
    case: &crate::schema::DiffCase,
    slots: &EngineSlots,
) -> (
    Result<CapturedRun, DifferentialError>,
    Result<CapturedRun, DifferentialError>,
) {
    slots.run(|| {
        let reference_run = reference.execute_run(case);
        let candidate_run = candidate.execute_run(case);
        (reference_run, candidate_run)
    })
}

fn qualification_consistency(
    candidate: &FrozenCandidate,
    locked: &LockedWorkflow,
    staged: &StagedWorkflow,
    amendments: &[ManifestAmendment],
) -> Result<String, String> {
    let q = &locked.stata_se_qualification;
    let mut problems = Vec::new();
    if !locked.qualification_outcome.starts_with("qualified") {
        problems.push(format!("outcome {}", locked.qualification_outcome));
    }
    if !q.eof_completed || q.eof_rc != 0 {
        problems.push(format!(
            "recorded eof_completed={} eof_rc={}",
            q.eof_completed, q.eof_rc
        ));
    }
    if q.fresh_outputs_verified != locked.expected_outputs.len() {
        problems.push(format!(
            "recorded {} fresh outputs for {} declared",
            q.fresh_outputs_verified,
            locked.expected_outputs.len()
        ));
    }
    // The frozen estimates under the recorded amendments resolve to the locked ones.
    match bundles::expected_locked_estimates(candidate, amendments, staged) {
        Ok(resolved) if resolved == locked.expected_estimates => {}
        Ok(_) => problems.push("declared estimates resolve differently than locked".to_string()),
        Err(err) => problems.push(format!("declared estimates do not resolve: {err}")),
    }
    if problems.is_empty() {
        let recorded = amendments
            .iter()
            .filter(|a| a.workflow_id == locked.workflow_id)
            .count();
        Ok(format!(
            "{} ({} outputs, {} estimates, recorded stata-se {:.1}s{})",
            locked.qualification_outcome,
            locked.expected_outputs.len(),
            locked.expected_estimates.len(),
            q.runtime_secs,
            if recorded == 0 {
                String::new()
            } else {
                format!("; {recorded} recorded manifest amendment(s)")
            }
        ))
    } else {
        Err(problems.join("; "))
    }
}

/// Row-multiset digests of the row-order-invariant outputs a LIVE stata-se run produced (and
/// verified row for row against the frozen reference), by relative staging path.
pub type LiveMultisetDigests = BTreeMap<String, MultisetDigests>;

/// Which engine produced the outputs being verified against the frozen references.
#[derive(Debug, Clone, Copy)]
pub enum OutputRole<'a> {
    /// The reference engine (stata-se): every output row for row against its frozen reference.
    Reference,
    /// Rustata: row-ordered outputs row for row; a row-order-invariant output against the frozen
    /// reference's order-invariant aggregates AND the live stata-se row-multiset digests.
    Candidate(&'a LiveMultisetDigests),
}

/// One declared output of a verified run against its frozen semantic reference.
fn verify_frozen_output(
    locked_output: &bundles::LockedExpectedOutput,
    case: &crate::schema::DiffCase,
    verification: &bundles::WorkflowVerification,
    role: OutputRole<'_>,
) -> Result<String, String> {
    let path = &locked_output.relative_staging_path;
    let (abs, rel) = case.output_tolerance(path);
    let check = verification
        .outputs
        .iter()
        .find(|o| &o.relative_staging_path == path)
        .ok_or_else(|| format!("{path}: not freshly produced / not decodable"))?;
    let reference = locked_output
        .semantic_reference
        .as_ref()
        .ok_or_else(|| format!("{path}: no frozen semantic reference"))?;
    let live = match role {
        OutputRole::Candidate(live) if locked_output.row_order_invariant => live,
        _ => {
            bundles::verify_semantic_reference(reference, &check.semantic, abs, rel)
                .map_err(|reason| format!("{path}: drifts from the frozen reference: {reason}"))?;
            return Ok(check.summary.clone());
        }
    };
    bundles::verify_semantic_reference_order_invariant(reference, &check.semantic, abs, rel)
        .map_err(|reason| {
            format!("{path}: drifts from the frozen order-invariant aggregates: {reason}")
        })?;
    let actual = check.multiset.as_ref().ok_or_else(|| {
        format!(
            "{path}: no row-multiset digests (the case does not declare it row-order-invariant)"
        )
    })?;
    let expected = live.get(path).ok_or_else(|| {
        format!("{path}: no live stata-se row-multiset digests to verify against (fail closed)")
    })?;
    bundles::verify_multiset_digests(expected, actual).map_err(|reason| {
        format!("{path}: row multiset differs from the live stata-se run: {reason}")
    })?;
    Ok(format!(
        "{}; row-order-invariant: frozen order-invariant aggregates + live stata-se row multiset ({} rows)",
        check.summary, actual.rows
    ))
}

/// The declared outputs one benchmark run of `engine` produced (path -> bytes), each against its
/// frozen semantic reference (the same decoders and tolerances as parity); Rustata's
/// row-order-invariant outputs also against `live` (the parity run's stata-se row multisets).
pub fn verify_bench_outputs(
    candidate_meta: &FrozenCandidate,
    locked: &LockedWorkflow,
    case: &crate::schema::DiffCase,
    engine: BenchEngine,
    live: &LiveMultisetDigests,
    outputs: &BTreeMap<String, Vec<u8>>,
) -> Result<(), String> {
    let mut observation = crate::schema::CapturedObservation::empty_completed(0);
    observation.output_files.clone_from(outputs);
    let run = CapturedRun::from_single(observation);
    let verification = bundles::verify_workflow_observables(candidate_meta, case, &run);
    let role = match engine {
        BenchEngine::StataSe => OutputRole::Reference,
        BenchEngine::Rustata => OutputRole::Candidate(live),
    };
    let problems: Vec<String> = locked
        .expected_outputs
        .iter()
        .filter_map(|o| verify_frozen_output(o, case, &verification, role).err())
        .collect();
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

/// Parity of one staged locked workflow (full run + every declared-estimate probe). Returns the
/// live stata-se row-multiset digests of the row-order-invariant outputs it verified (the
/// benchmark verifies every timed Rustata run against them).
///
/// The full run and the probes are independent captures (each engine run stages its own fresh
/// directory), so they execute concurrently within `slots`; the checks are recorded afterwards
/// in the canonical order, so the report is identical whatever order the captures finish in
/// (and identical to a one-slot serial run).
#[allow(clippy::too_many_arguments)]
pub fn evaluate_workflow_parity(
    candidate_meta: &FrozenCandidate,
    locked: &LockedWorkflow,
    staged: &StagedWorkflow,
    amendments: &[ManifestAmendment],
    reference: &(dyn DifferentialEngine + Sync),
    candidate: &(dyn DifferentialEngine + Sync),
    slots: &EngineSlots,
    report: &mut WorkflowReport,
) -> LiveMultisetDigests {
    enum Capture<'s> {
        Full,
        BatchedProbes(&'s [(usize, EstimateProbeSpec)]),
        Probe(usize, &'s EstimateProbeSpec),
    }
    type RunPair = (
        Result<CapturedRun, DifferentialError>,
        Result<CapturedRun, DifferentialError>,
    );
    enum Captured {
        Full(Box<RunPair>),
        BatchedProbes(Vec<(usize, Result<String, String>)>),
        Probe(usize, Result<String, String>),
    }
    let mut live = LiveMultisetDigests::new();
    report.check(
        "qualification",
        "manifest",
        qualification_consistency(candidate_meta, locked, staged, amendments),
    );
    let plans: Vec<(String, Result<Vec<EstimateProbeSpec>, String>)> = locked
        .expected_estimates
        .iter()
        .map(|e| {
            (
                e.estimate.name.clone(),
                probe_specs(e).map_err(|err| err.to_string()),
            )
        })
        .collect();
    let flat_specs: Vec<&EstimateProbeSpec> = plans
        .iter()
        .filter_map(|(_, specs)| specs.as_ref().ok())
        .flatten()
        .collect();
    let batchable: Vec<(usize, EstimateProbeSpec)> = flat_specs
        .iter()
        .enumerate()
        .filter(|(_, spec)| is_batchable_probe(spec))
        .map(|(idx, spec)| (idx, (*spec).clone()))
        .collect();
    let use_batch = batchable.len() >= 2;
    let mut captures: Vec<Capture<'_>> = vec![Capture::Full];
    if use_batch {
        captures.push(Capture::BatchedProbes(&batchable));
    }
    for (idx, spec) in flat_specs.iter().enumerate() {
        if !(use_batch && is_batchable_probe(spec)) {
            captures.push(Capture::Probe(idx, spec));
        }
    }
    let mut captured = execute_ordered(&captures, slots.capacity(), |capture| match capture {
        Capture::Full => Captured::Full(Box::new(run_both(
            reference,
            candidate,
            &staged.case,
            slots,
        ))),
        Capture::BatchedProbes(batch) => Captured::BatchedProbes(probe_estimates_batched(
            staged, batch, reference, candidate, slots,
        )),
        Capture::Probe(idx, spec) => Captured::Probe(
            *idx,
            probe_estimate(staged, spec, reference, candidate, slots),
        ),
    })
    .into_iter();
    let Some(Captured::Full(full)) = captured.next() else {
        unreachable!("the full run is the first capture");
    };
    let (reference_run, candidate_run) = *full;
    let mut probe_results: Vec<Option<Result<String, String>>> = vec![None; flat_specs.len()];
    for item in captured {
        match item {
            Captured::BatchedProbes(results) => {
                for (idx, result) in results {
                    if let Some(slot) = probe_results.get_mut(idx) {
                        *slot = Some(result);
                    }
                }
            }
            Captured::Probe(idx, result) => {
                if let Some(slot) = probe_results.get_mut(idx) {
                    *slot = Some(result);
                }
            }
            Captured::Full(_) => {}
        }
    }
    let mut probes = probe_results.into_iter().map(|opt| {
        opt.unwrap_or_else(|| Err("internal error: the probe capture is missing".to_string()))
    });
    let (reference_run, candidate_run) = match (reference_run, candidate_run) {
        (Ok(r), Ok(c)) => (r, c),
        (r, c) => {
            let describe = |run: &Result<CapturedRun, DifferentialError>| match run {
                Ok(_) => "ok".to_string(),
                Err(err) => err.to_string(),
            };
            report.check(
                "eof",
                "full run",
                Err(format!(
                    "stata-se: {}; rustata: {}",
                    describe(&r),
                    describe(&c)
                )),
            );
            return live;
        }
    };
    let eof_ok = |run: &CapturedRun| run.eof_completed && run.eof_rc == 0;
    report.check(
        "eof",
        "full run",
        if eof_ok(&reference_run) && eof_ok(&candidate_run) {
            Ok("both engines ran the workflow to end-of-file with _rc 0".to_string())
        } else {
            Err(format!(
                "stata-se eof_completed={} eof_rc={}; rustata eof_completed={} eof_rc={} ({:?})",
                reference_run.eof_completed,
                reference_run.eof_rc,
                candidate_run.eof_completed,
                candidate_run.eof_rc,
                candidate_run.eof_diagnostic
            ))
        },
    );
    let reference_v =
        bundles::verify_workflow_observables(candidate_meta, &staged.case, &reference_run);
    let candidate_v =
        bundles::verify_workflow_observables(candidate_meta, &staged.case, &candidate_run);
    // stata-se reproduces every output (row-order-invariant ones too) ROW FOR ROW against the
    // frozen reference; only then do its row multisets become the live reference for Rustata.
    let reference_checks: Vec<Result<String, String>> = locked
        .expected_outputs
        .iter()
        .map(|o| verify_frozen_output(o, &staged.case, &reference_v, OutputRole::Reference))
        .collect();
    for (locked_output, check) in locked.expected_outputs.iter().zip(&reference_checks) {
        if locked_output.row_order_invariant
            && check.is_ok()
            && let Some(digests) = reference_v
                .outputs
                .iter()
                .find(|o| o.relative_staging_path == locked_output.relative_staging_path)
                .and_then(|o| o.multiset.clone())
        {
            live.insert(locked_output.relative_staging_path.clone(), digests);
        }
    }
    for (locked_output, reference_check) in locked.expected_outputs.iter().zip(reference_checks) {
        let path = &locked_output.relative_staging_path;
        let result = match (
            reference_check.map_err(|e| format!("stata-se: {e}")),
            verify_frozen_output(
                locked_output,
                &staged.case,
                &candidate_v,
                OutputRole::Candidate(&live),
            )
            .map_err(|e| format!("rustata: {e}")),
        ) {
            (Ok(_), Ok(summary)) if locked_output.row_order_invariant => Ok(format!(
                "{} — fresh in both engines; stata-se matches the frozen semantic reference row for row, rustata its order-invariant aggregates and the live stata-se row multiset; {summary}",
                locked_output.decoder
            )),
            (Ok(summary), Ok(_)) => Ok(format!(
                "{} — fresh in both engines, both match the frozen semantic reference; {summary}",
                locked_output.decoder
            )),
            (r, c) => Err([r.err(), c.err()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("; ")),
        };
        report.check("output", path.clone(), result);
    }
    let recorded = locked.stata_se_qualification.terminal_estimation.as_ref();
    let key = |t: Option<&bundles::TerminalEstimation>| {
        t.map(|t| (t.cmd.clone(), t.depvar.clone(), t.n, t.b_columns))
    };
    report.check(
        "terminal_estimation",
        "e(cmd) e(depvar) e(N) e(b)",
        if key(reference_v.terminal_estimation.as_ref()) == key(recorded)
            && key(candidate_v.terminal_estimation.as_ref()) == key(recorded)
        {
            Ok(format!(
                "matches the recorded qualification evidence {recorded:?}"
            ))
        } else {
            Err(format!(
                "recorded {recorded:?}; stata-se {:?}; rustata {:?}",
                reference_v.terminal_estimation, candidate_v.terminal_estimation
            ))
        },
    );
    report.check(
        "run_parity",
        "compare_runs",
        compare_runs(&staged.case, &reference_run, &candidate_run)
            .map(|()| {
                format!(
                    "{} outputs and the terminal e() observables agree under compare_runs",
                    staged.case.capture_output_files.len()
                )
            })
            .map_err(|report| report.to_string()),
    );
    if locked.stratum == bundles::Stratum::W3 {
        let v = verify_workflow_trace(locked, &candidate_run.execution_trace);
        let detail = format!(
            "{} disk ado(s), {} Mata function(s){}: {}",
            v.required_disk_ados,
            v.required_mata_functions,
            v.mata_owner
                .as_ref()
                .map_or_else(String::new, |(p, sha)| format!(" owned by {p} ({sha})")),
            v.detail
        );
        report.check(
            "trace",
            "expected_disk_ados + expected_mata_functions",
            if v.passed { Ok(detail) } else { Err(detail) },
        );
    }
    for (name, plan) in plans {
        match plan {
            Ok(specs) if specs.is_empty() => report.check(
                "estimate",
                name,
                Err("the declared estimate expands to no probe".to_string()),
            ),
            Ok(specs) => {
                for spec in specs {
                    let result = probes.next().unwrap_or_else(|| {
                        Err("internal error: the probe capture is missing".to_string())
                    });
                    report.check("estimate", spec.name, result);
                }
            }
            Err(err) => report.check("estimate", name, Err(err)),
        }
    }
    live
}

fn format_probe_outcome(spec: &EstimateProbeSpec, outcome: ProbeOutcome) -> Result<String, String> {
    let placement = probe_placement(spec);
    if outcome.passed() {
        Ok(format!("{placement}: {}", outcome.detail))
    } else {
        Err(format!("{placement}: {}", outcome.failures.join("; ")))
    }
}

fn probe_estimate(
    staged: &StagedWorkflow,
    spec: &EstimateProbeSpec,
    reference: &(dyn DifferentialEngine + Sync),
    candidate: &(dyn DifferentialEngine + Sync),
    slots: &EngineSlots,
) -> Result<String, String> {
    let case = build_probe_case(staged, spec).map_err(|err| err.to_string())?;
    let (reference_run, candidate_run) = run_both(reference, candidate, &case, slots);
    let reference_run = reference_run.map_err(|err| format!("stata-se: {err}"))?;
    let candidate_run = candidate_run.map_err(|err| format!("rustata: {err}"))?;
    let outcome = evaluate_probe(spec, &case, &reference_run, &candidate_run);
    format_probe_outcome(spec, outcome)
}

fn probe_estimates_batched(
    staged: &StagedWorkflow,
    batch: &[(usize, EstimateProbeSpec)],
    reference: &(dyn DifferentialEngine + Sync),
    candidate: &(dyn DifferentialEngine + Sync),
    slots: &EngineSlots,
) -> Vec<(usize, Result<String, String>)> {
    let specs: Vec<EstimateProbeSpec> = batch.iter().map(|(_, s)| s.clone()).collect();
    let case = match build_batched_probe_case(staged, &specs) {
        Ok(case) => case,
        Err(err) => {
            let msg = err.to_string();
            return batch
                .iter()
                .map(|(idx, spec)| (*idx, Err(format!("{}: {msg}", probe_placement(spec)))))
                .collect();
        }
    };
    let (reference_run, candidate_run) = run_both(reference, candidate, &case, slots);
    let (reference_run, candidate_run) = match (reference_run, candidate_run) {
        (Ok(r), Ok(c)) => (r, c),
        (r, c) => {
            let msg = [
                r.err().map(|err| format!("stata-se: {err}")),
                c.err().map(|err| format!("rustata: {err}")),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join("; ");
            return batch
                .iter()
                .map(|(idx, spec)| (*idx, Err(format!("{}: {msg}", probe_placement(spec)))))
                .collect();
        }
    };
    let outcomes = evaluate_batched_probes(staged, &specs, &reference_run, &candidate_run);
    batch
        .iter()
        .zip(outcomes)
        .map(|((idx, spec), outcome)| (*idx, format_probe_outcome(spec, outcome)))
        .collect()
}

/// The release benchmark of a benchmark-mode run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BenchmarkPlan {
    pub binaries: BenchBinaries,
    pub warmups: usize,
    pub reps: usize,
}

/// Inputs of one replication report run.
pub struct ReplicationRun<'a> {
    /// `W2`, `W2+W3`, ...
    pub scope: &'a str,
    /// Locked slots whose name starts with any of these prefixes are in scope (manifest order).
    pub slot_prefixes: &'a [&'a str],
    /// Fixed denominator the report must cover.
    pub denominator: usize,
    pub frozen: &'a CandidatesFrozen,
    pub manifest: &'a BundleManifest,
    pub cache: &'a CorpusCache,
    /// The LIVE reference engine (stata-se); every capture goes through
    /// [`Self::reference_cache`].
    pub reference: &'a (dyn DifferentialEngine + Sync),
    /// The Rustata engine parity runs; the `rustata-cli` binary it executes must be
    /// [`Self::release_binary_path`] (parity and timing test the SAME binary).
    pub candidate: &'a RustataEngine,
    pub reference_evidence: ReferenceEngineEvidence,
    /// The stata-se reference capture cache.
    pub reference_cache: &'a ReferenceCache,
    /// Identity of the reference stata-se (keys the cache; `Err` disables it, fail closed).
    pub stata_identity: Result<StataSeIdentity, String>,
    pub release_binary: ReleaseBinaryEvidence,
    /// The verified release `rustata-cli` (re-hashed after the run).
    pub release_binary_path: PathBuf,
    pub git: GitEvidence,
    pub settings: ReplicationSettings,
    /// The benchmark (`Some` exactly in [`ReportMode::Benchmark`]).
    pub benchmark: Option<BenchmarkPlan>,
}

struct Phase1Workflow<'a> {
    report: WorkflowReport,
    bench_context: Option<(&'a FrozenCandidate, StagedWorkflow, LiveMultisetDigests)>,
}

/// Phase 1: untimed parity + stata-se reference cache fill of one in-scope locked workflow.
fn run_workflow_phase1<'a>(
    run: &ReplicationRun<'a>,
    locked: &LockedWorkflow,
    slots: &EngineSlots,
) -> Phase1Workflow<'a> {
    let mut report = WorkflowReport::new(locked);
    let started = std::time::Instant::now();
    let mut bench_context = None;
    match (
        run.frozen.candidate(&locked.workflow_id),
        bundles::stage_locked_workflow(run.frozen, locked, run.cache),
    ) {
        (Some(candidate_meta), Ok(staged)) => {
            let key = run
                .stata_identity
                .as_ref()
                .map_err(Clone::clone)
                .and_then(|identity| {
                    ReferenceCacheKey::for_workflow(
                        locked,
                        &run.manifest.manifest_amendments,
                        &staged,
                        identity,
                    )
                    .map_err(|err| err.to_string())
                });
            let reference = run
                .reference_cache
                .session(&locked.workflow_id, key, run.reference);
            let live = evaluate_workflow_parity(
                candidate_meta,
                locked,
                &staged,
                &run.manifest.manifest_amendments,
                &reference,
                run.candidate,
                slots,
                &mut report,
            );
            let provenance = reference.finish();
            eprintln!(
                "[replication] {} {}: parity {} ({}/{} observables, {:.1}s; stata-se reference cache {}{})",
                locked.slot,
                locked.workflow_id,
                if report.failures.is_empty() {
                    "ok"
                } else {
                    "FAILED"
                },
                report.observables.iter().filter(|c| c.passed).count(),
                report.observables.len(),
                started.elapsed().as_secs_f64(),
                provenance.status.label(),
                provenance
                    .key_prefix
                    .as_ref()
                    .map_or_else(String::new, |k| format!(" {k}"))
            );
            report.reference_cache = Some(provenance);
            if run.benchmark.is_some() {
                bench_context = Some((candidate_meta, staged, live));
            }
        }
        (None, _) => report
            .failures
            .push("not a frozen candidate (fail closed)".to_string()),
        (_, Err(err)) => report
            .failures
            .push(format!("staging failed (fail closed): {err}")),
    }
    Phase1Workflow {
        report,
        bench_context,
    }
}

/// Phase 2 (benchmark mode only, strictly serial after Phase 1 workers drain): time `locked` on
/// an idle host and finalize its [`WorkflowReport`].
fn finalize_workflow_phase2(
    run: &ReplicationRun<'_>,
    locked: &LockedWorkflow,
    mut state: Phase1Workflow<'_>,
) -> WorkflowReport {
    if let (Some(plan), Some((candidate_meta, staged, live))) =
        (&run.benchmark, state.bench_context.take())
    {
        let verify =
            |engine: BenchEngine, outputs: &BTreeMap<String, Vec<u8>>| -> Result<(), String> {
                verify_bench_outputs(candidate_meta, locked, &staged.case, engine, &live, outputs)
            };
        let timing = bench_workflow(
            &staged.case,
            &staged.harness_do_script,
            &plan.binaries,
            plan.warmups,
            plan.reps,
            &verify,
        );
        eprintln!(
            "[replication] {} benchmark (paper only): stata-se {:?} ms, rustata {:?} ms, speedup {:?} (whole process: {:?} ms, {:?} ms)",
            locked.slot,
            timing.stata_se.reps_ms,
            timing.rustata.reps_ms,
            timing.speedup,
            timing.stata_se.reps_process_ms,
            timing.rustata.reps_process_ms
        );
        state.report.timing = Some(timing);
    }
    state.report.finish();
    state.report
}

/// Assemble the report of `workflows` (canonical manifest order) and summarize it.
fn assemble_report(
    run: &ReplicationRun<'_>,
    filter: Option<WorkflowFilterEvidence>,
    parity_jobs: usize,
    benchmark_jobs: Option<usize>,
    workflows: Vec<WorkflowReport>,
) -> ReplicationReport {
    let benchmark = run.benchmark.as_ref();
    let mut report = ReplicationReport {
        schema: REPORT_SCHEMA.to_string(),
        schema_version: REPORT_SCHEMA_VERSION,
        scope: run.scope.to_string(),
        generated_at_utc: bundles::utc_timestamp_now(),
        mode: run.settings.mode,
        benchmarks_enabled: benchmark.is_some(),
        benchmarks_complete: false,
        filtered: filter.is_some(),
        workflow_filter: filter,
        parity_jobs,
        benchmark_jobs,
        engine_threads_per_capture: ENGINE_THREADS_PER_CAPTURE,
        git: run.git.clone(),
        release_binary: run.release_binary.clone(),
        parity_binary: run.candidate.cli_binary().map_or_else(
            |err| format!("unresolved: {err}"),
            |binary| binary.display().to_string(),
        ),
        release_binary_sha256_after_run: std::fs::read(&run.release_binary_path)
            .map(|bytes| crate::sha256_hex(&bytes))
            .unwrap_or_else(|err| format!("unreadable: {err}")),
        reference_engine: run.reference_evidence.clone(),
        reference_cache: run.reference_cache.evidence(&run.stata_identity),
        benchmark_protocol: benchmark.map(|b| BenchmarkProtocol::standard(b.warmups, b.reps)),
        denominator: run.denominator,
        manifest_amendments: run
            .manifest
            .manifest_amendments
            .iter()
            .filter(|a| workflows.iter().any(|w| w.workflow_id == a.workflow_id))
            .cloned()
            .collect(),
        workflows,
        summary: ReportSummary::default(),
    };
    report.summarize();
    report
}

/// Run parity (and, in benchmark mode, the serial release benchmark) for every selected
/// in-scope locked workflow and summarize.
///
/// Phase 1 (untimed parity + stata-se reference cache fill) runs up to `settings.jobs` concurrent
/// engine captures across workflows and their probes. In benchmark mode, Phase 1 joins and drains
/// every worker completely before Phase 2 runs timed repetitions strictly serially
/// (`benchmark_jobs = 1`) on an idle host. Rows always come back in canonical manifest order.
pub fn run_replication(run: &ReplicationRun<'_>) -> Result<ReplicationReport, DifferentialError> {
    match (run.settings.mode, &run.benchmark) {
        (ReportMode::Benchmark, None) => {
            return Err(DifferentialError::InvalidCase(
                "benchmark mode requires a benchmark plan".to_string(),
            ));
        }
        (ReportMode::Parity, Some(_)) => {
            return Err(DifferentialError::InvalidCase(
                "parity mode never benchmarks (set RUSTATA_BENCH=1 for benchmark mode)".to_string(),
            ));
        }
        _ => {}
    }
    if run.settings.mode == ReportMode::Benchmark && run.release_binary.profile != "release" {
        return Err(DifferentialError::InvalidCase(format!(
            "benchmark mode requires the `release` profile, not `{}`",
            run.release_binary.profile
        )));
    }
    let in_scope: Vec<&LockedWorkflow> = run
        .manifest
        .workflows
        .iter()
        .filter(|w| run.slot_prefixes.iter().any(|p| w.slot.starts_with(p)))
        .collect();
    let (selected, filter) = match &run.settings.filter {
        None => (in_scope, None),
        Some(filter) => {
            let selected = filter.select(&in_scope)?;
            let evidence = WorkflowFilterEvidence {
                env: ENV_WORKFLOW_FILTER.to_string(),
                tokens: filter.tokens.clone(),
                selected_slots: selected.iter().map(|w| w.slot.clone()).collect(),
                in_scope: in_scope.len(),
            };
            (selected, Some(evidence))
        }
    };
    let parity_jobs = run.settings.jobs.clamp(1, MAX_PARITY_JOBS);
    let benchmark_jobs = run.settings.benchmark_jobs();
    eprintln!(
        "[replication] {} mode: {} workflow(s){}, Phase 1 parity {parity_jobs} job(s){}, stata-se reference cache {}",
        run.settings.mode.label(),
        selected.len(),
        filter.as_ref().map_or_else(String::new, |f| format!(
            " (FILTERED {}={})",
            f.env,
            f.tokens.join(",")
        )),
        benchmark_jobs.map_or_else(String::new, |bj| format!(
            ", Phase 2 timing {bj} job (serial)"
        )),
        run.reference_cache.root().map_or_else(
            || "disabled".to_string(),
            |root| format!(
                "{}{}",
                root.display(),
                if run.reference_cache.refresh() {
                    " (refresh)"
                } else {
                    ""
                }
            )
        )
    );
    // One run-wide budget: Phase 1 workflow workers and their probe captures share `parity_jobs`
    // engine slots; `run_two_phase_ordered` joins and drains every Phase 1 worker before Phase 2
    // starts serial timed benchmarks (`benchmark_jobs = 1`).
    let slots = EngineSlots::new(parity_jobs);
    let phase1_results = execute_ordered(&selected, parity_jobs, |locked| {
        run_workflow_phase1(run, locked, &slots)
    });
    assert_eq!(
        slots.in_flight(),
        0,
        "Phase 1 parity workers must drain completely before Phase 2 serial timing"
    );
    let workflows: Vec<WorkflowReport> = selected
        .iter()
        .zip(phase1_results)
        .map(|(locked, state)| finalize_workflow_phase2(run, locked, state))
        .collect();
    Ok(assemble_report(
        run,
        filter,
        parity_jobs,
        benchmark_jobs,
        workflows,
    ))
}

fn ms(value: Option<f64>) -> String {
    value.map_or_else(|| "—".to_string(), |v| format!("{v:.1}"))
}

fn ratio(value: Option<f64>) -> String {
    value.map_or_else(|| "—".to_string(), |v| format!("{v:.2}×"))
}

fn reps(values: &[f64]) -> String {
    if values.is_empty() {
        return "—".to_string();
    }
    values
        .iter()
        .map(|v| format!("{v:.1}"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ")
}

/// One-cell summary of a workflow's reference-cache provenance.
fn cache_cell(w: &WorkflowReport) -> String {
    w.reference_cache.as_ref().map_or_else(
        || "—".to_string(),
        |c| {
            c.key_prefix.as_ref().map_or_else(
                || c.status.label().to_string(),
                |k| format!("{} `{k}`", c.status.label()),
            )
        },
    )
}

/// Render the report as Markdown.
#[must_use]
pub fn render_markdown(report: &ReplicationReport) -> String {
    let s = &report.summary;
    let benchmark = report.benchmarks_enabled;
    let mut md = String::new();
    let _ = writeln!(
        md,
        "# {} ({})\n",
        if benchmark {
            "Replication parity + release benchmark"
        } else {
            "Replication parity"
        },
        report.scope
    );
    let _ = writeln!(md, "- Generated (UTC): {}", report.generated_at_utc);
    let _ = writeln!(
        md,
        "- Mode: **{}** — {}",
        report.mode.label(),
        if benchmark {
            format!(
                "benchmarks enabled ({}), Phase 1 parity {} job(s) drained before Phase 2 timing {} job (serial, uncontended timing); timed release benchmark complete: {}",
                report.benchmark_protocol.as_ref().map_or_else(
                    || "NO PROTOCOL RECORDED".to_string(),
                    |p| format!("{} warm-up + {} timed repetitions", p.warmups, p.reps)
                ),
                report.parity_jobs,
                report
                    .benchmark_jobs
                    .map_or_else(|| "UNSET".to_string(), |n| n.to_string()),
                if report.benchmarks_complete {
                    "yes"
                } else {
                    "NO"
                }
            )
        } else {
            format!(
                "benchmarks NOT run (no timings; this is not a release benchmark — set {ENV_BENCH}=1); {} parallel parity job(s): at most {} concurrent engine capture(s) (full runs and estimate probes across all workflows), {} thread each",
                report.parity_jobs, report.parity_jobs, report.engine_threads_per_capture
            )
        }
    );
    if let Some(f) = &report.workflow_filter {
        let _ = writeln!(
            md,
            "- Workflow filter: **FILTERED** `{}={}` selected {} of {} in-scope workflows ({}) — never a full-denominator release result",
            f.env,
            f.tokens.join(","),
            f.selected_slots.len(),
            f.in_scope,
            f.selected_slots.join(", ")
        );
    }
    let _ = writeln!(
        md,
        "- Git SHA: `{}` ({})",
        report.git.sha,
        if report.git.clean {
            "clean tree".to_string()
        } else {
            format!("DIRTY: {} entries", report.git.dirty_entries.len())
        }
    );
    let _ = writeln!(
        md,
        "- Release binary: `{}` (SHA-256 `{}`, {} bytes, profile {}, {}; {} source files compared by content, embedded source digest `{}`, workspace source digest `{}`)",
        report.release_binary.path,
        report.release_binary.sha256,
        report.release_binary.byte_length,
        report.release_binary.profile,
        if report.release_binary.fresh {
            "fresh"
        } else {
            "STALE"
        },
        report.release_binary.inputs_checked,
        report.release_binary.embedded_source_sha256,
        report.release_binary.workspace_source_sha256
    );
    let _ = writeln!(
        md,
        "- Parity binary: `{}` ({}); release binary SHA-256 after the run `{}` ({})",
        report.parity_binary,
        match (
            report.parity_binary == report.release_binary.path,
            benchmark
        ) {
            (true, true) => "the benchmarked release binary",
            (true, false) => "the verified release binary",
            (false, true) => "MISMATCH: not the benchmarked binary",
            (false, false) => "MISMATCH: not the verified release binary",
        },
        report.release_binary_sha256_after_run,
        if report.release_binary_sha256_after_run == report.release_binary.sha256 {
            "unchanged"
        } else {
            "CHANGED"
        }
    );
    let _ = writeln!(
        md,
        "- Reference engine: {} (`{}`)",
        report.reference_engine.engine, report.reference_engine.binary
    );
    let c = &report.reference_cache;
    let _ = writeln!(
        md,
        "- stata-se reference cache: {} (schema {} v{}, capture driver `{}`{}); workflows: {} hit, {} miss, {} refreshed, {} disabled",
        c.root.as_ref().map_or_else(
            || format!(
                "DISABLED ({})",
                c.disabled_reason.as_deref().unwrap_or("no reason recorded")
            ),
            |root| format!(
                "`{root}`{}",
                if c.refresh { " (forced refresh)" } else { "" }
            )
        ),
        c.schema,
        c.schema_version,
        c.capture_driver_sha256,
        c.stata_se.as_ref().map_or_else(
            || format!(
                "; stata-se identity UNAVAILABLE: {}",
                c.stata_se_identity_error.as_deref().unwrap_or("?")
            ),
            |id| format!(
                "; stata-se `{}` {} SHA-256 `{}`",
                id.canonical_path, id.version, id.sha256
            )
        ),
        s.reference_cache_hits,
        s.reference_cache_misses,
        s.reference_cache_refreshed,
        s.reference_cache_disabled
    );
    let _ = writeln!(md, "- Denominator: {}", report.denominator);
    let verdict = if s.all_passed {
        "PASS".to_string()
    } else if report.filtered && s.selected_workflows_passed {
        "SUBSET PASS (filtered — NOT a release result)".to_string()
    } else {
        "FAIL".to_string()
    };
    let _ = writeln!(
        md,
        "- Result: **{verdict}** — parity {}/{} workflows, {}/{} observables verified, {}, {} missing",
        s.parity_passed,
        report.denominator,
        s.observables_verified,
        s.observables_total,
        if benchmark {
            format!(
                "{}/{} benchmarks complete",
                s.benchmarks_completed, report.denominator
            )
        } else {
            "benchmarks not run (parity mode)".to_string()
        },
        s.missing_workflows
    );
    if benchmark {
        let _ = writeln!(
            md,
            "- Speedup, {} time (stata-se ÷ rustata): median {}, geometric mean {}",
            s.timing_basis.map_or("—", TimingBasis::label),
            ratio(s.median_speedup),
            ratio(s.geometric_mean_speedup)
        );
        let _ = writeln!(
            md,
            "- Total time (sum of medians): stata-se {} ms, rustata {} ms ({})",
            ms(s.stata_se_total_median_ms),
            ms(s.rustata_total_median_ms),
            ratio(s.aggregate_speedup)
        );
    }
    if s.traces_required > 0 {
        let _ = writeln!(
            md,
            "- W3 execution-trace proof: {}/{} workflows (every pinned disk ado and Mata function traced with its SHA-256)",
            s.traces_verified, s.traces_required
        );
    }
    if benchmark {
        let _ = writeln!(
            md,
            "- Benchmark failures: {}, timeouts: {}",
            s.benchmark_failures, s.benchmark_timeouts
        );
    }
    let problems = report.problems();
    if !problems.is_empty() {
        let _ = writeln!(md, "\nNot a passing release result:\n");
        for p in &problems {
            let _ = writeln!(md, "- {}", cell(&bounded_detail(p.clone())));
        }
    }
    if let Some(basis) = s.timing_basis {
        let _ = writeln!(md, "\n## Speedup by paper length\n");
        md.push_str(&render_paper_length_table(
            &s.speedup_by_paper_length,
            basis,
        ));
    }
    let _ = writeln!(md, "\n## Workflows\n");
    // The trace column appears only when W3 workflows are reported (W2-only reports keep
    // the layout).
    let has_w3 = report.workflows.iter().any(|w| w.slot.starts_with("W3"));
    let trace_head = if has_w3 { " Trace |" } else { "" };
    let trace_rule = if has_w3 { "---|" } else { "" };
    if benchmark {
        let _ = writeln!(
            md,
            "| Slot | Workflow | Parity | Observables verified |{trace_head} stata-se paper median (ms) | rustata paper median (ms) | Speedup | stata-se paper reps (ms) | rustata paper reps (ms) | Reference cache |"
        );
        let _ = writeln!(md, "|---|---|---|---|{trace_rule}---|---|---|---|---|---|");
    } else {
        let _ = writeln!(
            md,
            "| Slot | Workflow | Parity | Observables verified |{trace_head} Reference cache |"
        );
        let _ = writeln!(md, "|---|---|---|---|{trace_rule}---|");
    }
    for w in &report.workflows {
        let t = w.timing.as_ref();
        let trace = if has_w3 {
            format!(
                " {} |",
                match w.trace_check() {
                    None if w.slot.starts_with("W3") => "MISSING",
                    None => "n/a",
                    Some(c) if c.passed => "ok",
                    Some(_) => "FAIL",
                }
            )
        } else {
            String::new()
        };
        let head = format!(
            "| {} | {} | {} | {}/{} |{trace}",
            w.slot,
            cell(&w.workflow_id),
            if w.parity_passed { "PASS" } else { "FAIL" },
            w.observables_verified,
            w.observables_total,
        );
        if benchmark {
            let _ = writeln!(
                md,
                "{head} {} | {} | {} | {} | {} | {} |",
                ms(t.and_then(|t| t.stata_se.median_ms)),
                ms(t.and_then(|t| t.rustata.median_ms)),
                ratio(t.and_then(|t| t.speedup)),
                t.map_or_else(|| "—".to_string(), |t| reps(&t.stata_se.reps_ms)),
                t.map_or_else(|| "—".to_string(), |t| reps(&t.rustata.reps_ms)),
                cache_cell(w)
            );
        } else {
            let _ = writeln!(md, "{head} {} |", cache_cell(w));
        }
    }
    let _ = writeln!(md, "\n## Benchmark protocol\n");
    match &report.benchmark_protocol {
        Some(p) => {
            let _ = writeln!(
                md,
                "- {} warm-up + {} timed repetitions per workflow per engine",
                p.warmups, p.reps
            );
            let _ = writeln!(md, "- Rustata: `{}`", p.rustata_command);
            let _ = writeln!(md, "- stata-se: `{}`", p.stata_se_command);
            let _ = writeln!(md, "- Staging: {}", p.staging);
            let _ = writeln!(md, "- Timing: {}", p.timing);
        }
        None => {
            let _ = writeln!(
                md,
                "Not run: parity mode times nothing. Set `{ENV_BENCH}=1` (or `scripts/verify-workbench-release.sh --bench`) for the serial interleaved stata-se vs rustata release benchmark."
            );
        }
    }
    if !report.manifest_amendments.is_empty() {
        let _ = writeln!(md, "\n## Manifest amendments\n");
        let _ = writeln!(
            md,
            "The frozen queue is unchanged; each locked field below deviates from it (or from the qualification lock) only as recorded.\n"
        );
        let _ = writeln!(
            md,
            "| Ticket | Date | Slot | Workflow | Field | Before | After | Reason |"
        );
        let _ = writeln!(md, "|---|---|---|---|---|---|---|---|");
        for a in &report.manifest_amendments {
            let slot = report
                .workflows
                .iter()
                .find(|w| w.workflow_id == a.workflow_id)
                .map_or("?", |w| w.slot.as_str());
            let _ = writeln!(
                md,
                "| {} | {} | {slot} | {} | `{}` | {} | {} | {} |",
                a.ticket,
                a.date,
                cell(&a.workflow_id),
                cell(&a.field),
                cell(&amendment_value(&a.before)),
                cell(&amendment_value(&a.after)),
                cell(&a.reason)
            );
        }
    }
    for w in &report.workflows {
        let _ = writeln!(md, "\n## {} — {}\n", w.slot, cell(&w.workflow_id));
        let _ = writeln!(md, "- DOI: {}; entrypoint `{}`", w.doi, w.entrypoint);
        let _ = writeln!(
            md,
            "- Parity: {} ({}/{} observables; {} declared outputs, {} declared estimates expanding to {} probes)",
            if w.parity_passed { "PASS" } else { "FAIL" },
            w.observables_verified,
            w.observables_total,
            w.declared_outputs,
            w.declared_estimates,
            w.expected_estimate_probes
        );
        if let Some(c) = w.trace_check() {
            let _ = writeln!(
                md,
                "- Execution trace: {} — {}",
                if c.passed { "ok" } else { "FAIL" },
                cell(&c.detail)
            );
        } else if w.slot.starts_with("W3") {
            let _ = writeln!(md, "- Execution trace: MISSING");
        }
        if let Some(c) = &w.reference_cache {
            let _ = writeln!(
                md,
                "- stata-se reference: {}{} ({} cached / {} live capture(s){}{}); {}",
                c.status.label(),
                c.key_prefix
                    .as_ref()
                    .map_or_else(String::new, |k| format!(" (key `{k}`)")),
                c.captures_cached,
                c.captures_live,
                if c.captures_uncacheable > 0 {
                    format!(", {} uncacheable", c.captures_uncacheable)
                } else {
                    String::new()
                },
                if c.captures_failed > 0 {
                    format!(", {} FAILED", c.captures_failed)
                } else {
                    String::new()
                },
                cell(&c.detail)
            );
        }
        if let Some(t) = &w.timing {
            for e in [&t.stata_se, &t.rustata] {
                let _ = writeln!(
                    md,
                    "- {} ({} time): warm-up {} ms; reps {} ms; median {} ms; whole-process reps {} ms; host wall reps {} ms; early exits {}; failures {}; timeouts {}",
                    e.engine,
                    t.timing_basis.label(),
                    reps(&e.warmup_ms),
                    reps(&e.reps_ms),
                    ms(e.median_ms),
                    reps(&e.reps_process_ms),
                    reps(&e.reps_wall_ms),
                    e.early_exits,
                    e.failures.len(),
                    e.timeouts
                );
                for failure in &e.failures {
                    let _ = writeln!(md, "  - {}", cell(failure));
                }
            }
            let _ = writeln!(
                md,
                "- Speedup: {} (timeout {} s per run)",
                ratio(t.speedup),
                t.timeout_secs
            );
        }
        let _ = writeln!(md, "\n| Kind | Observable | Status | Detail |");
        let _ = writeln!(md, "|---|---|---|---|");
        for c in &w.observables {
            let _ = writeln!(
                md,
                "| {} | {} | {} | {} |",
                c.kind,
                cell(&c.name),
                if c.passed { "ok" } else { "FAIL" },
                cell(&c.detail)
            );
        }
        if !w.failures.is_empty() {
            let _ = writeln!(md, "\nFailures:\n");
            for failure in &w.failures {
                let _ = writeln!(md, "- {}", cell(failure));
            }
        }
    }
    md
}

/// Longest amendment value shown in the Markdown table (the JSON report keeps it verbatim).
const MAX_AMENDMENT_VALUE_CHARS: usize = 400;

/// Compact one-line rendering of an amendment value for the Markdown table.
fn amendment_value(value: &serde_json::Value) -> String {
    let text = value.to_string();
    let total = text.chars().count();
    if total <= MAX_AMENDMENT_VALUE_CHARS {
        return text;
    }
    let kept: String = text.chars().take(MAX_AMENDMENT_VALUE_CHARS).collect();
    format!(
        "{kept} … [{} more characters in the JSON report]",
        total - MAX_AMENDMENT_VALUE_CHARS
    )
}

/// Write `<dir>/<stem>.json` and `<dir>/<stem>.md` atomically; returns both paths.
pub fn write_report(
    report: &ReplicationReport,
    dir: &Path,
    stem: &str,
) -> Result<(PathBuf, PathBuf), DifferentialError> {
    let json_path = dir.join(format!("{stem}.json"));
    let md_path = dir.join(format!("{stem}.md"));
    let mut json = serde_json::to_string_pretty(report)?;
    json.push('\n');
    bundles::write_atomic(&json_path, json.as_bytes())?;
    bundles::write_atomic(&md_path, render_markdown(report).as_bytes())?;
    Ok((json_path, md_path))
}
