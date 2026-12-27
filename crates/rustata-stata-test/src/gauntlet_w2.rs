//! The Papers 11–30 fixed-denominator, fast 1-pass compatibility gauntlet.
//!
//! The frozen roster v6 (20 original slots `#11`–`#30`, 5 of them canaries, plus 3 `CC0 1.0`
//! reserves `R1`–`R3`) is encoded as METADATA ONLY in
//! `crates/rustata-stata-test/gauntlet/papers_11_30_roster.json` ([`GauntletRoster`]): pinned
//! deposit / Git versions and per-file SHA-256 digests, real `.do` entrypoints, separate
//! `bundle_license` / `dependency_license` / `data_access` fields, canary flags, the explicit
//! pre-freeze exclusions (and how each is honoured, with line provenance), the line patches that
//! normalize hard-coded paths, the community dependency packages each slot stages, and any
//! recorded blocker. Zero third-party payload bytes are tracked: deposits, archives and
//! dependency files are provisioned into the untracked `$RUSTATA_GAUNTLET_CACHE` (default
//! `$HOME/.cache/rustata-papers-11-30`) by [`provision_slot`], the ONLY network path (anonymous
//! GETs, strictly serial 2.5 s pacing, SHA-256 + byte-length pins, atomic writes).
//!
//! The live gauntlet ([`run_gauntlet`]) runs every selected slot ONCE (no benchmark loop) in the
//! release `rustata-cli` and in stata-se, each in its own bubblewrap-confined stage with a private
//! `HOME` whose `ado/plus` holds exactly the slot's pinned dependency packages (the host's own
//! `~/ado/plus` is masked and never touched), strictly single-threaded
//! ([`ENGINE_THREADS_PER_CAPTURE`] = 1, `RAYON_NUM_THREADS=1`), up to `RUSTATA_PARITY_JOBS` slots
//! at a time. stata-se reference captures are cached outside git under
//! `$RUSTATA_GAUNTLET_REF_CACHE` with the fail-closed invariants ([`GauntletRefCache`]).
//! Each slot is compared on return codes and completion of every declared entrypoint, every
//! table / dataset output (numeric tolerance `rtol = 1e-6`, `atol = 1e-8`; tab-delimited tables
//! cell by cell at fixed column indices), every exported figure (existence, magic bytes, positive
//! dimensions; declared in-memory graphs are exported by the harness), one validated terminal
//! `e()` / `r()` observation per entrypoint and one validated observation per declared
//! [`ObservationCheckpoint`] (a hash-pinned dump inserted right after an intermediate estimation
//! line, so earlier results the entrypoint later overwrites are compared too); and it passes
//! only when every machine-checkable [`RequiredCheck`] realizing its frozen `expected_outputs`
//! is satisfied: every required output by EXACT stage-relative path (and exact decoded row
//! count where declared), every required numeric value in the observation that carries it.
//! Output bytes matching
//! a pinned third-party payload are carried, cached and compared as digest-only evidence. The
//! report ([`GauntletReport`], `target/gauntlet-papers-11-30.{json,md}`) always
//! states `original_pass / 20`, `original_blocked / 20`, `canary_pass / 5` and
//! `reserve_pass / 3` SEPARATELY: a reserve never replaces or hides a blocked original slot.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::DifferentialError;
use crate::bundles::{self, Pacer};
use crate::compare::{
    ParityMismatch, compare_csv_bytes, compare_dta_bytes, compare_text_table_bytes,
    compare_xlsx_bytes,
};
use crate::driver::{
    ConfinedCommand, STAGE_HOME_DIR, STAGE_STATATMP_DIR, STAGE_STATE_DIR, Sandbox, Stage,
    normalize_stage_paths, run_confined, safe_fs,
};
use crate::report::{
    ENGINE_THREADS_PER_CAPTURE, EngineSlots, GitEvidence, ReleaseBinaryEvidence, StataSeIdentity,
    execute_ordered,
};
use crate::schema::{DiffCase, OutputDecoder};
use crate::sha256_hex;

// ---------------------------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------------------------

/// The tracked roster metadata (metadata only; zero third-party payload bytes).
pub const ROSTER_JSON: &str = include_str!("../gauntlet/papers_11_30_roster.json");
/// Schema tag of [`GauntletRoster`].
pub const ROSTER_SCHEMA: &str = "rustata.gauntlet_papers_11_30_roster";
/// Schema version of [`GauntletRoster`].
pub const ROSTER_SCHEMA_VERSION: u32 = 1;
/// The frozen roster version this gauntlet encodes.
pub const FROZEN_ROSTER_VERSION: u32 = 6;
/// Fixed original denominator.
pub const ORIGINAL_SLOTS: usize = 20;
/// Fixed reserve count.
pub const RESERVE_SLOTS: usize = 3;
/// Fixed canary count.
pub const CANARY_SLOTS: usize = 5;
/// The original slot ids, in roster order.
pub const ORIGINAL_IDS: [&str; ORIGINAL_SLOTS] = [
    "#11", "#12", "#13", "#14", "#15", "#16", "#17", "#18", "#19", "#20", "#21", "#22", "#23",
    "#24", "#25", "#26", "#27", "#28", "#29", "#30",
];
/// The reserve ids, in roster order.
pub const RESERVE_IDS: [&str; RESERVE_SLOTS] = ["R1", "R2", "R3"];
/// The frozen canaries.
pub const CANARY_IDS: [&str; CANARY_SLOTS] = ["#12", "#14", "#17", "#27", "#28"];
/// SHA-256 of the frozen `ivcrc` fixture (slot `#24`).
pub const IVCRC_FIXTURE_SHA256: &str =
    "605eda931d0e90fbede8a7771f70e140b23579a4991d2f8e27e18d11fe724862";
/// Default numeric tolerances (frozen denominator policy).
pub const DEFAULT_RTOL: f64 = 1e-6;
pub const DEFAULT_ATOL: f64 = 1e-8;

/// Opt-in switch for the live 23-slot gauntlet.
pub const ENV_GAUNTLET: &str = "RUSTATA_GAUNTLET_W2";
/// Comma-separated slot ids (`#12,R1`, or bare `12`) selecting a filtered (non-release) subset.
pub const ENV_GAUNTLET_FILTER: &str = "RUSTATA_GAUNTLET_FILTER";
/// Untracked deposit / dependency cache.
pub const ENV_GAUNTLET_CACHE: &str = "RUSTATA_GAUNTLET_CACHE";
/// Untracked stata-se reference capture cache (`off` disables).
pub const ENV_GAUNTLET_REF_CACHE: &str = "RUSTATA_GAUNTLET_REF_CACHE";
/// `1` forces a live re-capture of every reference.
pub const ENV_GAUNTLET_REFRESH: &str = "RUSTATA_GAUNTLET_REFRESH_REF_CACHE";
/// Directory holding the frozen roster / blueprint / fixtures (never tracked).
pub const ENV_GAUNTLET_FROZEN_DIR: &str = "RUSTATA_GAUNTLET_FROZEN_DIR";
/// Local text mirror of the census sources (pinned mirror inputs; never tracked).
pub const ENV_CENSUS_SOURCES: &str = "RUSTATA_GAUNTLET_CENSUS_SOURCES";
/// Default cache directory name under `$HOME/.cache`.
pub const GAUNTLET_CACHE_DIR: &str = "rustata-papers-11-30";
/// Default reference cache directory name under `$HOME/.cache`.
pub const GAUNTLET_REF_CACHE_DIR: &str = "rustata-papers-11-30-ref-cache";
/// Report file stem under the target directory.
pub const REPORT_STEM: &str = "gauntlet-papers-11-30";
/// Report schema tag / version.
pub const REPORT_SCHEMA: &str = "rustata.gauntlet_papers_11_30_report";
pub const REPORT_SCHEMA_VERSION: u32 = 1;
/// Reference capture schema tag / version (bump on any harness / capture change).
/// v2: outputs holding a raw Stata log (a `log using` target, whatever its extension) are never
/// captured, so no v1 capture (which may hold one) is ever reused.
/// v3: the observation dump carries sorted `e()` / `r()` scalars and `r()` matrices between
/// begin / end markers (one valid observation per entrypoint is required to cache or load), and
/// an output whose bytes match a pinned deposit / dependency payload is persisted as
/// digest-only evidence (never as a blob), so no v2 capture (which may hold such a blob, or an
/// empty observation) is ever reused.
/// v4: every declared [`ObservationCheckpoint`] dump (`__gauntlet_chk_<id>.txt`) is captured,
/// persisted and required (fail closed) alongside the terminal observations, so no v3 capture
/// (which has none) is ever reused.
pub const REF_CAPTURE_SCHEMA: &str = "rustata.gauntlet_reference_capture";
pub const REF_CAPTURE_SCHEMA_VERSION: u32 = 4;

/// Generated harness entry script (stage root).
pub const HARNESS_DO: &str = "__gauntlet_harness.do";
/// Completion marker written by the harness after the last entrypoint.
pub const DONE_FILE: &str = "__gauntlet_done.txt";
/// Prefix of the per-entrypoint return-code markers (`__gauntlet_rc_<k>.txt`).
pub const RC_FILE_PREFIX: &str = "__gauntlet_rc_";
/// Prefix of the per-entrypoint terminal `r()` / `e()` observation dumps
/// (`__gauntlet_obs_<k>.txt`, see [`parse_observation`]).
pub const OBS_FILE_PREFIX: &str = "__gauntlet_obs_";
/// Rustata console capture (Rustata diagnostics only; stata-se output is never read).
const CANDIDATE_STDOUT: &str = "__gauntlet_rustata_stdout.txt";
const CANDIDATE_STDERR: &str = "__gauntlet_rustata_stderr.txt";
const REFERENCE_STDERR: &str = "__gauntlet_stata_stderr.txt";
/// Most `e(V)` diagonal entries dumped per entrypoint.
pub const MAX_OBSERVED_V_DIAG: usize = 400;
/// Most cells dumped per `r()` matrix (row-major prefix).
pub const MAX_OBSERVED_MATRIX_CELLS: usize = 400;
/// First line of every observation dump.
pub const OBS_BEGIN: &str = "__gauntlet_observation_begin";
/// Last line of every COMPLETE observation dump (written as the final statement of the
/// captured dump block, so a dump that aborted half-way never validates).
pub const OBS_END: &str = "__gauntlet_observation_end";
/// Prefix of the per-checkpoint observation dumps (`__gauntlet_chk_<id>.txt`, stage root; same
/// format as the terminal dumps, see [`parse_observation`]).
pub const CHECKPOINT_FILE_PREFIX: &str = "__gauntlet_chk_";
/// The only line a checkpoint writes when it runs a second time (its anchor sits inside a loop or
/// a program): the dump then never validates, so a checkpoint observes exactly one execution.
pub const CHECKPOINT_REPEATED: &str = "__gauntlet_checkpoint_repeated";
/// Prefix of the global a checkpoint sets on its first execution (`RUSTATA_GCK_<id>`).
pub const CHECKPOINT_GLOBAL_PREFIX: &str = "RUSTATA_GCK_";
/// Longest checkpoint id (the guard global `RUSTATA_GCK_<id>` stays a 32-character Stata name).
pub const MAX_CHECKPOINT_ID_LEN: usize = 20;
/// The only commands a checkpoint's `statistics` lines may run (r-class, never touching `e()`).
pub const CHECKPOINT_STATISTICS_COMMANDS: [&str; 2] = ["quietly tabstat ", "quietly summarize "];
/// Stage-relative directory the harness exports declared in-memory graphs into
/// (`<dir>/e<k>_<name>.svg`); its files are ordinary (figure) outputs.
pub const GRAPH_EXPORT_DIR: &str = "_gauntlet_graph_exports";
/// Leading token of digest-only output evidence (`<prefix> <sha256> <bytes>`): outputs too big
/// to decode, or whose bytes match a pinned third-party payload, are carried, persisted and
/// compared by SHA-256 + byte length only.
pub const DIGEST_ONLY_PREFIX: &str = "__gauntlet_digest_only__";
/// Default per-engine timeout.
pub const DEFAULT_TIMEOUT_SECS: u64 = 3600;
/// File suffixes never staged, captured, compared or persisted (clean-room: raw Stata logs).
pub const NEVER_CAPTURED_SUFFIXES: [&str; 2] = [".log", ".smcl"];
/// Largest single output decoded for semantic comparison (bigger outputs compare by digest).
pub const MAX_DECODED_OUTPUT_BYTES: u64 = 512 * 1024 * 1024;

// ---------------------------------------------------------------------------------------------
// Roster schema (metadata only)
// ---------------------------------------------------------------------------------------------

/// The tracked gauntlet roster: the frozen roster v6 plus the provisioning / staging metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GauntletRoster {
    pub schema: String,
    pub schema_version: u32,
    pub frozen_roster_version: u32,
    /// SHA-256 of the frozen `roster.json` v6 bytes this metadata encodes.
    pub frozen_roster_sha256: String,
    /// SHA-256 of the frozen `blueprint.md` v6 bytes.
    pub frozen_blueprint_sha256: String,
    pub rustata_baseline_sha: String,
    pub denominator_policy: DenominatorPolicy,
    /// Community dependency packages (pinned file digests; bytes live only in the cache).
    pub dependency_packages: Vec<DependencyPackage>,
    pub slots: Vec<GauntletSlot>,
}

/// The frozen denominator policy.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DenominatorPolicy {
    pub fixed_original_count: usize,
    pub reserve_count: usize,
    pub canary_count: usize,
    pub reporting_rule: String,
    pub parity_threads: usize,
    pub rtol: f64,
    pub atol: f64,
    pub resampling_note: String,
}

/// Original denominator slot or reserve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotRole {
    Original,
    Reserve,
}

/// One roster slot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GauntletSlot {
    /// `#11`..`#30` or `R1`..`R3`.
    pub id: String,
    pub role: SlotRole,
    pub canary: bool,
    pub stratum: String,
    pub source: String,
    pub pinned_version: String,
    pub bundle_license: String,
    pub dependency_license: String,
    pub data_access: String,
    pub authors: String,
    pub title: String,
    /// The frozen entrypoints, verbatim from roster v6.
    pub frozen_entrypoints: Vec<String>,
    /// The frozen pre-freeze exclusions, verbatim from roster v6.
    pub frozen_exclusions: Vec<String>,
    pub expected_outputs: Vec<String>,
    pub targets: Vec<String>,
    /// Pinned deposit files / archives to provision (cache-relative paths).
    pub deposit: Vec<DepositFile>,
    /// The entrypoints the harness runs, in order (stage-relative paths).
    pub runs: Vec<EntrypointRun>,
    /// Line patches applied to staged files (path normalization, pre-freeze exclusions).
    pub patches: Vec<LinePatch>,
    /// How each frozen exclusion is honoured (one per `frozen_exclusions` entry).
    pub exclusion_handling: Vec<ExclusionHandling>,
    /// Dependency package names staged into the private `ado/plus`.
    pub dependencies: Vec<String>,
    /// A recorded upstream / data-access / out-of-scope blocker (the slot still runs for
    /// evidence, but counts as `blocked`).
    pub blocker: Option<SlotBlocker>,
    pub timeout_secs: u64,
    /// Explicit, reasoned tolerance overrides (Tier-2 distributional checks).
    pub tolerance_overrides: Vec<ToleranceOverride>,
    /// Outputs excluded from comparison with a recorded reason (e.g. run-time stamps).
    pub output_exclusions: Vec<OutputExclusion>,
    /// Machine-checkable realizations of `expected_outputs`: an unblocked slot carries at least
    /// one per `expected_outputs` entry, and passes only when every one is satisfied.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_checks: Vec<RequiredCheck>,
    /// Observed `e()` / `r()` values whose VALUE is never reproducible (wall-clock timers),
    /// with a recorded reason: still required to be present in both engines, never compared,
    /// never counted toward a requirement.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub observable_exclusions: Vec<ObservableExclusion>,
    /// Why the terminal `r()` observables of this slot are outside the parity scope (`None` =
    /// they are compared like every other observable). Only an eclass slot may set it: the
    /// slot must require at least one `e()` observable and no `r()` observable (an rclass slot
    /// such as `#20`, whose results ARE its `r()`, can never waive them), and the reason must
    /// be non-empty ([`GauntletSlot::problems`]). The reference capture still stores every
    /// `r()` line; they are dropped from both engines' observations at comparison time only
    /// ([`GauntletSlot::ignores_r_observable`]), and the observation check says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignore_r_observables_reason: Option<String>,
    /// Intermediate observation dumps inserted into staged do-files right after hash-pinned
    /// estimation lines: the results an entrypoint computes and later overwrites (earlier
    /// resampling SEs, intermediate weights, every permutation test) are captured, cached and
    /// compared like the terminal observation, and back the slot's [`RequiredCheck`]s.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checkpoints: Vec<ObservationCheckpoint>,
    /// Optional fail-closed `sortseed` invariance witness for slots whose Stata reference
    /// depends on `set sortseed` (exact ties in input data broken randomly by Stata's unstable
    /// `sort` / Mata `order()`). When set, the harness captures Stata under BOTH the default
    /// `sortseed` and `alternate_sortseed`, verifies that Stata itself genuinely differs across
    /// those two `sortseed`s on any affected observable, and requires Rustata (which uses a
    /// deterministic stable sort) to match one of Stata's exact `sortseed` realizations at full
    /// `rtol` / `atol` precision (zero tolerance loosening).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sortseed_invariance: Option<SortseedInvariance>,
}

/// Fail-closed witness for a slot whose Stata reference depends on `set sortseed`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SortseedInvariance {
    /// Non-default Stata `sortseed` captured alongside the default run (`> 0` and `!= 1001`).
    pub alternate_sortseed: u32,
    /// Why exact input ties make Stata's own output depend on `set sortseed`.
    pub reason: String,
}

/// Which stored results an [`ObservationCheckpoint`] dump carries (its `e(cmd)` / `e(N)` lines
/// are always written, so every dump parses under [`parse_observation`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckpointResults {
    /// Every `r()` scalar and matrix (an r-class command's results, or the declared statistics).
    R,
    /// Every `e()` scalar and matrix (an estimation command's results).
    E,
    /// Both.
    RAndE,
}

impl CheckpointResults {
    const fn has_r(self) -> bool {
        matches!(self, Self::R | Self::RAndE)
    }

    const fn has_e(self) -> bool {
        matches!(self, Self::E | Self::RAndE)
    }
}

/// A first-class intermediate observation: right after original line `after_line` of the staged
/// do-file `file` (verified, like a [`LinePatch`], against the SHA-256 of the file's original
/// bytes and of that exact line before anything is inserted), the harness inserts a
/// Rustata-authored block that writes `__gauntlet_chk_<id>.txt` in the terminal observation
/// format. The block preserves the script's own state: `r()` is put on `_return hold` (and
/// restored, after any declared `statistics` ran and the dump was written), `e()` is only read,
/// and `_rc` is re-established, so downstream lines that read `r()` / `e()` / `_rc` behave as if
/// the block were absent. A second execution of the block (an anchor inside a loop or program)
/// writes [`CHECKPOINT_REPEATED`] instead, which never validates.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservationCheckpoint {
    /// `[a-z][a-z0-9_]*`, at most [`MAX_CHECKPOINT_ID_LEN`] characters.
    pub id: String,
    /// Stage-relative do-file the dump is inserted into.
    pub file: String,
    /// SHA-256 of the file's original (unpatched) bytes.
    pub file_sha256: String,
    /// 1-based original line the dump is inserted right after.
    pub after_line: usize,
    /// SHA-256 of that original line ([`LinePatch::original_sha256`] convention).
    pub anchor_sha256: String,
    /// Which stored results the dump carries.
    pub results: CheckpointResults,
    /// Rustata-authored r-class statistics commands ([`CHECKPOINT_STATISTICS_COMMANDS`]) run
    /// before the dump (their `r()` is dumped, then the script's `r()` is restored), for
    /// results a deposit only displays.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub statistics: Vec<String>,
    pub reason: String,
}

/// The stage-root dump file of checkpoint `id`.
#[must_use]
pub fn checkpoint_file(id: &str) -> String {
    format!("{CHECKPOINT_FILE_PREFIX}{id}.txt")
}

/// An observed value excluded from value comparison (presence-only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ObservableExclusion {
    /// Exact observed name (`r(t1)`).
    pub name: String,
    pub reason: String,
}

/// What a [`RequiredCheck`] counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RequiredCheckKind {
    /// Every one of `required_paths` (a table / dataset, by EXACT stage-relative path) has a
    /// PASSING `table` / `dataset` check (so both engines produced it), and every one has exactly
    /// `exact_rows` decoded observations in both engines when declared.
    Table,
    /// Every one of `required_paths` (a figure, by EXACT stage-relative path) has a PASSING
    /// `figure` check.
    Figure,
    /// At least `min_count` non-missing numeric `e()` / `r()` values whose name starts with
    /// `prefix`: summed over the reference observations of every entrypoint whose observation
    /// check PASSED (no `checkpoints`), or in EACH listed checkpoint, whose checkpoint check
    /// must PASS.
    Observable,
}

/// One machine-checkable requirement realizing a frozen `expected_outputs` entry. A table /
/// figure requirement lists exact `required_paths` (and, for datasets, `exact_rows`) only; an
/// observable requirement a `prefix`, a `min_count` and optionally the `checkpoints` that carry
/// it ([`GauntletSlot::problems`] rejects any other mix).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequiredCheck {
    /// Index into the slot's `expected_outputs`.
    pub expected_output: usize,
    pub kind: RequiredCheckKind,
    /// Table / figure: the exact stage-relative output paths, every one required (an output
    /// under another name, such as a `_copy`, never stands in for one).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_paths: Vec<String>,
    /// Table: the exact observation count every required `.dta` path decodes to, in BOTH
    /// engines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exact_rows: Option<u64>,
    /// Observable: name prefix (`r(`, `e(b)`, `e(V)`, `e(tau`, ...).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prefix: String,
    /// Observable: minimum count of numeric values (>= 1).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub min_count: usize,
    /// Observable: the [`ObservationCheckpoint`] ids that must EACH carry the values (empty =
    /// the terminal observations).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checkpoints: Vec<String>,
    /// Which part of the expected output this realizes (and what it cannot cover).
    pub note: String,
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde `skip_serializing_if` passes a reference
const fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// A pinned deposit file (or archive) in the cache.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DepositFile {
    pub url: String,
    /// Path relative to `<cache>/deposits/`.
    pub cache_path: String,
    pub sha256: String,
    pub bytes: u64,
    /// Where the file lands in the staged tree (`None` for an archive that is extracted).
    pub stage_path: Option<String>,
    pub extract: Option<ArchiveExtract>,
}

/// ZIP extraction of an archive into the staged tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchiveExtract {
    /// Leading member-path prefix removed (e.g. the GitHub `<repo>-<sha>/` directory).
    pub strip_prefix: String,
    /// Stage-relative directory the members land in (`""` = stage root).
    pub into: String,
    /// Only members under these (post-strip) prefixes are extracted (`[]` = all).
    pub include_prefixes: Vec<String>,
    /// Members under these (post-strip) prefixes are never extracted (excluded directories,
    /// files no frozen entrypoint reads).
    pub exclude_prefixes: Vec<String>,
}

/// One harness entrypoint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntrypointRun {
    /// The frozen entrypoint this run realizes (verbatim from roster v6).
    pub frozen_entrypoint: String,
    /// Stage-relative do-file.
    pub do_file: String,
    /// Stage-relative working directory the harness `cd`s into first.
    pub cwd: String,
    /// Harness setup lines run from the stage root before the entrypoint (`adopath ++`, output
    /// directory creation, globals a standalone entrypoint expects). `{STAGE}` expands to the
    /// stage root at run time. Recorded verbatim in the report.
    pub preamble: Vec<String>,
    /// Named in-memory graphs (black-box verified in stata-se 19.5 with `graph dir`) that the
    /// entrypoint renders but never `graph export`s. The harness `graph display`s and exports
    /// each one after the entrypoint as `GRAPH_EXPORT_DIR/e<k>_<name>.svg`, an ordinary figure
    /// output in both engines (a graph an engine never created is simply missing, and fails
    /// the slot).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub export_graphs: Vec<String>,
}

/// Why a line patch exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PatchKind {
    /// A hard-coded author path / working directory rewritten to the staged deposit.
    PathNormalization,
    /// A frozen pre-freeze exclusion (out-of-scope block commented out).
    PreFreezeExclusion,
    /// A network install (`ssc`/`net install`, `webuse` from an author site) replaced by the
    /// pinned copy staged from the gauntlet cache (the engines run without network).
    PinnedDependency,
    /// A session-terminating command (`exit, clear`) that would end the batch harness before
    /// the slot's later entrypoints run.
    HarnessControl,
    /// A trailing housekeeping command (`log off` / `log close`) that replaces the
    /// entrypoint's terminal stored results (it posts its own `r()`) before the harness
    /// observes them. Elided only (line count preserved); the harness closes every log itself
    /// right after the observation, so the deposit's computation is unchanged.
    ObservationGuard,
}

/// A line-range rewrite of a staged file. `original_sha256` pins the exact original lines
/// (joined with `\n`, line terminators stripped), so a patch never applies to drifted source.
/// The metadata never carries third-party line text: an action either replaces the range with
/// Rustata-authored lines, substitutes a short token in every line of the range, or elides the
/// range (same line count, so later line provenance is unchanged).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinePatch {
    pub file: String,
    pub first_line: usize,
    pub last_line: usize,
    pub original_sha256: String,
    pub action: PatchAction,
    pub kind: PatchKind,
    /// Index into the slot's `frozen_exclusions` (pre-freeze exclusions only).
    pub exclusion_index: Option<usize>,
    pub reason: String,
}

/// What a [`LinePatch`] does to its pinned line range. `{STAGE}` in Rustata-authored text
/// expands to [`STAGE_ROOT_GLOBAL`] (the stage-root global the harness sets), so staged bytes
/// are identical across stages and engines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum PatchAction {
    /// Replace the range with these Rustata-authored lines.
    Replace { lines: Vec<String> },
    /// Replace every occurrence of `find` with `replace` on every line of the range (each line
    /// must contain `find`).
    Substitute { find: String, replace: String },
    /// Replace every line of the range with a marker comment (line count preserved).
    Elide,
}

/// Stage-independent expansion of `{STAGE}`.
pub const STAGE_ROOT_GLOBAL: &str = "${RUSTATA_STAGE_ROOT}";

/// How one frozen exclusion is honoured.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExclusionHandling {
    pub exclusion_index: usize,
    pub handling: ExclusionMode,
    /// Line provenance (`file:first-last`) or why the block is never reached.
    pub provenance: String,
}

/// Exclusion handling mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExclusionMode {
    /// Commented out by a [`PatchKind::PreFreezeExclusion`] patch.
    Patched,
    /// The excluded block is not on the executed path of any frozen entrypoint.
    NotReached,
    /// The slot is blocked before the block could matter.
    SlotBlocked,
}

/// A recorded blocker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotBlocker {
    pub kind: BlockerKind,
    pub root_cause: String,
    /// File and 1-based line where the blocker bites.
    pub file: String,
    pub line: usize,
}

/// Blocker classes admitted by the honesty guardrail.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockerKind {
    /// Restricted / unbundled data the public deposit does not contain.
    DataAccess,
    /// The deposit cannot be downloaded.
    UpstreamDownload,
    /// A feature not covered by a pre-freeze exclusion.
    Wave3Feature,
    /// A foreign runtime (R / Python / Java / Julia / compiled plugin).
    ForeignRuntime,
    /// Code the entrypoint calls is neither in the deposit nor a published package.
    MissingUpstreamCode,
    /// The pinned deposit code itself fails under the stata-se 19.5 reference, so the slot has
    /// no parity target (the root cause records the reference rc and where it bites).
    ReferenceFailure,
}

/// A reasoned tolerance override for outputs whose stage-relative path starts with `prefix`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ToleranceOverride {
    pub prefix: String,
    /// 1 = exact draw parity at a looser float tolerance, 2 = distributional / moment check.
    pub tier: u8,
    pub rtol: f64,
    pub atol: f64,
    pub reason: String,
}

/// An output excluded from comparison (still required to exist in both engines).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputExclusion {
    pub prefix: String,
    pub reason: String,
}

/// A community dependency package staged into the private `ado/plus`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DependencyPackage {
    pub name: String,
    pub source: String,
    pub license: String,
    pub files: Vec<DependencyFile>,
}

/// One pinned dependency file. `origin` is `census:<rel>` (the local census-source mirror),
/// `wave2:<rel>` (`$HOME/.cache/rustata-wave2-ado`), `deposit:<cache_path>::<member>` (a member
/// of a provisioned deposit ZIP), `deposit:<cache_path>` (a provisioned per-file deposit artifact) or an `http(s)://` URL; the bytes are copied into the gauntlet cache
/// and verified by SHA-256 before staging.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DependencyFile {
    /// Installed file name (`<plus>/<letter>/<name>`).
    pub name: String,
    pub sha256: String,
    pub bytes: u64,
    pub origin: String,
}

impl GauntletRoster {
    /// The tracked roster, parsed and validated.
    pub fn tracked() -> Result<Self, DifferentialError> {
        let roster: Self = serde_json::from_str(ROSTER_JSON)?;
        let problems = roster.problems();
        if !problems.is_empty() {
            return Err(DifferentialError::InvalidCase(format!(
                "tracked gauntlet roster is invalid: {}",
                problems.join("; ")
            )));
        }
        Ok(roster)
    }

    #[must_use]
    pub fn slot(&self, id: &str) -> Option<&GauntletSlot> {
        self.slots.iter().find(|s| s.id == id)
    }

    #[must_use]
    pub fn package(&self, name: &str) -> Option<&DependencyPackage> {
        self.dependency_packages.iter().find(|p| p.name == name)
    }

    /// The SHA-256 of every pinned third-party payload the roster names (every slot's deposit
    /// files / archives and every dependency file). Output bytes matching one are never
    /// persisted (see [`PinnedPayloads`]).
    #[must_use]
    pub fn pinned_payloads(&self) -> PinnedPayloads {
        let digests = self
            .slots
            .iter()
            .flat_map(|s| s.deposit.iter().map(|d| d.sha256.clone()))
            .chain(
                self.dependency_packages
                    .iter()
                    .flat_map(|p| p.files.iter().map(|f| f.sha256.clone())),
            )
            .collect();
        PinnedPayloads { digests }
    }

    /// Every structural / accounting violation (empty = valid). Fail closed.
    #[must_use]
    pub fn problems(&self) -> Vec<String> {
        let mut p = Vec::new();
        if self.schema != ROSTER_SCHEMA || self.schema_version != ROSTER_SCHEMA_VERSION {
            p.push(format!(
                "schema {:?} v{} (expected {ROSTER_SCHEMA:?} v{ROSTER_SCHEMA_VERSION})",
                self.schema, self.schema_version
            ));
        }
        if self.frozen_roster_version != FROZEN_ROSTER_VERSION {
            p.push(format!(
                "frozen roster version {} (expected {FROZEN_ROSTER_VERSION})",
                self.frozen_roster_version
            ));
        }
        for (name, sha) in [
            ("frozen_roster_sha256", &self.frozen_roster_sha256),
            ("frozen_blueprint_sha256", &self.frozen_blueprint_sha256),
        ] {
            if !is_sha256(sha) {
                p.push(format!("{name} is not a SHA-256"));
            }
        }
        let policy = &self.denominator_policy;
        if (
            policy.fixed_original_count,
            policy.reserve_count,
            policy.canary_count,
            policy.parity_threads,
        ) != (ORIGINAL_SLOTS, RESERVE_SLOTS, CANARY_SLOTS, 1)
        {
            p.push(format!(
                "denominator policy {}/{}/{} threads {} (expected {ORIGINAL_SLOTS}/{RESERVE_SLOTS}/{CANARY_SLOTS} threads 1)",
                policy.fixed_original_count,
                policy.reserve_count,
                policy.canary_count,
                policy.parity_threads
            ));
        }
        if policy.rtol.to_bits() != DEFAULT_RTOL.to_bits()
            || policy.atol.to_bits() != DEFAULT_ATOL.to_bits()
        {
            p.push(format!(
                "default tolerance rtol={} atol={} (expected {DEFAULT_RTOL} / {DEFAULT_ATOL})",
                policy.rtol, policy.atol
            ));
        }
        let ids: Vec<&str> = self.slots.iter().map(|s| s.id.as_str()).collect();
        let expected: Vec<&str> = ORIGINAL_IDS.iter().chain(&RESERVE_IDS).copied().collect();
        if ids != expected {
            p.push(format!("slot ids {ids:?} (expected {expected:?} in order)"));
        }
        for slot in &self.slots {
            let want_role = if slot.id.starts_with('R') {
                SlotRole::Reserve
            } else {
                SlotRole::Original
            };
            if slot.role != want_role {
                p.push(format!("{}: role {:?}", slot.id, slot.role));
            }
            if slot.canary != CANARY_IDS.contains(&slot.id.as_str()) {
                p.push(format!("{}: canary flag {}", slot.id, slot.canary));
            }
            if slot.role == SlotRole::Reserve && slot.canary {
                p.push(format!("{}: a reserve can never be a canary", slot.id));
            }
            p.extend(
                slot.problems(self)
                    .into_iter()
                    .map(|m| format!("{}: {m}", slot.id)),
            );
        }
        let mut names = BTreeSet::new();
        for pkg in &self.dependency_packages {
            if !names.insert(pkg.name.as_str()) {
                p.push(format!("duplicate dependency package {}", pkg.name));
            }
            if pkg.license.trim().is_empty() || pkg.source.trim().is_empty() {
                p.push(format!("dependency {}: empty license / source", pkg.name));
            }
            for f in &pkg.files {
                if !is_sha256(&f.sha256) || f.bytes == 0 {
                    p.push(format!("dependency {} {}: bad pin", pkg.name, f.name));
                }
                if f.name.contains('/') || f.name.is_empty() {
                    p.push(format!("dependency {} file name {:?}", pkg.name, f.name));
                }
                if NEVER_CAPTURED_SUFFIXES
                    .iter()
                    .any(|s| f.name.to_ascii_lowercase().ends_with(s))
                {
                    p.push(format!("dependency {} stages a raw Stata log", pkg.name));
                }
            }
        }
        p
    }
}

impl GauntletSlot {
    /// Slot-level violations.
    #[must_use]
    pub fn problems(&self, roster: &GauntletRoster) -> Vec<String> {
        let mut p = Vec::new();
        for (field, value) in [
            ("bundle_license", &self.bundle_license),
            ("dependency_license", &self.dependency_license),
            ("data_access", &self.data_access),
            ("source", &self.source),
            ("pinned_version", &self.pinned_version),
            ("title", &self.title),
        ] {
            if value.trim().is_empty() {
                p.push(format!("empty {field}"));
            }
        }
        if self.frozen_entrypoints.is_empty() {
            p.push("no frozen entrypoints".to_string());
        }
        if self.runs.is_empty() && self.blocker.is_none() {
            p.push("no harness runs and no blocker".to_string());
        }
        for run in &self.runs {
            if !self.frozen_entrypoints.contains(&run.frozen_entrypoint) {
                p.push(format!(
                    "run {:?} realizes no frozen entrypoint",
                    run.frozen_entrypoint
                ));
            }
            if safe_rel(&run.do_file).is_err()
                || (!run.cwd.is_empty() && safe_rel(&run.cwd).is_err())
            {
                p.push(format!("run {:?}: unsafe path", run.do_file));
            }
            let mut graphs = BTreeSet::new();
            for name in &run.export_graphs {
                if !is_stata_name(name) {
                    p.push(format!(
                        "run {:?}: export graph {name:?} is not a Stata name",
                        run.do_file
                    ));
                }
                if !graphs.insert(name.as_str()) {
                    p.push(format!(
                        "run {:?}: export graph {name} listed twice",
                        run.do_file
                    ));
                }
            }
        }
        p.extend(self.required_check_problems());
        p.extend(self.checkpoint_problems());
        for entry in &self.frozen_entrypoints {
            if !self.runs.iter().any(|r| &r.frozen_entrypoint == entry) && self.blocker.is_none() {
                p.push(format!("frozen entrypoint {entry:?} is never run"));
            }
        }
        let mut seen = BTreeSet::new();
        for d in &self.deposit {
            if !is_sha256(&d.sha256) || d.bytes == 0 {
                p.push(format!("deposit {}: bad pin", d.cache_path));
            }
            if !seen.insert(d.cache_path.as_str()) {
                p.push(format!("deposit {} listed twice", d.cache_path));
            }
            if safe_rel(&d.cache_path).is_err() {
                p.push(format!("deposit {}: unsafe cache path", d.cache_path));
            }
            match (&d.stage_path, &d.extract) {
                (Some(path), None) => {
                    if safe_rel(path).is_err() {
                        p.push(format!("deposit {}: unsafe stage path", d.cache_path));
                    }
                }
                (None, Some(x)) => {
                    if !x.into.is_empty() && safe_rel(&x.into).is_err() {
                        p.push(format!("deposit {}: unsafe extract dir", d.cache_path));
                    }
                }
                _ => p.push(format!(
                    "deposit {}: exactly one of stage_path / extract",
                    d.cache_path
                )),
            }
            let lower = d.cache_path.to_ascii_lowercase();
            if NEVER_CAPTURED_SUFFIXES.iter().any(|s| lower.ends_with(s)) {
                p.push(format!(
                    "deposit {} is a raw Stata log (clean-room: never provisioned)",
                    d.cache_path
                ));
            }
            if !(d.url.starts_with("https://") || d.url.starts_with("local:")) {
                p.push(format!("deposit {}: url must be https", d.cache_path));
            }
        }
        for patch in &self.patches {
            if patch.first_line == 0 || patch.last_line < patch.first_line {
                p.push(format!(
                    "patch {}:{}-{}: bad range",
                    patch.file, patch.first_line, patch.last_line
                ));
            }
            if !is_sha256(&patch.original_sha256) {
                p.push(format!("patch {}: bad original pin", patch.file));
            }
            if patch.reason.trim().is_empty() {
                p.push(format!("patch {}: no reason", patch.file));
            }
            match (patch.kind, patch.exclusion_index) {
                (PatchKind::PreFreezeExclusion, Some(i)) if i < self.frozen_exclusions.len() => {}
                (
                    PatchKind::PathNormalization
                    | PatchKind::PinnedDependency
                    | PatchKind::HarnessControl
                    | PatchKind::ObservationGuard,
                    None,
                ) => {}
                _ => p.push(format!(
                    "patch {}:{}: kind / exclusion index mismatch",
                    patch.file, patch.first_line
                )),
            }
            if patch.kind == PatchKind::ObservationGuard && patch.action != PatchAction::Elide {
                p.push(format!(
                    "patch {}:{}: an observation guard only elides",
                    patch.file, patch.first_line
                ));
            }
        }
        // Patches on the same file never overlap.
        let mut by_file: BTreeMap<&str, Vec<(usize, usize)>> = BTreeMap::new();
        for patch in &self.patches {
            by_file
                .entry(patch.file.as_str())
                .or_default()
                .push((patch.first_line, patch.last_line));
        }
        for (file, mut ranges) in by_file {
            ranges.sort_unstable();
            if ranges.windows(2).any(|w| w[1].0 <= w[0].1) {
                p.push(format!("overlapping patches in {file}"));
            }
        }
        let handled: Vec<usize> = self
            .exclusion_handling
            .iter()
            .map(|h| h.exclusion_index)
            .collect();
        let want: Vec<usize> = (0..self.frozen_exclusions.len()).collect();
        if handled != want {
            p.push(format!(
                "exclusion handling {handled:?} (expected one per frozen exclusion, in order: {want:?})"
            ));
        }
        for h in &self.exclusion_handling {
            let patched = self
                .patches
                .iter()
                .any(|pt| pt.exclusion_index == Some(h.exclusion_index));
            match h.handling {
                ExclusionMode::Patched if !patched => p.push(format!(
                    "exclusion {} declared patched but no patch",
                    h.exclusion_index
                )),
                ExclusionMode::NotReached | ExclusionMode::SlotBlocked if patched => {
                    p.push(format!(
                        "exclusion {} has a patch but is declared {:?}",
                        h.exclusion_index, h.handling
                    ))
                }
                ExclusionMode::SlotBlocked if self.blocker.is_none() => p.push(format!(
                    "exclusion {} declared slot_blocked on an unblocked slot",
                    h.exclusion_index
                )),
                _ => {}
            }
            if h.provenance.trim().is_empty() {
                p.push(format!("exclusion {}: empty provenance", h.exclusion_index));
            }
        }
        for dep in &self.dependencies {
            if roster.package(dep).is_none() {
                p.push(format!("unknown dependency package {dep}"));
            }
        }
        if let Some(b) = &self.blocker
            && (b.root_cause.trim().is_empty() || b.file.trim().is_empty() || b.line == 0)
        {
            p.push("blocker without exact root cause and file:line".to_string());
        }
        if self.timeout_secs == 0 {
            p.push("zero timeout".to_string());
        }
        for o in &self.tolerance_overrides {
            if o.reason.trim().is_empty() || !(1..=2).contains(&o.tier) {
                p.push(format!("tolerance override {}: reason / tier", o.prefix));
            }
        }
        for o in &self.output_exclusions {
            if o.reason.trim().is_empty() {
                p.push(format!("output exclusion {}: no reason", o.prefix));
            }
        }
        for o in &self.observable_exclusions {
            if o.reason.trim().is_empty()
                || !(o.name.starts_with("e(") || o.name.starts_with("r("))
                || !o.name.ends_with(')')
            {
                p.push(format!(
                    "observable exclusion {:?}: exact e() / r() name and reason required",
                    o.name
                ));
            }
        }
        if let Some(inv) = &self.sortseed_invariance {
            if inv.alternate_sortseed == 0 || inv.alternate_sortseed == 1001 {
                p.push(
                    "sortseed_invariance.alternate_sortseed must be > 0 and != 1001 (Stata default)"
                        .to_string(),
                );
            }
            if inv.reason.trim().is_empty() {
                p.push("sortseed_invariance: empty reason".to_string());
            }
        }
        p.extend(self.ignore_r_problems());
        p
    }

    /// Violations of [`GauntletSlot::ignore_r_observables_reason`]: a non-empty reason, at
    /// least one required `e()` observable (the slot's results are verified as `e()`), and no
    /// required or presence-only `r()` observable (which the waiver would silently void).
    fn ignore_r_problems(&self) -> Vec<String> {
        let Some(reason) = &self.ignore_r_observables_reason else {
            return Vec::new();
        };
        let mut p = Vec::new();
        if reason.trim().is_empty() {
            p.push("ignore_r_observables_reason: empty reason".to_string());
        }
        let observable = |prefix: &str| {
            self.required_checks
                .iter()
                .filter(|rc| rc.kind == RequiredCheckKind::Observable)
                .filter(|rc| rc.prefix.starts_with(prefix))
                .count()
        };
        if observable("e(") == 0 {
            p.push(
                "ignore_r_observables_reason: only an eclass slot (one requiring e() observables) may waive its r() observables"
                    .to_string(),
            );
        }
        if observable("r(") > 0 {
            p.push(
                "ignore_r_observables_reason: the slot requires r() observables, which may never be waived"
                    .to_string(),
            );
        }
        if self
            .observable_exclusions
            .iter()
            .any(|o| o.name.starts_with("r("))
        {
            p.push(
                "ignore_r_observables_reason: conflicts with a presence-only r() exclusion"
                    .to_string(),
            );
        }
        p
    }

    /// Whether the observed value `name` is an `r()` value this slot leaves out of the parity
    /// scope ([`GauntletSlot::ignore_r_observables_reason`]).
    #[must_use]
    pub fn ignores_r_observable(&self, name: &str) -> bool {
        self.ignore_r_observables_reason.is_some() && name.starts_with("r(")
    }

    /// Whether the observed value `name` is excluded from value comparison.
    #[must_use]
    pub fn excludes_observable(&self, name: &str) -> bool {
        self.observable_exclusions.iter().any(|o| o.name == name)
    }

    /// Required-check violations: every requirement names a real `expected_outputs` entry and a
    /// note; a table / figure requirement lists only exact, safe, correctly classified
    /// `required_paths` (plus `exact_rows` for `.dta` tables), every exported in-memory graph
    /// among them; an observable requirement only an `e()` / `r()` prefix, a positive minimum and
    /// known checkpoints; every checkpoint backs at least one requirement; and an UNBLOCKED slot
    /// declares at least one expected output and realizes every one with at least one
    /// requirement (fail closed: a slot whose expected outputs are not machine-checked can
    /// never pass).
    fn required_check_problems(&self) -> Vec<String> {
        let mut p = Vec::new();
        let checkpoint_ids: BTreeSet<&str> =
            self.checkpoints.iter().map(|c| c.id.as_str()).collect();
        let exports: BTreeSet<String> = self
            .runs
            .iter()
            .enumerate()
            .flat_map(|(i, run)| {
                run.export_graphs
                    .iter()
                    .map(move |name| graph_export_path(i + 1, name))
            })
            .collect();
        let mut referenced: BTreeSet<&str> = BTreeSet::new();
        let mut required_figures: BTreeSet<&str> = BTreeSet::new();
        for (i, rc) in self.required_checks.iter().enumerate() {
            if rc.expected_output >= self.expected_outputs.len() {
                p.push(format!(
                    "required check {i}: expected_output {} out of range ({} expected outputs)",
                    rc.expected_output,
                    self.expected_outputs.len()
                ));
            }
            if rc.note.trim().is_empty() {
                p.push(format!("required check {i}: empty note"));
            }
            match rc.kind {
                RequiredCheckKind::Observable => {
                    if !(rc.prefix.starts_with("e(") || rc.prefix.starts_with("r(")) {
                        p.push(format!(
                            "required check {i}: observable prefix {:?} names no e() / r() value",
                            rc.prefix
                        ));
                    }
                    if rc.min_count == 0 {
                        p.push(format!("required check {i}: min_count 0"));
                    }
                    if !rc.required_paths.is_empty() || rc.exact_rows.is_some() {
                        p.push(format!(
                            "required check {i}: an observable requirement names no output path / row count"
                        ));
                    }
                    let mut seen = BTreeSet::new();
                    for id in &rc.checkpoints {
                        if !checkpoint_ids.contains(id.as_str()) {
                            p.push(format!("required check {i}: unknown checkpoint {id:?}"));
                        }
                        if !seen.insert(id.as_str()) {
                            p.push(format!("required check {i}: lists checkpoint {id} twice"));
                        }
                        referenced.insert(id.as_str());
                    }
                }
                RequiredCheckKind::Table | RequiredCheckKind::Figure => {
                    if !rc.prefix.is_empty() || rc.min_count != 0 || !rc.checkpoints.is_empty() {
                        p.push(format!(
                            "required check {i}: a table / figure requirement lists exact required_paths only (no prefix / min_count / checkpoints)"
                        ));
                    }
                    if rc.required_paths.is_empty() {
                        p.push(format!("required check {i}: no required_paths"));
                    }
                    let mut seen = BTreeSet::new();
                    for path in &rc.required_paths {
                        if !seen.insert(path.as_str()) {
                            p.push(format!("required check {i}: path {path:?} listed twice"));
                        }
                        if safe_rel(path).is_err() {
                            p.push(format!("required check {i}: unsafe path {path:?}"));
                        }
                        let class = classify_output(path);
                        let fits = match rc.kind {
                            RequiredCheckKind::Figure => class == OutputKind::Figure,
                            _ => matches!(class, OutputKind::Table | OutputKind::Dataset),
                        };
                        if !fits {
                            p.push(format!(
                                "required check {i}: required path {path:?} is a {class:?}, not a {:?} output",
                                rc.kind
                            ));
                        }
                        if self
                            .output_exclusions
                            .iter()
                            .any(|o| path.starts_with(o.prefix.as_str()))
                        {
                            p.push(format!(
                                "required check {i}: required path {path:?} is excluded from comparison"
                            ));
                        }
                        if rc.kind == RequiredCheckKind::Figure {
                            if path.starts_with(&format!("{GRAPH_EXPORT_DIR}/"))
                                && !exports.contains(path)
                            {
                                p.push(format!(
                                    "required check {i}: required path {path:?} names no exported in-memory graph"
                                ));
                            }
                            required_figures.insert(path.as_str());
                        }
                        if rc.exact_rows.is_some() && class != OutputKind::Dataset {
                            p.push(format!(
                                "required check {i}: exact_rows on the non-.dta path {path:?}"
                            ));
                        }
                    }
                    match rc.exact_rows {
                        Some(_) if rc.kind == RequiredCheckKind::Figure => {
                            p.push(format!("required check {i}: exact_rows on a figure"));
                        }
                        Some(0) => p.push(format!("required check {i}: exact_rows 0")),
                        _ => {}
                    }
                }
            }
        }
        for path in &exports {
            if !required_figures.contains(path.as_str()) {
                p.push(format!(
                    "exported in-memory graph {path} is never a required figure path"
                ));
            }
        }
        for ck in &self.checkpoints {
            if !referenced.contains(ck.id.as_str()) {
                p.push(format!(
                    "checkpoint {} backs no required check (every checkpoint carries a required value)",
                    ck.id
                ));
            }
        }
        if self.blocker.is_none() {
            if self.expected_outputs.is_empty() {
                p.push("unblocked slot declares no expected output".to_string());
            }
            for (i, entry) in self.expected_outputs.iter().enumerate() {
                if !self
                    .required_checks
                    .iter()
                    .any(|rc| rc.expected_output == i)
                {
                    p.push(format!(
                        "expected output {i} ({entry:?}) has no machine-checkable required check"
                    ));
                }
            }
        }
        p
    }

    /// Checkpoint violations: a valid unique id, a safe `.do` file pinned by one consistent
    /// original-bytes digest, a pinned anchor line outside every line patch of that file (one
    /// checkpoint per anchor), a reason, and only r-class statistics commands.
    fn checkpoint_problems(&self) -> Vec<String> {
        let mut p = Vec::new();
        let mut ids = BTreeSet::new();
        let mut anchors = BTreeSet::new();
        let mut file_pins: BTreeMap<&str, &str> = BTreeMap::new();
        for ck in &self.checkpoints {
            let id = &ck.id;
            if !is_checkpoint_id(id) {
                p.push(format!(
                    "checkpoint id {id:?} must be [a-z][a-z0-9_]* of at most {MAX_CHECKPOINT_ID_LEN} characters"
                ));
            }
            if !ids.insert(id.as_str()) {
                p.push(format!("checkpoint {id} declared twice"));
            }
            if safe_rel(&ck.file).is_err() || !ck.file.to_ascii_lowercase().ends_with(".do") {
                p.push(format!(
                    "checkpoint {id}: file {:?} must be a staged .do file",
                    ck.file
                ));
            }
            if !is_sha256(&ck.file_sha256) || !is_sha256(&ck.anchor_sha256) {
                p.push(format!("checkpoint {id}: bad file / anchor pin"));
            }
            if *file_pins
                .entry(ck.file.as_str())
                .or_insert(ck.file_sha256.as_str())
                != ck.file_sha256
            {
                p.push(format!(
                    "checkpoint {id}: {} is pinned to two different original digests",
                    ck.file
                ));
            }
            if ck.after_line == 0 {
                p.push(format!("checkpoint {id}: anchor line 0"));
            }
            if !anchors.insert((ck.file.as_str(), ck.after_line)) {
                p.push(format!(
                    "checkpoint {id}: a second checkpoint at {}:{}",
                    ck.file, ck.after_line
                ));
            }
            if ck.reason.trim().is_empty() {
                p.push(format!("checkpoint {id}: no reason"));
            }
            if self.patches.iter().any(|pt| {
                pt.file == ck.file && (pt.first_line..=pt.last_line).contains(&ck.after_line)
            }) {
                p.push(format!(
                    "checkpoint {id}: anchor {}:{} is inside a line patch",
                    ck.file, ck.after_line
                ));
            }
            for line in &ck.statistics {
                if !CHECKPOINT_STATISTICS_COMMANDS
                    .iter()
                    .any(|c| line.starts_with(c))
                    || line.contains(['{', '}', '\n', '\r'])
                {
                    p.push(format!(
                        "checkpoint {id}: statistics line {line:?} is not a single quietly tabstat / summarize command"
                    ));
                }
            }
        }
        p
    }
}

/// A checkpoint id (`[a-z][a-z0-9_]*`, at most [`MAX_CHECKPOINT_ID_LEN`] characters).
fn is_checkpoint_id(s: &str) -> bool {
    s.len() <= MAX_CHECKPOINT_ID_LEN
        && s.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && s.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

/// The stage-relative file the harness exports in-memory graph `name` of entrypoint `k` to.
#[must_use]
pub fn graph_export_path(k: usize, name: &str) -> String {
    format!("{GRAPH_EXPORT_DIR}/e{k}_{name}.svg")
}

/// A Stata name (`[A-Za-z_][A-Za-z0-9_]{0,31}`).
fn is_stata_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && s.len() <= 32
}

/// SHA-256 digests of third-party payload bytes: the roster's pinned deposit files / archives
/// and dependency files ([`GauntletRoster::pinned_payloads`]) and, during a run, every staged
/// input ([`PinnedPayloads::with_staged`], which also covers extracted archive members and
/// patched do-files). An engine output whose bytes match one is carried as digest-only
/// evidence ([`digest_only_marker`]) and compared by SHA-256 + byte length; its bytes are never
/// written to a reference-cache blob, and a cache entry holding such a blob is rejected.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PinnedPayloads {
    digests: BTreeSet<String>,
}

impl PinnedPayloads {
    /// A set over explicit digests (tests / callers that assemble their own pins).
    #[must_use]
    pub fn from_digests(digests: impl IntoIterator<Item = String>) -> Self {
        Self {
            digests: digests.into_iter().collect(),
        }
    }

    /// The set extended with every staged input digest.
    #[must_use]
    pub fn with_staged(mut self, tree: &StagedTree) -> Self {
        self.digests.extend(tree.values().cloned());
        self
    }

    #[must_use]
    pub fn contains(&self, sha256: &str) -> bool {
        self.digests.contains(sha256)
    }
}

/// Digest-only evidence for an output (`__gauntlet_digest_only__ <sha256> <bytes>`).
#[must_use]
pub fn digest_only_marker(sha256: &str, bytes: u64) -> Vec<u8> {
    format!("{DIGEST_ONLY_PREFIX} {sha256} {bytes}").into_bytes()
}

/// The `(sha256, bytes)` of digest-only evidence (`None` for real output bytes).
#[must_use]
pub fn parse_digest_only(bytes: &[u8]) -> Option<(String, u64)> {
    let text = std::str::from_utf8(bytes).ok()?;
    let rest = text.strip_prefix(DIGEST_ONLY_PREFIX)?.strip_prefix(' ')?;
    let (sha, len) = rest.split_once(' ')?;
    if !is_sha256(sha) {
        return None;
    }
    Some((sha.to_string(), len.parse().ok()?))
}

/// The `(sha256, bytes)` an output stands for: the recorded digest of digest-only evidence,
/// else the digest of the bytes themselves.
#[must_use]
pub fn output_digest(bytes: &[u8]) -> (String, u64) {
    parse_digest_only(bytes).unwrap_or_else(|| (sha256_hex(bytes), bytes.len() as u64))
}

fn is_sha256(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn safe_rel(rel: &str) -> std::io::Result<Vec<&str>> {
    safe_fs::components(rel)
}

fn gauntlet_err(message: impl Into<String>) -> DifferentialError {
    DifferentialError::InvalidCase(message.into())
}

// ---------------------------------------------------------------------------------------------
// Frozen anchors
// ---------------------------------------------------------------------------------------------

/// The frozen anchor directory (`$RUSTATA_GAUNTLET_FROZEN_DIR`, else
/// `$HOME/.cache/rustata-papers-11-30-frozen` if it exists).
#[must_use]
pub fn frozen_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os(ENV_GAUNTLET_FROZEN_DIR).filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    home_dir()
        .map(|home| home.join(".cache/rustata-papers-11-30-frozen"))
        .filter(|dir| dir.join("roster.json").is_file())
}

/// Verify the frozen `ivcrc` fixture bytes against [`IVCRC_FIXTURE_SHA256`].
pub fn verify_ivcrc_fixture(bytes: &[u8]) -> Result<(), String> {
    let got = sha256_hex(bytes);
    if got == IVCRC_FIXTURE_SHA256 {
        Ok(())
    } else {
        Err(format!(
            "ivcrc_canonical.do hashes to {got}, not the frozen {IVCRC_FIXTURE_SHA256}"
        ))
    }
}

// ---------------------------------------------------------------------------------------------
// Cache roots
// ---------------------------------------------------------------------------------------------

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
}

/// `$RUSTATA_GAUNTLET_CACHE`, else `$HOME/.cache/rustata-papers-11-30`.
pub fn gauntlet_cache_root() -> Result<PathBuf, DifferentialError> {
    let root = match std::env::var_os(ENV_GAUNTLET_CACHE).filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => home_dir()
            .ok_or_else(|| gauntlet_err("HOME is unset: no gauntlet cache root"))?
            .join(".cache")
            .join(GAUNTLET_CACHE_DIR),
    };
    if !root.is_absolute() || inside_workspace(&root) {
        return Err(gauntlet_err(format!(
            "{ENV_GAUNTLET_CACHE}={} must be an absolute directory outside the git workspace",
            root.display()
        )));
    }
    Ok(root)
}

/// `$RUSTATA_GAUNTLET_CENSUS_SOURCES`, else `$HOME/.cache/rustata-census-sources`.
#[must_use]
pub fn census_sources_root() -> Option<PathBuf> {
    match std::env::var_os(ENV_CENSUS_SOURCES).filter(|v| !v.is_empty()) {
        Some(dir) => Some(PathBuf::from(dir)),
        None => home_dir().map(|h| h.join(".cache/rustata-census-sources")),
    }
}

fn wave2_ado_root() -> Option<PathBuf> {
    home_dir().map(|h| h.join(".cache/rustata-wave2-ado"))
}

fn inside_workspace(path: &Path) -> bool {
    let workspace = bundles::workspace_root();
    let ws = fs::canonicalize(&workspace).unwrap_or(workspace);
    let mut probe = path.to_path_buf();
    while !probe.exists() {
        if !probe.pop() {
            return false;
        }
    }
    fs::canonicalize(&probe).is_ok_and(|p| p.starts_with(&ws))
}

// ---------------------------------------------------------------------------------------------
// Provisioning (the only network path)
// ---------------------------------------------------------------------------------------------

/// Provisioning outcome of one slot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProvisionSummary {
    pub verified: usize,
    pub downloaded: usize,
    pub dependency_files: usize,
}

fn verify_pinned_file(path: &Path, sha256: &str, bytes: u64) -> Result<(), String> {
    let meta = fs::metadata(path).map_err(|err| format!("{}: {err}", path.display()))?;
    if meta.len() != bytes {
        return Err(format!(
            "{} is {} bytes (pinned {bytes})",
            path.display(),
            meta.len()
        ));
    }
    let got = crate::report::ref_cache::file_sha256(path).map_err(|e| e.to_string())?;
    if got != sha256 {
        return Err(format!(
            "{} hashes to {got} (pinned {sha256})",
            path.display()
        ));
    }
    Ok(())
}

fn download_to(
    client: &reqwest::blocking::Client,
    url: &str,
    dest: &Path,
    sha256: &str,
    bytes: u64,
) -> Result<(), DifferentialError> {
    let mut response = client
        .get(url)
        .send()
        .map_err(|err| gauntlet_err(format!("anonymous GET {url} failed: {err}")))?;
    let status = response.status().as_u16();
    if matches!(status, 403 | 429 | 503) {
        return Err(gauntlet_err(format!(
            "GET {url} returned HTTP {status}: the repository is throttling; back off for minutes (never retry in a loop)"
        )));
    }
    if status != 200 {
        return Err(gauntlet_err(format!("GET {url} returned HTTP {status}")));
    }
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if content_type.starts_with("text/html") {
        return Err(gauntlet_err(format!(
            "GET {url} returned an HTML page (guestbook / error), not the pinned file"
        )));
    }
    let parent = dest
        .parent()
        .ok_or_else(|| gauntlet_err(format!("{} has no parent", dest.display())))?;
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".partial-")
        .tempfile_in(parent)?;
    let copied = std::io::copy(&mut (&mut response).take(bytes + 1), tmp.as_file_mut())?;
    if copied != bytes {
        return Err(gauntlet_err(format!(
            "GET {url}: {copied} bytes (pinned {bytes})"
        )));
    }
    tmp.as_file().sync_all()?;
    verify_pinned_file(tmp.path(), sha256, bytes).map_err(gauntlet_err)?;
    tmp.persist(dest)
        .map_err(|err| DifferentialError::Io(err.error))?;
    Ok(())
}

/// Provision (verify, or fetch on a miss) every pinned deposit file and dependency file the
/// slot needs into `cache_root`. Strictly serial with [`bundles::DATAVERSE_PACING`] between
/// requests; files already cached with the pinned digest are never re-fetched.
pub fn provision_slot(
    roster: &GauntletRoster,
    slot: &GauntletSlot,
    cache_root: &Path,
    pacer: &mut Pacer,
    mut progress: impl FnMut(&str),
) -> Result<ProvisionSummary, DifferentialError> {
    let mut summary = ProvisionSummary::default();
    let mut client: Option<reqwest::blocking::Client> = None;
    for d in &slot.deposit {
        let dest = cache_root.join("deposits").join(&d.cache_path);
        if verify_pinned_file(&dest, &d.sha256, d.bytes).is_ok() {
            summary.verified += 1;
            continue;
        }
        if let Some(local) = d.url.strip_prefix("local:") {
            // A frozen fixture (never tracked): copied from the frozen anchor directory and
            // verified against its pin.
            safe_rel(local).map_err(|e| gauntlet_err(e.to_string()))?;
            let dir = frozen_dir().ok_or_else(|| {
                gauntlet_err(format!(
                    "{}: frozen anchor directory not found (set {ENV_GAUNTLET_FROZEN_DIR})",
                    slot.id
                ))
            })?;
            let bytes = fs::read(dir.join(local))?;
            if bytes.len() as u64 != d.bytes || sha256_hex(&bytes) != d.sha256 {
                return Err(gauntlet_err(format!(
                    "{}: frozen fixture {local} does not match its pin {}",
                    slot.id, d.sha256
                )));
            }
            bundles::write_atomic(&dest, &bytes)?;
            summary.downloaded += 1;
            continue;
        }
        if client.is_none() {
            client = Some(bundles::provisioning_client()?);
        }
        pacer.wait();
        progress(&format!("GET {} -> deposits/{}", d.url, d.cache_path));
        download_to(
            client.as_ref().expect("client"),
            &d.url,
            &dest,
            &d.sha256,
            d.bytes,
        )?;
        summary.downloaded += 1;
    }
    for name in &slot.dependencies {
        let pkg = roster
            .package(name)
            .ok_or_else(|| gauntlet_err(format!("unknown dependency package {name}")))?;
        for f in &pkg.files {
            let dest = dependency_cache_path(cache_root, pkg, f);
            if verify_pinned_file(&dest, &f.sha256, f.bytes).is_ok() {
                summary.dependency_files += 1;
                continue;
            }
            if f.origin.starts_with("http://") || f.origin.starts_with("https://") {
                if client.is_none() {
                    client = Some(bundles::provisioning_client()?);
                }
                pacer.wait();
                progress(&format!("GET {} -> deps/{}/{}", f.origin, pkg.name, f.name));
                download_to(
                    client.as_ref().expect("client"),
                    &f.origin,
                    &dest,
                    &f.sha256,
                    f.bytes,
                )?;
            } else {
                let bytes = read_local_origin(cache_root, &f.origin)?;
                if bytes.len() as u64 != f.bytes || sha256_hex(&bytes) != f.sha256 {
                    return Err(gauntlet_err(format!(
                        "dependency {}/{}: origin {} does not match its pin",
                        pkg.name, f.name, f.origin
                    )));
                }
                bundles::write_atomic(&dest, &bytes)?;
            }
            summary.dependency_files += 1;
        }
    }
    Ok(summary)
}

fn dependency_cache_path(
    cache_root: &Path,
    pkg: &DependencyPackage,
    f: &DependencyFile,
) -> PathBuf {
    cache_root.join("deps").join(&pkg.name).join(&f.name)
}

fn read_local_origin(cache_root: &Path, origin: &str) -> Result<Vec<u8>, DifferentialError> {
    let (root, rel) = if let Some(rel) = origin.strip_prefix("census:") {
        (
            census_sources_root().ok_or_else(|| gauntlet_err("no census-sources root"))?,
            rel.to_string(),
        )
    } else if let Some(rel) = origin.strip_prefix("wave2:") {
        (
            wave2_ado_root().ok_or_else(|| gauntlet_err("no wave2-ado root"))?,
            rel.to_string(),
        )
    } else if let Some(spec) = origin.strip_prefix("deposit:") {
        // `deposit:<archive cache_path>::<member>` (a ZIP member) or `deposit:<cache_path>` (a
        // provisioned per-file deposit artifact).
        let Some((archive, member)) = spec.split_once("::") else {
            safe_rel(spec).map_err(|e| gauntlet_err(e.to_string()))?;
            return Ok(fs::read(cache_root.join("deposits").join(spec))?);
        };
        safe_rel(archive).map_err(|e| gauntlet_err(e.to_string()))?;
        return read_zip_member(&cache_root.join("deposits").join(archive), member);
    } else if let Some(spec) = origin.strip_prefix("github:") {
        // `github:<cache_path of a repo ZIP>::<member>`.
        let (archive, member) = spec
            .split_once("::")
            .ok_or_else(|| gauntlet_err(format!("malformed github origin {origin}")))?;
        return read_zip_member(&cache_root.join("deposits").join(archive), member);
    } else {
        return Err(gauntlet_err(format!(
            "unsupported dependency origin {origin}"
        )));
    };
    safe_rel(&rel).map_err(|e| gauntlet_err(e.to_string()))?;
    Ok(fs::read(root.join(rel))?)
}

fn read_zip_member(archive: &Path, member: &str) -> Result<Vec<u8>, DifferentialError> {
    let file = fs::File::open(archive)?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|err| gauntlet_err(format!("{}: invalid ZIP: {err}", archive.display())))?;
    let mut entry = zip
        .by_name(member)
        .map_err(|err| gauntlet_err(format!("{}: no member {member}: {err}", archive.display())))?;
    let mut bytes = Vec::new();
    entry.read_to_end(&mut bytes)?;
    Ok(bytes)
}

// ---------------------------------------------------------------------------------------------
// Staging
// ---------------------------------------------------------------------------------------------

/// The staged input tree of one slot: stage-relative path -> SHA-256 (after patching).
pub type StagedTree = BTreeMap<String, String>;

fn is_never_captured(rel: &str) -> bool {
    let lower = rel.to_ascii_lowercase();
    NEVER_CAPTURED_SUFFIXES.iter().any(|s| lower.ends_with(s))
}

/// Whether `head` (a file's first bytes) opens a raw Stata log written by `log using` under
/// any extension: an SMCL log (`{smcl}`) or a text log (a dashed rule, then the `name:` /
/// `log:` / `log type:` header). Such files are never captured, compared or persisted.
pub fn is_stata_log_head(head: &[u8]) -> bool {
    let text = String::from_utf8_lossy(head);
    let trimmed = text.trim_start();
    if trimmed.starts_with("{smcl}") {
        return true;
    }
    let mut lines = trimmed.lines();
    let rule = lines.next().unwrap_or("").trim();
    rule.len() >= 20
        && rule.bytes().all(|b| b == b'-')
        && lines
            .next()
            .is_some_and(|l| l.trim_start().starts_with("name:"))
        && text.contains("log type:")
}

fn is_stata_log_file(path: &Path) -> std::io::Result<bool> {
    let mut head = Vec::with_capacity(512);
    fs::File::open(path)?.take(512).read_to_end(&mut head)?;
    Ok(is_stata_log_head(&head))
}

fn write_stage_file(stage: &Path, rel: &str, bytes: &[u8]) -> Result<(), DifferentialError> {
    safe_rel(rel).map_err(|e| gauntlet_err(e.to_string()))?;
    let dest = stage.join(rel);
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&dest, bytes)?;
    Ok(())
}

/// Extract the selected members of a ZIP into the stage. Raw Stata logs are skipped by name
/// (their bytes are never read). Returns the extracted stage-relative paths.
fn extract_zip(
    archive: &Path,
    extract: &ArchiveExtract,
    stage: &Path,
) -> Result<Vec<String>, DifferentialError> {
    let file = fs::File::open(archive)?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|err| gauntlet_err(format!("{}: invalid ZIP: {err}", archive.display())))?;
    let mut out = Vec::new();
    for index in 0..zip.len() {
        let mut entry = zip
            .by_index(index)
            .map_err(|err| gauntlet_err(format!("ZIP entry #{index}: {err}")))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .map_err(|err| gauntlet_err(format!("ZIP entry #{index} name: {err}")))?
            .replace('\\', "/");
        if name.starts_with("__MACOSX/")
            || name.rsplit('/').next().is_some_and(|b| b == ".DS_Store")
        {
            continue;
        }
        let Some(rel) = name.strip_prefix(extract.strip_prefix.as_str()) else {
            continue;
        };
        if !extract.include_prefixes.is_empty()
            && !extract
                .include_prefixes
                .iter()
                .any(|p| rel.starts_with(p.as_str()))
        {
            continue;
        }
        if extract
            .exclude_prefixes
            .iter()
            .any(|p| rel.starts_with(p.as_str()) || name.starts_with(p.as_str()))
        {
            continue;
        }
        if is_never_captured(rel) {
            continue;
        }
        let staged = if extract.into.is_empty() {
            rel.to_string()
        } else {
            format!("{}/{rel}", extract.into)
        };
        if safe_rel(&staged).is_err() {
            return Err(gauntlet_err(format!(
                "{}: unsafe member path {name:?}",
                archive.display()
            )));
        }
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes)?;
        write_stage_file(stage, &staged, &bytes)?;
        out.push(staged);
    }
    Ok(out)
}

/// Split text into lines keeping the original terminator style.
fn split_lines(text: &str) -> (Vec<&str>, &'static str, bool) {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let trailing = text.ends_with('\n');
    let body = text.strip_suffix('\n').unwrap_or(text);
    let body = body.strip_suffix('\r').unwrap_or(body);
    let lines = if text.is_empty() {
        Vec::new()
    } else {
        body.split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l))
            .collect()
    };
    (lines, eol, trailing)
}

/// SHA-256 of `lines` joined with `\n` (the [`LinePatch::original_sha256`] convention).
#[must_use]
pub fn lines_sha256(lines: &[&str]) -> String {
    sha256_hex(lines.join("\n").as_bytes())
}

/// Apply the patches of ONE file to its bytes. Every patch must match its pinned original
/// lines exactly (fail closed on drift); `{STAGE}` expands to `stage_root`.
pub fn apply_patches(
    bytes: &[u8],
    patches: &[&LinePatch],
    stage_root: &str,
) -> Result<Vec<u8>, String> {
    apply_file_edits(bytes, patches, &[], stage_root)
}

/// Whether original line `line` (1-based) of a do-file executes under `#delimit ;` (a
/// checkpoint inserted there would be parsed as part of the next `;`-terminated command).
fn semicolon_delimited_at(lines: &[&str], line: usize) -> bool {
    let mut semicolon = false;
    for l in &lines[..line.min(lines.len())] {
        let t = l.trim_start();
        let word_end = t
            .find(|c: char| c.is_whitespace() || c == ';')
            .unwrap_or(t.len());
        let word = &t[..word_end];
        if word.len() >= 2 && "#delimit".starts_with(word) {
            let rest = t[word_end..].trim_start();
            if rest.starts_with(';') {
                semicolon = true;
            } else if rest.to_ascii_lowercase().starts_with("cr") {
                semicolon = false;
            }
        }
    }
    semicolon
}

/// Apply the line patches AND insert the observation checkpoints of ONE file. Every patch must
/// match its pinned original lines and every checkpoint its pinned original file digest and
/// anchor line exactly (fail closed on drift); a checkpoint never lands inside a patched
/// range, after a `///` continuation line, or under `#delimit ;`. Insertions never shift the
/// original line numbers the pins refer to. `{STAGE}` expands to `stage_root`.
pub fn apply_file_edits(
    bytes: &[u8],
    patches: &[&LinePatch],
    checkpoints: &[&ObservationCheckpoint],
    stage_root: &str,
) -> Result<Vec<u8>, String> {
    // Do-files may be Latin-1: patch on a lossless byte -> char mapping.
    let text: String = match std::str::from_utf8(bytes) {
        Ok(t) => t.to_string(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    };
    let utf8 = std::str::from_utf8(bytes).is_ok();
    let (lines, eol, trailing) = split_lines(&text);
    let file_digest = sha256_hex(bytes);
    for ck in checkpoints {
        if ck.file_sha256 != file_digest {
            return Err(format!(
                "checkpoint {} ({}): original file hashes to {file_digest}, pinned {} (source drift)",
                ck.id, ck.file, ck.file_sha256
            ));
        }
    }
    // One output segment per ORIGINAL line, so every pin keeps its original line number.
    let mut segments: Vec<Vec<String>> = lines.iter().map(|l| vec![(*l).to_string()]).collect();
    let mut patched = vec![false; lines.len()];
    let mut sorted: Vec<&&LinePatch> = patches.iter().collect();
    sorted.sort_by_key(|p| p.first_line);
    let mut next = 1usize;
    for patch in sorted {
        if patch.first_line < next || patch.last_line > lines.len() {
            return Err(format!(
                "patch {}:{}-{} is out of range ({} lines) or overlaps",
                patch.file,
                patch.first_line,
                patch.last_line,
                lines.len()
            ));
        }
        let original = &lines[patch.first_line - 1..patch.last_line];
        let got = lines_sha256(original);
        if got != patch.original_sha256 {
            return Err(format!(
                "patch {}:{}-{}: original lines hash to {got}, pinned {} (source drift)",
                patch.file, patch.first_line, patch.last_line, patch.original_sha256
            ));
        }
        let mut out: Vec<String> = Vec::new();
        match &patch.action {
            PatchAction::Replace { lines } => {
                out.extend(lines.iter().map(|l| l.replace("{STAGE}", stage_root)));
            }
            PatchAction::Substitute { find, replace } => {
                if find.is_empty() {
                    return Err(format!("patch {}: empty substitution", patch.file));
                }
                let replace = replace.replace("{STAGE}", stage_root);
                for (offset, line) in original.iter().enumerate() {
                    if !line.contains(find.as_str()) {
                        return Err(format!(
                            "patch {}:{}: line lacks {find:?}",
                            patch.file,
                            patch.first_line + offset
                        ));
                    }
                    out.push(line.replace(find.as_str(), &replace));
                }
            }
            PatchAction::Elide => {
                for offset in 0..original.len() {
                    out.push(format!(
                        "* [rustata gauntlet AIE-106 {:?}] line {} elided",
                        patch.kind,
                        patch.first_line + offset
                    ));
                }
            }
        }
        for i in patch.first_line - 1..patch.last_line {
            segments[i].clear();
            patched[i] = true;
        }
        segments[patch.first_line - 1] = out;
        next = patch.last_line + 1;
    }
    let mut anchors = BTreeSet::new();
    for ck in checkpoints {
        let at = ck.after_line;
        if at == 0 || at > lines.len() {
            return Err(format!(
                "checkpoint {} anchor {}:{at} is out of range ({} lines)",
                ck.id,
                ck.file,
                lines.len()
            ));
        }
        if patched[at - 1] {
            return Err(format!(
                "checkpoint {} anchor {}:{at} is inside a line patch",
                ck.id, ck.file
            ));
        }
        if !anchors.insert(at) {
            return Err(format!(
                "two checkpoints at {}:{at} (insertion order would be ambiguous)",
                ck.file
            ));
        }
        let anchor = lines[at - 1];
        let got = lines_sha256(&[anchor]);
        if got != ck.anchor_sha256 {
            return Err(format!(
                "checkpoint {} anchor {}:{at} hashes to {got}, pinned {} (source drift)",
                ck.id, ck.file, ck.anchor_sha256
            ));
        }
        if anchor.trim_end().ends_with("///") {
            return Err(format!(
                "checkpoint {} anchor {}:{at} continues on the next line (///)",
                ck.id, ck.file
            ));
        }
        if semicolon_delimited_at(&lines, at) {
            return Err(format!(
                "checkpoint {} anchor {}:{at} is under #delimit ;",
                ck.id, ck.file
            ));
        }
        segments[at - 1].extend(checkpoint_block(ck));
    }
    let out: Vec<String> = segments.into_iter().flatten().collect();
    let mut joined = out.join(eol);
    if trailing {
        joined.push_str(eol);
    }
    if utf8 {
        Ok(joined.into_bytes())
    } else {
        // Re-encode through the same byte mapping (replacement text is ASCII by contract).
        joined
            .chars()
            .map(|c| u8::try_from(u32::from(c)).map_err(|_| "non-Latin-1 replacement".to_string()))
            .collect()
    }
}

/// Stage the slot's tree into `stage` (deposit files, extracted archives, patches,
/// dependencies under `.home/ado/plus`, the harness). Returns the staged tree digests (inputs
/// only; the harness is keyed separately).
pub fn stage_slot(
    roster: &GauntletRoster,
    slot: &GauntletSlot,
    cache_root: &Path,
    stage: &Path,
) -> Result<StagedTree, DifferentialError> {
    let mut staged: Vec<String> = Vec::new();
    for d in &slot.deposit {
        let src = cache_root.join("deposits").join(&d.cache_path);
        verify_pinned_file(&src, &d.sha256, d.bytes).map_err(gauntlet_err)?;
        match (&d.stage_path, &d.extract) {
            (Some(rel), None) => {
                if is_never_captured(rel) {
                    continue;
                }
                safe_rel(rel).map_err(|e| gauntlet_err(e.to_string()))?;
                let dest = stage.join(rel);
                if let Some(parent) = dest.parent() {
                    fs::create_dir_all(parent)?;
                }
                fs::copy(&src, &dest)?;
                staged.push(rel.clone());
            }
            (None, Some(x)) => staged.extend(extract_zip(&src, x, stage)?),
            _ => return Err(gauntlet_err(format!("{}: bad deposit entry", d.cache_path))),
        }
    }
    let stage_root = STAGE_ROOT_GLOBAL;
    type FileEdits<'a> = (Vec<&'a LinePatch>, Vec<&'a ObservationCheckpoint>);
    let mut by_file: BTreeMap<&str, FileEdits<'_>> = BTreeMap::new();
    for patch in &slot.patches {
        by_file
            .entry(patch.file.as_str())
            .or_default()
            .0
            .push(patch);
    }
    for ck in &slot.checkpoints {
        by_file.entry(ck.file.as_str()).or_default().1.push(ck);
    }
    for (file, (patches, checkpoints)) in by_file {
        safe_rel(file).map_err(|e| gauntlet_err(format!("{}: {file}: {e}", slot.id)))?;
        let path = stage.join(file);
        let bytes = fs::read(&path).map_err(|err| {
            gauntlet_err(format!(
                "{}: patched / checkpointed file {file} is not staged: {err}",
                slot.id
            ))
        })?;
        let patched = apply_file_edits(&bytes, &patches, &checkpoints, stage_root)
            .map_err(|m| gauntlet_err(format!("{}: {m}", slot.id)))?;
        fs::write(&path, patched)?;
    }
    for name in &slot.dependencies {
        let pkg = roster
            .package(name)
            .ok_or_else(|| gauntlet_err(format!("unknown dependency {name}")))?;
        for f in &pkg.files {
            let src = dependency_cache_path(cache_root, pkg, f);
            verify_pinned_file(&src, &f.sha256, f.bytes).map_err(gauntlet_err)?;
            let letter = plus_letter(&f.name);
            let rel = format!("{STAGE_HOME_DIR}/ado/plus/{letter}/{}", f.name);
            let dest = stage.join(&rel);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&src, &dest)?;
        }
    }
    let mut tree = StagedTree::new();
    for rel in staged {
        let sha = crate::report::ref_cache::file_sha256(&stage.join(&rel))?;
        tree.insert(rel, sha);
    }
    for name in &slot.dependencies {
        if let Some(pkg) = roster.package(name) {
            for f in &pkg.files {
                tree.insert(
                    format!(
                        "{STAGE_HOME_DIR}/ado/plus/{}/{}",
                        plus_letter(&f.name),
                        f.name
                    ),
                    f.sha256.clone(),
                );
            }
        }
    }
    Ok(tree)
}

/// Stata's PLUS letter directory for `file` (`_` for a non-letter first character).
#[must_use]
pub fn plus_letter(file: &str) -> char {
    file.chars()
        .next()
        .filter(char::is_ascii_alphabetic)
        .map_or('_', |c| c.to_ascii_lowercase())
}

// ---------------------------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------------------------

fn stata_path(root_local: &str, rel: &str) -> String {
    if rel.is_empty() {
        format!("`{root_local}'")
    } else {
        format!("`{root_local}'/{rel}")
    }
}

/// The generated harness for `slot`: runs every entrypoint under `capture noisily do` from its
/// working directory, records each `_rc`, dumps the terminal `r()` / `e()` observables
/// IMMEDIATELY after each entrypoint (before any harness command could replace `r()`),
/// exports the entrypoint's declared in-memory graphs, and writes the completion marker.
/// Deterministic (keys the reference cache).
#[must_use]
pub fn harness_script(slot: &GauntletSlot) -> String {
    harness_script_with_sortseed(slot, None)
}

/// Harness script with an optional leading `set sortseed <seed>` (used only for the secondary
/// Stata reference capture when a slot declares [`GauntletSlot::sortseed_invariance`]).
pub fn harness_script_with_sortseed(slot: &GauntletSlot, sortseed: Option<u32>) -> String {
    let mut s = String::new();
    let _ = writeln!(
        s,
        "* Rustata Papers 11-30 gauntlet harness, slot {} (generated; AIE-106).",
        slot.id
    );
    s.push_str("set more off\n");
    if let Some(seed) = sortseed {
        let _ = writeln!(s, "set sortseed {seed}");
    }
    s.push_str("local __g_root `\"`c(pwd)'\"'\n");
    s.push_str("global RUSTATA_STAGE_ROOT `\"`c(pwd)'\"'\n");
    for (i, run) in slot.runs.iter().enumerate() {
        let k = i + 1;
        let _ = writeln!(s, "* entrypoint {k}: {}", run.frozen_entrypoint);
        let _ = writeln!(s, "cd `\"`__g_root'\"'");
        for line in &run.preamble {
            let _ = writeln!(s, "{}", line.replace("{STAGE}", "`__g_root'"));
        }
        let _ = writeln!(s, "cd `\"{}\"'", stata_path("__g_root", &run.cwd));
        let _ = writeln!(
            s,
            "capture noisily do `\"{}\"'",
            stata_path("__g_root", &run.do_file)
        );
        let _ = writeln!(s, "local __g_rc{k} = _rc");
        s.push_str(&observe_block(k));
        s.push_str("capture log close _all\n");
        s.push_str("capture file close _all\n");
        let _ = writeln!(s, "cd `\"`__g_root'\"'");
        if !run.export_graphs.is_empty() {
            let _ = writeln!(s, "capture mkdir `\"`__g_root'/{GRAPH_EXPORT_DIR}\"'");
            for name in &run.export_graphs {
                // stata-se 19.5 batch exports only the CURRENT graph: `graph export, name()` of
                // another in-memory graph is r(693) until `graph display` makes it current
                // (black-box verified).
                let _ = writeln!(s, "capture noisily graph display {name}");
                let _ = writeln!(
                    s,
                    "capture noisily graph export `\"`__g_root'/{GRAPH_EXPORT_DIR}/e{k}_{name}.svg\"', name({name}) replace"
                );
            }
        }
        let _ = writeln!(
            s,
            "file open __g_fh using `\"`__g_root'/{RC_FILE_PREFIX}{k}.txt\"', write replace"
        );
        let _ = writeln!(s, "file write __g_fh \"`__g_rc{k}'\" _n");
        s.push_str("file close __g_fh\n");
    }
    let _ = writeln!(
        s,
        "file open __g_fh using `\"`__g_root'/{DONE_FILE}\"', write replace"
    );
    s.push_str("file write __g_fh \"done\" _n\n");
    s.push_str("file close __g_fh\n");
    s
}

/// The terminal-observable dump after entrypoint `k` (`__gauntlet_obs_<k>.txt`), one
/// `<name> <value>` line each between [`OBS_BEGIN`] and [`OBS_END`]:
///
/// - `r(<scalar>)` for every `r()` scalar, names sorted (read FIRST: nothing before it in the
///   harness can replace `r()`), then `r(<matrix>)[i,j]` for every `r()` matrix, names sorted,
///   at most [`MAX_OBSERVED_MATRIX_CELLS`] cells each (row-major prefix);
/// - `e(cmd) [<cmd>]`, `e(N)`, `e(<scalar>)` for every other `e()` scalar (sorted), then every
///   `e()` matrix (sorted): `e(b)[1,j]` in full, the `e(V)[j,j]` diagonal (at most
///   [`MAX_OBSERVED_V_DIAG`]), any other matrix capped like an `r()` matrix.
///
/// Numbers are `%24.16e` (a missing value is `.`). [`OBS_END`] is the last statement of the
/// captured block, so an aborted dump never validates ([`parse_observation`]).
fn observe_block(k: usize) -> String {
    let mut s = format!(
        "file open __g_fh using `\"`__g_root'/{OBS_FILE_PREFIX}{k}.txt\"', write replace\n\
         file write __g_fh \"{OBS_BEGIN}\" _n\n\
         capture noisily {{\n"
    );
    s.push_str(&dump_lines("__g_fh", CheckpointResults::RAndE));
    s.push_str("}\nfile close __g_fh\ncapture matrix drop __g_m\n");
    s
}

/// `r()` part of an observation dump (every scalar, then every matrix, names sorted).
const DUMP_R: &str = r#"    local __g_rs : r(scalars)
    local __g_rs : list sort __g_rs
    local __g_rm : r(matrices)
    local __g_rm : list sort __g_rm
    foreach __g_n of local __g_rs {
        file write @H@ "r(`__g_n') " %24.16e (r(`__g_n')) _n
    }
    foreach __g_n of local __g_rm {
        matrix __g_m = r(`__g_n')
        local __g_c = min(colsof(__g_m), @MAXC@)
        local __g_r = min(rowsof(__g_m), max(1, floor(@MAXC@ / colsof(__g_m))))
        forvalues __g_i = 1/`__g_r' {
            forvalues __g_j = 1/`__g_c' {
                file write @H@ "r(`__g_n')[`__g_i',`__g_j'] " %24.16e (__g_m[`__g_i',`__g_j']) _n
            }
        }
    }
"#;

/// The `e(cmd)` / `e(N)` lines every observation dump carries.
const DUMP_E_HEAD: &str = r#"    file write @H@ `"e(cmd) [`e(cmd)']"' _n
    file write @H@ "e(N) " %24.16e (e(N)) _n
"#;

/// `e()` part of an observation dump (every other scalar, then every matrix, names sorted).
const DUMP_E: &str = r#"    local __g_es : e(scalars)
    local __g_es : list sort __g_es
    foreach __g_n of local __g_es {
        if "`__g_n'" != "N" {
            file write @H@ "e(`__g_n') " %24.16e (e(`__g_n')) _n
        }
    }
    local __g_em : e(matrices)
    local __g_em : list sort __g_em
    foreach __g_n of local __g_em {
        matrix __g_m = e(`__g_n')
        if "`__g_n'" == "b" {
            local __g_c = colsof(__g_m)
            forvalues __g_j = 1/`__g_c' {
                file write @H@ "e(b)[1,`__g_j'] " %24.16e (__g_m[1,`__g_j']) _n
            }
        }
        else if "`__g_n'" == "V" {
            local __g_r = min(rowsof(__g_m), @MAXV@)
            forvalues __g_i = 1/`__g_r' {
                file write @H@ "e(V)[`__g_i',`__g_i'] " %24.16e (__g_m[`__g_i',`__g_i']) _n
            }
        }
        else {
            local __g_c = min(colsof(__g_m), @MAXC@)
            local __g_r = min(rowsof(__g_m), max(1, floor(@MAXC@ / colsof(__g_m))))
            forvalues __g_i = 1/`__g_r' {
                forvalues __g_j = 1/`__g_c' {
                    file write @H@ "e(`__g_n')[`__g_i',`__g_j'] " %24.16e (__g_m[`__g_i',`__g_j']) _n
                }
            }
        }
    }
"#;

/// The body of a captured observation dump writing to file handle `handle`: the `r()` part
/// (read FIRST), the `e(cmd)` / `e(N)` lines, the `e()` part, and the [`OBS_END`] marker as the
/// last statement (so an aborted dump never validates).
fn dump_lines(handle: &str, results: CheckpointResults) -> String {
    let mut s = String::new();
    if results.has_r() {
        s.push_str(DUMP_R);
    }
    s.push_str(DUMP_E_HEAD);
    if results.has_e() {
        s.push_str(DUMP_E);
    }
    let _ = writeln!(s, "    file write @H@ \"{OBS_END}\" _n");
    s.replace("@H@", handle)
        .replace("@MAXC@", &MAX_OBSERVED_MATRIX_CELLS.to_string())
        .replace("@MAXV@", &MAX_OBSERVED_V_DIAG.to_string())
}

/// The Rustata-authored lines a checkpoint inserts after its anchor (see
/// [`ObservationCheckpoint`]): `_rc` saved, `r()` put on hold and restored as a copy, the
/// statistics run, the dump written to `${RUSTATA_STAGE_ROOT}/__gauntlet_chk_<id>.txt`
/// (or [`CHECKPOINT_REPEATED`] on any later execution), then the script's exact `r()` and
/// `_rc` re-established. `e()` is only read.
#[must_use]
pub fn checkpoint_block(ck: &ObservationCheckpoint) -> Vec<String> {
    let file = format!("`\"${{RUSTATA_STAGE_ROOT}}/{}\"'", checkpoint_file(&ck.id));
    let global = format!("{CHECKPOINT_GLOBAL_PREFIX}{}", ck.id);
    let mut s = String::new();
    let _ = writeln!(
        s,
        "* [rustata gauntlet AIE-106 ObservationCheckpoint {}] begin: harness-inserted; r(), e() and _rc are preserved",
        ck.id
    );
    s.push_str("local __g_ckrc = _rc\n");
    s.push_str("_return hold __g_ckr\n");
    s.push_str("_return restore __g_ckr, hold\n");
    let _ = writeln!(s, "if \"${{{global}}}\" != \"\" {{");
    let _ = writeln!(s, "    file open __g_ck using {file}, write replace");
    let _ = writeln!(s, "    file write __g_ck \"{CHECKPOINT_REPEATED}\" _n");
    s.push_str("    file close __g_ck\n}\nelse {\n");
    let _ = writeln!(s, "    global {global} 1");
    let _ = writeln!(s, "    file open __g_ck using {file}, write replace");
    let _ = writeln!(s, "    file write __g_ck \"{OBS_BEGIN}\" _n");
    s.push_str("    capture noisily {\n");
    for line in &ck.statistics {
        let _ = writeln!(s, "    {line}");
    }
    for line in dump_lines("__g_ck", ck.results).lines() {
        let _ = writeln!(s, "    {line}");
    }
    s.push_str("    }\n    file close __g_ck\n    capture matrix drop __g_m\n}\n");
    s.push_str("_return restore __g_ckr\n");
    s.push_str("capture error `__g_ckrc'\n");
    let _ = writeln!(
        s,
        "* [rustata gauntlet AIE-106 ObservationCheckpoint {}] end",
        ck.id
    );
    s.lines().map(str::to_string).collect()
}

/// One parsed observation line.
#[derive(Debug, Clone, PartialEq)]
pub struct ObservedValue {
    /// `r(p)`, `e(b)[1,3]`, `e(cmd)`, ...
    pub name: String,
    /// The written value (`%24.16e` number, `.`, or `[<cmd>]`).
    pub raw: String,
    /// The finite numeric value (`None` for missing / text).
    pub number: Option<f64>,
}

/// Parse and validate an observation dump: UTF-8, [`OBS_BEGIN`] first, [`OBS_END`] last
/// (proving the dump completed), and `<name> <value>` on every line between (the `e(cmd)` and
/// `e(N)` lines are always present). Anything else (an absent, empty, truncated or foreign
/// dump) is an error: such an observation is never cached, loaded or treated as compared.
pub fn parse_observation(bytes: &[u8]) -> Result<Vec<ObservedValue>, String> {
    if bytes.is_empty() {
        return Err("empty observation dump".to_string());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "observation is not UTF-8".to_string())?;
    let lines: Vec<&str> = text
        .lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.trim().is_empty())
        .collect();
    if lines.first().map(|l| l.trim()) != Some(OBS_BEGIN) {
        return Err(format!("observation does not open with {OBS_BEGIN}"));
    }
    if lines.len() < 2 || lines.last().map(|l| l.trim()) != Some(OBS_END) {
        return Err(format!(
            "observation does not close with {OBS_END} (the dump aborted or was truncated)"
        ));
    }
    let mut values = Vec::with_capacity(lines.len() - 2);
    for (i, line) in lines[1..lines.len() - 1].iter().enumerate() {
        let mut tokens = line.split_whitespace();
        let name = tokens.next().unwrap_or_default();
        let rest: Vec<&str> = tokens.collect();
        if rest.is_empty() {
            return Err(format!(
                "observation line {} is not `<name> <value>`",
                i + 2
            ));
        }
        let raw = rest.join(" ");
        if !(name.starts_with("e(") || name.starts_with("r(")) {
            return Err(format!(
                "observation line {} names no e() / r() value",
                i + 2
            ));
        }
        let number = raw.parse::<f64>().ok().filter(|v| v.is_finite());
        values.push(ObservedValue {
            name: name.to_string(),
            raw,
            number,
        });
    }
    for required in ["e(cmd)", "e(N)"] {
        if !values.iter().any(|v| v.name == required) {
            return Err(format!("observation lacks its {required} line"));
        }
    }
    Ok(values)
}

/// How many observed values are finite numbers whose name starts with `prefix`.
#[must_use]
pub fn numeric_observables(values: &[ObservedValue], prefix: &str) -> usize {
    values
        .iter()
        .filter(|v| v.number.is_some() && v.name.starts_with(prefix))
        .count()
}

// ---------------------------------------------------------------------------------------------
// Running one engine
// ---------------------------------------------------------------------------------------------

/// Which engine a run used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GauntletEngine {
    StataSe,
    Rustata,
}

impl GauntletEngine {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::StataSe => "stata-se",
            Self::Rustata => "rustata",
        }
    }
}

/// One produced output file (raw bytes held in memory for comparison, never serialized).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputRecord {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
}

/// One engine run of a slot.
#[derive(Debug, Clone, Default)]
pub struct EngineCapture {
    pub completed: bool,
    pub timed_out: bool,
    /// `_rc` of each entrypoint (`None` = never reached / marker missing).
    pub entry_rcs: Vec<Option<i32>>,
    pub wall_secs: f64,
    pub error: Option<String>,
    /// Produced (new or rewritten) outputs, stage-path-normalized for text; digest-only
    /// evidence ([`digest_only_marker`]) for a pinned payload copy or an undecodably large one.
    pub outputs: BTreeMap<String, Vec<u8>>,
    /// Terminal observation dumps (`__gauntlet_obs_<k>.txt`), keyed by entrypoint `1..=runs`.
    pub observables: BTreeMap<usize, Vec<u8>>,
    /// Checkpoint observation dumps (`__gauntlet_chk_<id>.txt`), keyed by checkpoint id.
    pub checkpoints: BTreeMap<String, Vec<u8>>,
    /// Secondary Stata reference observation dumps under `sortseed_invariance.alternate_sortseed`.
    pub alt_observables: BTreeMap<usize, Vec<u8>>,
    /// Secondary Stata reference checkpoint dumps under `sortseed_invariance.alternate_sortseed`.
    pub alt_checkpoints: BTreeMap<String, Vec<u8>>,
    /// Rustata console tail (diagnostics; never stata-se output).
    pub diagnostic_tail: Option<String>,
    /// Full Rustata console capture (diagnostics only; never persisted for stata-se).
    pub diagnostic_full: Option<Vec<u8>>,
}

impl EngineCapture {
    #[must_use]
    pub fn all_ok(&self, runs: usize) -> bool {
        self.completed
            && !self.timed_out
            && self.error.is_none()
            && self.entry_rcs.len() == runs
            && self.entry_rcs.iter().all(|rc| *rc == Some(0))
    }
}

/// Binaries the gauntlet runs.
#[derive(Debug, Clone)]
pub struct GauntletBinaries {
    pub stata_se: PathBuf,
    pub rustata_release: PathBuf,
}

const INTERNAL_DIRS: [&str; 3] = [STAGE_HOME_DIR, STAGE_STATATMP_DIR, STAGE_STATE_DIR];

fn is_internal(rel: &str) -> bool {
    let first = rel.split('/').next().unwrap_or("");
    INTERNAL_DIRS.contains(&first)
        || rel == HARNESS_DO
        || rel == DONE_FILE
        || rel.starts_with(RC_FILE_PREFIX)
        || rel.starts_with(OBS_FILE_PREFIX)
        || rel.starts_with("__gauntlet_")
        || is_never_captured(rel)
        // Stata batch writes `<harness>.log`; editor / OS droppings.
        || rel.ends_with(".DS_Store")
}

fn walk_files(root: &Path, rel: &str, out: &mut Vec<String>) -> std::io::Result<()> {
    let dir = if rel.is_empty() {
        root.to_path_buf()
    } else {
        root.join(rel)
    };
    for entry in fs::read_dir(&dir)? {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let child = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        let ft = entry.file_type()?;
        if ft.is_dir() {
            if rel.is_empty() && INTERNAL_DIRS.contains(&child.as_str()) {
                continue;
            }
            walk_files(root, &child, out)?;
        } else if ft.is_file() {
            out.push(child);
        }
    }
    Ok(())
}

/// The stage-relative files produced or rewritten by the run (excluding harness internals and
/// raw Stata logs, which are never read).
fn collect_outputs(stage: &Path, inputs: &StagedTree) -> Result<Vec<String>, DifferentialError> {
    let mut files = Vec::new();
    walk_files(stage, "", &mut files)?;
    let mut out = Vec::new();
    for rel in files {
        if is_internal(&rel) || is_stata_log_file(&stage.join(&rel))? {
            continue;
        }
        match inputs.get(&rel) {
            Some(sha) => {
                let now = crate::report::ref_cache::file_sha256(&stage.join(&rel))?;
                if &now != sha {
                    out.push(rel);
                }
            }
            None => out.push(rel),
        }
    }
    out.sort();
    Ok(out)
}

fn parse_rc_marker(bytes: &[u8]) -> Option<i32> {
    String::from_utf8_lossy(bytes).trim().parse().ok()
}

fn tail_text(bytes: &[u8], lines: usize, chars: usize) -> String {
    let text = String::from_utf8_lossy(bytes);
    let all: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let tail = all[all.len().saturating_sub(lines)..].join("\n");
    let skip = tail.chars().count().saturating_sub(chars);
    tail.chars().skip(skip).collect()
}

/// Run one engine on a freshly staged copy of `slot`.
pub fn run_engine(
    engine: GauntletEngine,
    roster: &GauntletRoster,
    slot: &GauntletSlot,
    cache_root: &Path,
    binaries: &GauntletBinaries,
) -> (EngineCapture, Option<StagedTree>) {
    run_engine_with_sortseed(engine, roster, slot, cache_root, binaries, None)
}

fn run_engine_with_sortseed(
    engine: GauntletEngine,
    roster: &GauntletRoster,
    slot: &GauntletSlot,
    cache_root: &Path,
    binaries: &GauntletBinaries,
    sortseed: Option<u32>,
) -> (EngineCapture, Option<StagedTree>) {
    let mut capture = EngineCapture::default();
    let fail = |capture: &mut EngineCapture, message: String| {
        capture.error = Some(message);
    };
    let label = engine.label();
    let sandbox = match Sandbox::resolve(label, true) {
        Ok(s) => s,
        Err(err) => {
            fail(&mut capture, format!("sandbox: {err}"));
            return (capture, None);
        }
    };
    let stage = match Stage::new() {
        Ok(s) => s,
        Err(err) => {
            fail(&mut capture, format!("stage: {err}"));
            return (capture, None);
        }
    };
    let tree = match stage_slot(roster, slot, cache_root, stage.path()) {
        Ok(tree) => tree,
        Err(err) => {
            fail(&mut capture, format!("staging failed: {err}"));
            return (capture, None);
        }
    };
    let harness = harness_script_with_sortseed(slot, sortseed);
    if let Err(err) = fs::write(stage.path().join(HARNESS_DO), harness.as_bytes()) {
        fail(&mut capture, format!("cannot write harness: {err}"));
        return (capture, Some(tree));
    }
    for dir in ["ado/personal", "ado/plus"] {
        let _ = fs::create_dir_all(stage.home().join(dir));
    }
    let threads: (OsString, OsString) = ("RAYON_NUM_THREADS".into(), "1".into());
    let (program, args, envs, stdout, stderr) = match engine {
        GauntletEngine::StataSe => (
            binaries.stata_se.clone(),
            ["-q", "-b", "do", HARNESS_DO]
                .into_iter()
                .map(OsString::from)
                .collect::<Vec<_>>(),
            vec![
                ("STATATMP".into(), stage.statatmp().into_os_string()),
                ("TMPDIR".into(), stage.statatmp().into_os_string()),
                threads,
            ],
            None,
            stage.path().join(REFERENCE_STDERR),
        ),
        GauntletEngine::Rustata => (
            binaries.rustata_release.clone(),
            vec![
                OsString::from("run"),
                OsString::from("--threads"),
                OsString::from("1"),
                OsString::from("--working-directory"),
                stage.path().as_os_str().to_os_string(),
                OsString::from(HARNESS_DO),
            ],
            vec![
                (
                    "RUSTATA_STATE_ROOT".into(),
                    stage.state_root().into_os_string(),
                ),
                (
                    "RUSTATA_ADO_HOME".into(),
                    stage.home().join("ado").into_os_string(),
                ),
                ("TMPDIR".into(), stage.statatmp().into_os_string()),
                ("RUSTATA_THREADS".into(), "1".into()),
                threads,
            ],
            Some(stage.path().join(CANDIDATE_STDOUT)),
            stage.path().join(CANDIDATE_STDERR),
        ),
    };
    let command = ConfinedCommand {
        program,
        args,
        envs,
        stdout,
        stderr,
    };
    let started = Instant::now();
    let status = run_confined(&sandbox, &stage, &command, slot.timeout_secs, label);
    capture.wall_secs = started.elapsed().as_secs_f64();
    if let Err(err) = status {
        let message = err.to_string();
        capture.timed_out = message.contains("timed out");
        fail(&mut capture, message);
    }
    capture.completed = stage.path().join(DONE_FILE).is_file();
    for k in 1..=slot.runs.len() {
        let rc = fs::read(stage.path().join(format!("{RC_FILE_PREFIX}{k}.txt")))
            .ok()
            .and_then(|b| parse_rc_marker(&b));
        capture.entry_rcs.push(rc);
        if let Ok(bytes) = fs::read(stage.path().join(format!("{OBS_FILE_PREFIX}{k}.txt"))) {
            capture.observables.insert(k, bytes);
        }
    }
    for ck in &slot.checkpoints {
        if let Ok(bytes) = fs::read(stage.path().join(checkpoint_file(&ck.id))) {
            capture.checkpoints.insert(ck.id.clone(), bytes);
        }
    }
    if engine == GauntletEngine::Rustata {
        let mut diag = Vec::new();
        for f in [CANDIDATE_STDOUT, CANDIDATE_STDERR] {
            if let Ok(bytes) = fs::read(stage.path().join(f)) {
                diag.extend(bytes);
                diag.push(b'\n');
            }
        }
        capture.diagnostic_tail = Some(tail_text(&diag, 12, 2400));
        capture.diagnostic_full = Some(diag);
    }
    // Third-party payload digests: the roster's pins plus every staged input (extracted
    // archive members, patched do-files, dependency files).
    let pinned = roster.pinned_payloads().with_staged(&tree);
    match collect_outputs(stage.path(), &tree) {
        Ok(paths) => {
            for rel in paths {
                let path = stage.path().join(&rel);
                let size = fs::metadata(&path).map_or(0, |m| m.len());
                let raw_digest = match crate::report::ref_cache::file_sha256(&path) {
                    Ok(d) => d,
                    Err(err) => {
                        capture
                            .error
                            .get_or_insert(format!("cannot hash output {rel}: {err}"));
                        continue;
                    }
                };
                if size > MAX_DECODED_OUTPUT_BYTES || pinned.contains(&raw_digest) {
                    // Too big to decode, or a byte-identical copy of a pinned third-party
                    // payload: keep only digest-only evidence, never the bytes.
                    capture
                        .outputs
                        .insert(rel, digest_only_marker(&raw_digest, size));
                    continue;
                }
                match fs::read(&path) {
                    Ok(bytes) => {
                        let bytes = if is_text_output(&rel) {
                            match String::from_utf8(bytes) {
                                Ok(text) => normalize_stage_paths(&text, stage.path()).into_bytes(),
                                Err(err) => err.into_bytes(),
                            }
                        } else {
                            bytes
                        };
                        let digest = sha256_hex(&bytes);
                        let bytes = if pinned.contains(&digest) {
                            digest_only_marker(&digest, bytes.len() as u64)
                        } else {
                            bytes
                        };
                        capture.outputs.insert(rel, bytes);
                    }
                    Err(err) => {
                        capture
                            .error
                            .get_or_insert(format!("cannot read output {rel}: {err}"));
                    }
                }
            }
        }
        Err(err) => {
            capture
                .error
                .get_or_insert(format!("cannot collect outputs: {err}"));
        }
    }
    (capture, Some(tree))
}

// ---------------------------------------------------------------------------------------------
// Output classification and checks
// ---------------------------------------------------------------------------------------------

/// What kind of observable an output is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputKind {
    Table,
    Dataset,
    Figure,
    /// Other binary artifacts (`.ster`, `.mmat`, ...): existence only.
    Artifact,
}

fn ext_of(path: &str) -> String {
    path.rsplit('/')
        .next()
        .and_then(|b| b.rsplit_once('.'))
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default()
}

/// Classify an output by extension.
#[must_use]
pub fn classify_output(path: &str) -> OutputKind {
    match ext_of(path).as_str() {
        "dta" => OutputKind::Dataset,
        "pdf" | "png" | "eps" | "svg" | "gph" | "ps" | "tif" | "tiff" | "jpg" | "jpeg" | "emf"
        | "wmf" => OutputKind::Figure,
        "csv" | "tex" | "txt" | "xls" | "xlsx" | "xml" | "rtf" | "doc" | "out" | "html" | "htm"
        | "md" | "tsv" | "raw" | "dat" => OutputKind::Table,
        _ => OutputKind::Artifact,
    }
}

fn is_text_output(path: &str) -> bool {
    matches!(
        ext_of(path).as_str(),
        "csv"
            | "tex"
            | "txt"
            | "xml"
            | "rtf"
            | "doc"
            | "out"
            | "html"
            | "htm"
            | "md"
            | "tsv"
            | "raw"
            | "dat"
            | "svg"
            | "eps"
            | "ps"
    )
}

/// Validate exported figure bytes (magic + positive dimensions where the format records them).
pub fn validate_figure(path: &str, bytes: &[u8]) -> Result<String, String> {
    if bytes.is_empty() {
        return Err("empty file".to_string());
    }
    match ext_of(path).as_str() {
        "png" => {
            if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR"
            {
                return Err("not a PNG (signature / IHDR)".to_string());
            }
            let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
            let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
            if w == 0 || h == 0 {
                return Err(format!("PNG has zero dimensions {w}x{h}"));
            }
            Ok(format!("png {w}x{h}"))
        }
        "pdf" => {
            if !bytes.starts_with(b"%PDF-") {
                return Err("missing %PDF- header".to_string());
            }
            let tail = &bytes[bytes.len().saturating_sub(1024)..];
            if !tail.windows(5).any(|w| w == b"%%EOF") {
                return Err("missing %%EOF trailer".to_string());
            }
            match first_box(bytes, b"/MediaBox") {
                Some((w, h)) if w > 0.0 && h > 0.0 => Ok(format!("pdf {w}x{h}pt")),
                Some((w, h)) => Err(format!("PDF MediaBox {w}x{h} is not positive")),
                None => Err("PDF has no readable /MediaBox".to_string()),
            }
        }
        "eps" | "ps" => {
            let text_start = if bytes.starts_with(&[0xC5, 0xD0, 0xD3, 0xC6]) && bytes.len() > 12 {
                u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize
            } else {
                0
            };
            let body = bytes.get(text_start..).unwrap_or(&[]);
            if !body.starts_with(b"%!PS-Adobe") {
                return Err("missing %!PS-Adobe header".to_string());
            }
            let text = String::from_utf8_lossy(&body[..body.len().min(64 * 1024)]);
            let bb = text
                .lines()
                .find(|l| l.starts_with("%%BoundingBox:") && !l.contains("(atend)"))
                .ok_or_else(|| "missing %%BoundingBox".to_string())?;
            let nums: Vec<f64> = bb["%%BoundingBox:".len()..]
                .split_whitespace()
                .filter_map(|t| t.parse().ok())
                .collect();
            if nums.len() == 4 && nums[2] > nums[0] && nums[3] > nums[1] {
                Ok(format!("eps {}x{}pt", nums[2] - nums[0], nums[3] - nums[1]))
            } else {
                Err(format!("bad %%BoundingBox {bb:?}"))
            }
        }
        "svg" => {
            let text = String::from_utf8_lossy(&bytes[..bytes.len().min(64 * 1024)]);
            let Some(pos) = text.find("<svg") else {
                return Err("missing <svg> root".to_string());
            };
            let tag_end = text[pos..].find('>').map_or(text.len(), |e| pos + e);
            let tag = &text[pos..tag_end];
            let attr = |name: &str| -> Option<f64> {
                let key = format!(" {name}=\"");
                let start = tag.find(&key)? + key.len();
                let rest = &tag[start..];
                let end = rest.find('"')?;
                let num: String = rest[..end]
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == '-')
                    .collect();
                num.parse().ok()
            };
            if let (Some(w), Some(h)) = (attr("width"), attr("height"))
                && w > 0.0
                && h > 0.0
            {
                return Ok(format!("svg {w}x{h}"));
            }
            let key = " viewBox=\"";
            if let Some(start) = tag.find(key) {
                let rest = &tag[start + key.len()..];
                let nums: Vec<f64> = rest[..rest.find('"').unwrap_or(rest.len())]
                    .split([' ', ','])
                    .filter_map(|t| t.trim().parse().ok())
                    .collect();
                if nums.len() == 4 && nums[2] > 0.0 && nums[3] > 0.0 {
                    return Ok(format!("svg viewBox {}x{}", nums[2], nums[3]));
                }
            }
            Err("SVG root has no positive width/height or viewBox".to_string())
        }
        "jpg" | "jpeg" => {
            if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
                Ok("jpeg".to_string())
            } else {
                Err("missing JPEG SOI marker".to_string())
            }
        }
        "tif" | "tiff" => {
            if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
                Ok("tiff".to_string())
            } else {
                Err("missing TIFF header".to_string())
            }
        }
        // `.gph` / `.emf` / `.wmf`: existence and non-empty only.
        other => Ok(format!("{other} ({} bytes)", bytes.len())),
    }
}

fn first_box(bytes: &[u8], key: &[u8]) -> Option<(f64, f64)> {
    let pos = bytes.windows(key.len()).position(|w| w == key)?;
    let rest = &bytes[pos + key.len()..bytes.len().min(pos + key.len() + 200)];
    let text = String::from_utf8_lossy(rest);
    let open = text.find('[')?;
    let close = text[open..].find(']')? + open;
    let nums: Vec<f64> = text[open + 1..close]
        .split_whitespace()
        .filter_map(|t| t.parse().ok())
        .collect();
    (nums.len() == 4).then(|| (nums[2] - nums[0], nums[3] - nums[1]))
}

/// One observable check in the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GauntletCheck {
    /// `entrypoint_rc`, `completion`, `table`, `dataset`, `figure`, `artifact`, `observables`,
    /// `checkpoint` (one per [`ObservationCheckpoint`]), `excluded_output`, `required` (one per
    /// [`RequiredCheck`]).
    pub kind: String,
    pub path: String,
    pub passed: bool,
    pub detail: String,
}

fn tolerance_case(rtol: f64, atol: f64) -> DiffCase {
    let mut case = DiffCase::new("gauntlet-compare", "");
    case.rel_tol = rtol;
    case.abs_tol = atol;
    case
}

fn tolerance_for(slot: &GauntletSlot, path: &str) -> (f64, f64, Option<u8>) {
    slot.tolerance_overrides
        .iter()
        .filter(|o| path.starts_with(o.prefix.as_str()))
        .max_by_key(|o| o.prefix.len())
        .map_or((DEFAULT_RTOL, DEFAULT_ATOL, None), |o| {
            (o.rtol, o.atol, Some(o.tier))
        })
}

fn summarize_mismatches(m: &[ParityMismatch]) -> String {
    let shown: Vec<String> = m
        .iter()
        .take(4)
        .map(|x| format!("{}: {}", x.path, x.message))
        .collect();
    let mut s = shown.join(" | ");
    if m.len() > 4 {
        let _ = write!(s, " | (+{} more)", m.len() - 4);
    }
    bounded(s)
}

fn bounded(s: String) -> String {
    const MAX: usize = 1500;
    if s.chars().count() <= MAX {
        s
    } else {
        let mut t: String = s.chars().take(MAX).collect();
        t.push_str("...");
        t
    }
}

/// Rows of a tab-delimited text table: split on `\t` with every empty cell (and so every column
/// index) preserved; only a row's TRAILING empty cells and the file's trailing blank lines are
/// dropped (an exporter's terminal tab is layout, not a column).
fn tab_rows(text: &str) -> Vec<Vec<&str>> {
    let mut rows: Vec<Vec<&str>> = text
        .lines()
        .map(|line| {
            let line = line.trim_end_matches('\r');
            let mut cells: Vec<&str> = line.split('\t').collect();
            while cells.len() > 1 && cells.last().is_some_and(|c| c.trim().is_empty()) {
                cells.pop();
            }
            if cells.len() == 1 && cells[0].trim().is_empty() {
                cells.clear();
            }
            cells
        })
        .collect();
    while rows.last().is_some_and(Vec::is_empty) {
        rows.pop();
    }
    rows
}

/// Compare tab-delimited tables (outreg2 `.txt` / `.xls`, `.tsv`, any non-LaTeX text table
/// containing a tab) CELL BY CELL at identical row / column indices: the row and cell counts
/// must agree, an empty cell never matches a non-empty one, and two non-empty cells compare
/// by the text-table token rules (numeric tolerance, exact text). Whitespace tokenization of
/// the whole line would collapse empty cells and accept a coefficient shifted into another
/// model's column.
fn compare_tab_delimited_text(
    case: &DiffCase,
    path: &str,
    reference: &str,
    candidate: &str,
    mismatches: &mut Vec<ParityMismatch>,
) {
    let (rrows, crows) = (tab_rows(reference), tab_rows(candidate));
    if rrows.len() != crows.len() {
        mismatches.push(ParityMismatch {
            path: path.to_string(),
            message: format!(
                "tab-delimited row count differs: reference={} vs candidate={}",
                rrows.len(),
                crows.len()
            ),
        });
    }
    for (ri, (rrow, crow)) in rrows.iter().zip(&crows).enumerate() {
        let row_path = format!("{path}.row[{}]", ri + 1);
        if rrow.len() != crow.len() {
            mismatches.push(ParityMismatch {
                path: row_path.clone(),
                message: format!(
                    "cell count differs: reference={} vs candidate={}",
                    rrow.len(),
                    crow.len()
                ),
            });
        }
        for (ci, (rc, cc)) in rrow.iter().zip(crow).enumerate() {
            let cell_path = format!("{row_path}.col[{}]", ci + 1);
            match (rc.trim().is_empty(), cc.trim().is_empty()) {
                (true, true) => {}
                (true, false) | (false, true) => mismatches.push(ParityMismatch {
                    path: cell_path,
                    message: format!(
                        "empty vs non-empty cell: reference={:?} vs candidate={:?}",
                        rc.trim(),
                        cc.trim()
                    ),
                }),
                (false, false) => {
                    if let Err(err) = compare_text_table_bytes(
                        case,
                        &cell_path,
                        rc.as_bytes(),
                        cc.as_bytes(),
                        OutputDecoder::TextTable,
                        mismatches,
                    ) {
                        mismatches.push(ParityMismatch {
                            path: cell_path,
                            message: err,
                        });
                    }
                }
            }
        }
    }
}

/// Compare one output that both engines produced.
pub fn compare_output(
    slot: &GauntletSlot,
    path: &str,
    reference: &[u8],
    candidate: &[u8],
) -> GauntletCheck {
    let kind = classify_output(path);
    let (rtol, atol, tier) = tolerance_for(slot, path);
    let case = tolerance_case(rtol, atol);
    let tier_note = tier.map_or_else(String::new, |t| {
        format!(" [tier-{t} rtol={rtol} atol={atol}]")
    });
    let mut mismatches = Vec::new();
    let digest_only =
        parse_digest_only(reference).is_some() || parse_digest_only(candidate).is_some();
    let result: Result<String, String> = if digest_only {
        // Digest-only evidence (a pinned third-party payload copy, or too large to decode)
        // compares strictly by SHA-256 and byte length.
        let (r, c) = (output_digest(reference), output_digest(candidate));
        if r == c {
            Ok(format!(
                "identical SHA-256 {} ({} bytes; digest-only evidence)",
                &r.0[..16],
                r.1
            ))
        } else {
            Err(format!(
                "digest-only evidence differs: stata-se {} ({} bytes) vs rustata {} ({} bytes)",
                &r.0[..16],
                r.1,
                &c.0[..16],
                c.1
            ))
        }
    } else {
        match kind {
            OutputKind::Figure => match (
                validate_figure(path, reference),
                validate_figure(path, candidate),
            ) {
                (Ok(r), Ok(c)) => Ok(format!("reference {r}; rustata {c}")),
                (Err(r), _) => Err(format!("reference figure invalid: {r}")),
                (_, Err(c)) => Err(format!("rustata figure invalid: {c}")),
            },
            OutputKind::Artifact => {
                if candidate.is_empty() {
                    Err("rustata artifact is empty".to_string())
                } else {
                    Ok(format!("exists ({} bytes)", candidate.len()))
                }
            }
            OutputKind::Dataset => {
                compare_dta_bytes(&case, path, reference, candidate, &mut mismatches)
                    .map(|()| "dataset".to_string())
            }
            OutputKind::Table => {
                let decoder = OutputDecoder::infer_from_path(path);
                match ext_of(path).as_str() {
                    "xlsx" => {
                        compare_xlsx_bytes(&case, path, reference, candidate, &mut mismatches)
                            .map(|()| "xlsx".to_string())
                    }
                    "csv" => compare_csv_bytes(&case, path, reference, candidate, &mut mismatches)
                        .map(|()| "csv".to_string()),
                    _ => {
                        let decoder = if decoder == OutputDecoder::Bytes {
                            OutputDecoder::TextTable
                        } else {
                            decoder
                        };
                        match (
                            std::str::from_utf8(reference),
                            std::str::from_utf8(candidate),
                        ) {
                            (Ok(r), Ok(c))
                                if decoder != OutputDecoder::LatexTable
                                    && (r.contains('\t') || c.contains('\t')) =>
                            {
                                compare_tab_delimited_text(&case, path, r, c, &mut mismatches);
                                Ok("tab-delimited cells".to_string())
                            }
                            (Ok(_), Ok(_)) => compare_text_table_bytes(
                                &case,
                                path,
                                reference,
                                candidate,
                                decoder,
                                &mut mismatches,
                            )
                            .map(|()| format!("{decoder:?}")),
                            _ => {
                                if reference == candidate {
                                    Ok("identical bytes".to_string())
                                } else {
                                    Err("binary table bytes differ".to_string())
                                }
                            }
                        }
                    }
                }
            }
        }
    };
    let kind_label = match kind {
        OutputKind::Table => "table",
        OutputKind::Dataset => "dataset",
        OutputKind::Figure => "figure",
        OutputKind::Artifact => "artifact",
    };
    match result {
        Ok(detail) if mismatches.is_empty() => GauntletCheck {
            kind: kind_label.to_string(),
            path: path.to_string(),
            passed: true,
            detail: format!("{detail}{tier_note}"),
        },
        Ok(_) => GauntletCheck {
            kind: kind_label.to_string(),
            path: path.to_string(),
            passed: false,
            detail: format!("{}{tier_note}", summarize_mismatches(&mismatches)),
        },
        Err(err) => GauntletCheck {
            kind: kind_label.to_string(),
            path: path.to_string(),
            passed: false,
            detail: bounded(format!("{err}{tier_note}")),
        },
    }
}

/// Every parity check of a slot given both captures.
#[must_use]
pub fn evaluate_slot(
    slot: &GauntletSlot,
    reference: &EngineCapture,
    candidate: &EngineCapture,
) -> Vec<GauntletCheck> {
    let mut checks = Vec::new();
    for (i, run) in slot.runs.iter().enumerate() {
        let r = reference.entry_rcs.get(i).copied().flatten();
        let c = candidate.entry_rcs.get(i).copied().flatten();
        checks.push(GauntletCheck {
            kind: "entrypoint_rc".to_string(),
            path: run.do_file.clone(),
            passed: r == Some(0) && c == Some(0),
            detail: format!(
                "stata-se rc {}; rustata rc {}",
                r.map_or_else(|| "none".to_string(), |v| v.to_string()),
                c.map_or_else(|| "none".to_string(), |v| v.to_string())
            ),
        });
    }
    checks.push(GauntletCheck {
        kind: "completion".to_string(),
        path: HARNESS_DO.to_string(),
        passed: reference.completed && candidate.completed && candidate.error.is_none(),
        detail: format!(
            "stata-se completed {} ({:.1}s); rustata completed {} ({:.1}s){}",
            reference.completed,
            reference.wall_secs,
            candidate.completed,
            candidate.wall_secs,
            candidate
                .error
                .as_ref()
                .map_or_else(String::new, |e| format!("; rustata error: {e}"))
        ),
    });
    // One observation check per DECLARED entrypoint: a missing / empty / truncated
    // observation on either side fails it (it is never silently skipped).
    for k in 1..=slot.runs.len() {
        let (chk, _, _) = observation_check_with_realization(slot, k, reference, candidate);
        checks.push(chk);
    }
    // One check per DECLARED checkpoint, on the same fail-closed terms.
    for ck in &slot.checkpoints {
        let (chk, _, _) = checkpoint_check_with_realization(slot, &ck.id, reference, candidate);
        checks.push(chk);
    }
    if let Some(inv) = &slot.sortseed_invariance {
        checks.push(sortseed_invariance_witness_check(slot, inv, reference));
    }
    for (path, rbytes) in &reference.outputs {
        if let Some(ex) = slot
            .output_exclusions
            .iter()
            .find(|o| path.starts_with(o.prefix.as_str()))
        {
            let exists = candidate.outputs.contains_key(path);
            checks.push(GauntletCheck {
                kind: "excluded_output".to_string(),
                path: path.clone(),
                passed: exists,
                detail: format!(
                    "existence only ({}); rustata produced it: {exists}",
                    ex.reason
                ),
            });
            continue;
        }
        match candidate.outputs.get(path) {
            Some(cbytes) => checks.push(compare_output(slot, path, rbytes, cbytes)),
            None => checks.push(GauntletCheck {
                kind: match classify_output(path) {
                    OutputKind::Table => "table",
                    OutputKind::Dataset => "dataset",
                    OutputKind::Figure => "figure",
                    OutputKind::Artifact => "artifact",
                }
                .to_string(),
                path: path.clone(),
                passed: false,
                detail: "stata-se produced it; rustata did not".to_string(),
            }),
        }
    }
    let required = required_checks(slot, reference, candidate, &checks);
    checks.extend(required);
    checks
}

/// The valid dump of checkpoint `id` (bytes and parsed values), or why there is none.
fn checkpoint_observation<'a>(
    label: &str,
    id: &str,
    capture: &'a EngineCapture,
) -> Result<(&'a [u8], Vec<ObservedValue>), String> {
    let bytes = capture
        .checkpoints
        .get(id)
        .ok_or_else(|| format!("{label} wrote no checkpoint {id}"))?;
    if bytes.trim_ascii() == CHECKPOINT_REPEATED.as_bytes() {
        return Err(format!(
            "{label} checkpoint {id} ran more than once (its anchor line re-executed, so the \
             dump would not be one well-defined intermediate result)"
        ));
    }
    let values =
        parse_observation(bytes).map_err(|e| format!("{label} checkpoint {id} is invalid: {e}"))?;
    Ok((bytes, values))
}

/// The comparison check of checkpoint `id`, returning `(check, matched_primary, matched_alt)`.
fn checkpoint_check_with_realization(
    slot: &GauntletSlot,
    id: &str,
    reference: &EngineCapture,
    candidate: &EngineCapture,
) -> (GauntletCheck, bool, bool) {
    let alt = slot
        .sortseed_invariance
        .as_ref()
        .map(|_| alt_checkpoint_observation("stata-se (alt sortseed)", id, reference));
    compare_dumps(
        slot,
        "checkpoint",
        checkpoint_file(id),
        "checkpoint",
        checkpoint_observation("stata-se", id, reference),
        alt,
        checkpoint_observation("rustata", id, candidate),
    )
}

fn alt_checkpoint_observation<'a>(
    label: &str,
    id: &str,
    capture: &'a EngineCapture,
) -> Result<(&'a [u8], Vec<ObservedValue>), String> {
    let bytes = capture
        .alt_checkpoints
        .get(id)
        .ok_or_else(|| format!("{label} wrote no checkpoint {id}"))?;
    if bytes.trim_ascii() == CHECKPOINT_REPEATED.as_bytes() {
        return Err(format!("{label} checkpoint {id} ran more than once"));
    }
    let values =
        parse_observation(bytes).map_err(|e| format!("{label} checkpoint {id} is invalid: {e}"))?;
    Ok((bytes, values))
}

fn alt_entry_observation<'a>(
    label: &str,
    k: usize,
    capture: &'a EngineCapture,
) -> Result<(&'a [u8], Vec<ObservedValue>), String> {
    let bytes = capture
        .alt_observables
        .get(&k)
        .ok_or_else(|| format!("{label} wrote no observation for entrypoint {k}"))?;
    let values = parse_observation(bytes)
        .map_err(|e| format!("{label} observation for entrypoint {k} is invalid: {e}"))?;
    Ok((bytes, values))
}

/// Decoded observation count of `.dta` output bytes (digest-only evidence never decodes).
pub fn dta_observation_count(bytes: &[u8]) -> Result<usize, String> {
    if parse_digest_only(bytes).is_some() {
        return Err("digest-only evidence (bytes not decodable)".to_string());
    }
    let tmp = tempfile::Builder::new()
        .prefix("rustata-gauntlet-rows-")
        .suffix(".dta")
        .tempfile()
        .map_err(|err| format!("temp file: {err}"))?;
    fs::write(tmp.path(), bytes).map_err(|err| format!("temp write: {err}"))?;
    crate::dta_snapshot::read_dta_snapshot(tmp.path())
        .map(|snapshot| snapshot.n_obs)
        .map_err(|err| format!(".dta decode: {err}"))
}

/// The valid observation of entrypoint `k` (bytes and parsed values), or why there is none.
fn entry_observation<'a>(
    label: &str,
    k: usize,
    capture: &'a EngineCapture,
) -> Result<(&'a [u8], Vec<ObservedValue>), String> {
    let bytes = capture
        .observables
        .get(&k)
        .ok_or_else(|| format!("{label} wrote no observation for entrypoint {k}"))?;
    let values = parse_observation(bytes)
        .map_err(|e| format!("{label} observation for entrypoint {k} is invalid: {e}"))?;
    Ok((bytes, values))
}

/// The observation check of entrypoint `k`, returning `(check, matched_primary, matched_alt)`.
fn observation_check_with_realization(
    slot: &GauntletSlot,
    k: usize,
    reference: &EngineCapture,
    candidate: &EngineCapture,
) -> (GauntletCheck, bool, bool) {
    let alt = slot
        .sortseed_invariance
        .as_ref()
        .map(|_| alt_entry_observation("stata-se (alt sortseed)", k, reference));
    compare_dumps(
        slot,
        "observables",
        format!("{OBS_FILE_PREFIX}{k}.txt"),
        "terminal",
        entry_observation("stata-se", k, reference),
        alt,
        entry_observation("rustata", k, candidate),
    )
}

fn observed_value_close(a: &ObservedValue, b: &ObservedValue, rtol: f64, atol: f64) -> bool {
    if a.name != b.name {
        return false;
    }
    match (a.number, b.number) {
        (Some(x), Some(y)) => (x - y).abs() <= atol + rtol * x.abs().max(y.abs()),
        (None, None) => a.raw == b.raw,
        _ => false,
    }
}

/// Fail-closed witness check proving that a declared `sortseed_invariance` slot genuinely has
/// at least one compared observable that varies between Stata's default `sortseed` and
/// `inv.alternate_sortseed`.
fn sortseed_invariance_witness_check(
    slot: &GauntletSlot,
    inv: &SortseedInvariance,
    reference: &EngineCapture,
) -> GauntletCheck {
    let mut varied: Vec<String> = Vec::new();
    let check_pair = |label: &str,
                      path: &str,
                      prim: Result<(&[u8], Vec<ObservedValue>), String>,
                      alt: Result<(&[u8], Vec<ObservedValue>), String>,
                      varied: &mut Vec<String>|
     -> Result<(), String> {
        let (_, rvals) = prim?;
        let (_, avals) = alt?;
        let filter = |vals: Vec<ObservedValue>| -> Vec<ObservedValue> {
            vals.into_iter()
                .filter(|v| {
                    !slot.ignores_r_observable(&v.name) && !slot.excludes_observable(&v.name)
                })
                .collect()
        };
        let (rc, ac) = (filter(rvals), filter(avals));
        if rc.len() != ac.len() {
            return Err(format!(
                "{label}: primary ({}) and alt sortseed ({}) observation counts differ",
                rc.len(),
                ac.len()
            ));
        }
        let (rtol, atol, _) = tolerance_for(slot, path);
        for (r, a) in rc.iter().zip(&ac) {
            if r.name != a.name {
                return Err(format!(
                    "{label}: primary name {} != alt sortseed name {}",
                    r.name, a.name
                ));
            }
            if !observed_value_close(r, a, rtol, atol) {
                varied.push(format!("{label}:{}", r.name));
            }
        }
        Ok(())
    };
    for k in 1..=slot.runs.len() {
        let path = format!("{OBS_FILE_PREFIX}{k}.txt");
        if let Err(e) = check_pair(
            &format!("obs_{k}"),
            &path,
            entry_observation("stata-se", k, reference),
            alt_entry_observation("stata-se (alt sortseed)", k, reference),
            &mut varied,
        ) {
            return GauntletCheck {
                kind: "sortseed_invariance".to_string(),
                path: HARNESS_DO.to_string(),
                passed: false,
                detail: e,
            };
        }
    }
    for ck in &slot.checkpoints {
        let path = checkpoint_file(&ck.id);
        if let Err(e) = check_pair(
            &ck.id,
            &path,
            checkpoint_observation("stata-se", &ck.id, reference),
            alt_checkpoint_observation("stata-se (alt sortseed)", &ck.id, reference),
            &mut varied,
        ) {
            return GauntletCheck {
                kind: "sortseed_invariance".to_string(),
                path: HARNESS_DO.to_string(),
                passed: false,
                detail: e,
            };
        }
    }
    let passed = !varied.is_empty();
    GauntletCheck {
        kind: "sortseed_invariance".to_string(),
        path: HARNESS_DO.to_string(),
        passed,
        detail: if passed {
            format!(
                "stata-se sortseed 1001 vs {} varied on {} observable(s) ({})",
                inv.alternate_sortseed,
                varied.len(),
                varied.join(", ")
            )
        } else {
            format!(
                "sortseed_invariance declared (alt {}) but stata-se produced identical observables across both sortseeds",
                inv.alternate_sortseed
            )
        },
    }
}

/// Compare two validated observation dumps (terminal or checkpoint) value by value under the
/// slot's tolerance, presence-only exclusions and `r()` waiver; a missing / invalid dump on
/// either side fails the check.
type ObservedDump<'a> = Result<(&'a [u8], Vec<ObservedValue>), String>;

fn compare_dumps(
    slot: &GauntletSlot,
    kind: &str,
    path: String,
    noun: &str,
    reference: ObservedDump<'_>,
    alt_reference: Option<ObservedDump<'_>>,
    candidate: ObservedDump<'_>,
) -> (GauntletCheck, bool, bool) {
    let fail = |detail: String| {
        (
            GauntletCheck {
                kind: kind.to_string(),
                path: path.clone(),
                passed: false,
                detail,
            },
            false,
            false,
        )
    };
    let (rbytes, rvalues) = match reference {
        Ok(x) => x,
        Err(e) => return fail(e),
    };
    let (cbytes, cvalues) = match candidate {
        Ok(x) => x,
        Err(e) => return fail(e),
    };
    // `r()` outside the parity scope of an eclass slot: dropped from BOTH observations here
    // (the reference capture keeps them), before any presence or value comparison.
    let ignored_r = rvalues
        .iter()
        .filter(|v| slot.ignores_r_observable(&v.name))
        .count();
    let (rbytes, rvalues) = (
        without_ignored_r(slot, rbytes),
        rvalues
            .into_iter()
            .filter(|v| !slot.ignores_r_observable(&v.name))
            .collect::<Vec<_>>(),
    );
    let (cbytes, cvalues) = (
        without_ignored_r(slot, cbytes),
        cvalues
            .into_iter()
            .filter(|v| !slot.ignores_r_observable(&v.name))
            .collect::<Vec<_>>(),
    );
    let (rbytes, cbytes) = (rbytes.as_slice(), cbytes.as_slice());
    // Presence-only exclusions (wall-clock timers): the same excluded names must be observed
    // in both engines; their values never compare.
    let excluded = |values: &[ObservedValue]| -> Vec<String> {
        values
            .iter()
            .filter(|v| slot.excludes_observable(&v.name))
            .map(|v| v.name.clone())
            .collect()
    };
    let (rex, cex) = (excluded(&rvalues), excluded(&cvalues));
    if rex != cex {
        return fail(format!(
            "presence-only observables differ: stata-se {rex:?} vs rustata {cex:?}"
        ));
    }
    let (rkept, ckept) = (
        without_excluded(slot, rbytes),
        without_excluded(slot, cbytes),
    );
    let (rtol, atol, _) = tolerance_for(slot, &path);
    let case = tolerance_case(rtol, atol);
    let mut m = Vec::new();
    let res = compare_text_table_bytes(
        &case,
        &path,
        &rkept,
        &ckept,
        OutputDecoder::TextTable,
        &mut m,
    );
    let primary_ok = res.is_ok() && m.is_empty();
    let mut alt_ok = false;
    let mut sortseed_matched: Vec<String> = Vec::new();
    let mut sortseed_err: Option<String> = None;
    let compared: Vec<ObservedValue> = rvalues
        .into_iter()
        .filter(|v| !slot.excludes_observable(&v.name))
        .collect();
    if res.is_ok()
        && let Some(inv) = &slot.sortseed_invariance
    {
        match alt_reference {
            Some(Ok((_, alt_values))) => {
                let alt_cmp: Vec<ObservedValue> = alt_values
                    .into_iter()
                    .filter(|v| {
                        !slot.ignores_r_observable(&v.name) && !slot.excludes_observable(&v.name)
                    })
                    .collect();
                let cand_cmp: Vec<ObservedValue> = cvalues
                    .into_iter()
                    .filter(|v| !slot.excludes_observable(&v.name))
                    .collect();
                if compared.len() == alt_cmp.len() && compared.len() == cand_cmp.len() {
                    // Every observable in this dump must match the alternate realization
                    // consistently (never mixing primary on one value and alt on another).
                    let mut all_alt = true;
                    for ((rv, av), cv) in compared.iter().zip(&alt_cmp).zip(&cand_cmp) {
                        if rv.name != av.name || rv.name != cv.name {
                            all_alt = false;
                            break;
                        }
                        if !observed_value_close(av, cv, rtol, atol) {
                            all_alt = false;
                            break;
                        }
                        if !observed_value_close(rv, av, rtol, atol) {
                            sortseed_matched.push(rv.name.clone());
                        }
                    }
                    alt_ok = all_alt;
                    if !alt_ok {
                        sortseed_matched.clear();
                    }
                } else {
                    sortseed_err = Some(format!(
                        "alt sortseed {} observable count mismatch",
                        inv.alternate_sortseed
                    ));
                }
            }
            Some(Err(e)) => sortseed_err = Some(e),
            None => {
                sortseed_err = Some(format!(
                    "missing alt sortseed {} reference dump",
                    inv.alternate_sortseed
                ));
            }
        }
    }
    let passed = primary_ok || alt_ok;
    let check = GauntletCheck {
        kind: kind.to_string(),
        path: path.clone(),
        passed,
        detail: match res {
            Err(e) => e,
            Ok(()) if passed => format!(
                "{} {noun} values compared ({} numeric: e() {}, r() {}){}{}{}",
                compared.len(),
                numeric_observables(&compared, ""),
                numeric_observables(&compared, "e("),
                numeric_observables(&compared, "r("),
                if rex.is_empty() {
                    String::new()
                } else {
                    format!("; presence-only {rex:?}")
                },
                if primary_ok || sortseed_matched.is_empty() {
                    String::new()
                } else {
                    format!(
                        "; matched stata-se sortseed {} on tie-sensitive {:?}",
                        slot.sortseed_invariance
                            .as_ref()
                            .map_or(0, |i| i.alternate_sortseed),
                        sortseed_matched
                    )
                },
                match &slot.ignore_r_observables_reason {
                    Some(reason) => bounded(format!(
                        "; r() out of scope ({ignored_r} stata-se values not compared): {reason}"
                    )),
                    None => String::new(),
                }
            ),
            Ok(()) => match sortseed_err {
                Some(e) => format!("{} ({e})", summarize_mismatches(&m)),
                None => summarize_mismatches(&m),
            },
        },
    };
    (check, primary_ok, alt_ok)
}

/// Observation bytes without the `r()` lines an eclass slot leaves out of its parity scope
/// ([`GauntletSlot::ignore_r_observables_reason`]).
fn without_ignored_r(slot: &GauntletSlot, bytes: &[u8]) -> Vec<u8> {
    if slot.ignore_r_observables_reason.is_none() {
        return bytes.to_vec();
    }
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let name = line.split_whitespace().next().unwrap_or("");
        if !slot.ignores_r_observable(name) {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.into_bytes()
}

/// Observation bytes without the slot's presence-only (excluded) lines.
fn without_excluded(slot: &GauntletSlot, bytes: &[u8]) -> Vec<u8> {
    if slot.observable_exclusions.is_empty() {
        return bytes.to_vec();
    }
    let text = String::from_utf8_lossy(bytes);
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let name = line.split_whitespace().next().unwrap_or("");
        if !slot.excludes_observable(name) {
            out.push_str(line);
            out.push('\n');
        }
    }
    out.into_bytes()
}

/// One `required` check per [`RequiredCheck`] of the slot, evaluated over the
/// already-evaluated output / observation / checkpoint checks: a table / figure requirement
/// needs a PASSING check at EVERY exact required path (and, with `exact_rows`, that exact
/// decoded row count in both engines); an observable requirement counts only the finite
/// numeric, compared values of PASSING observations (an empty `e(cmd)` / `e(N) .` dump
/// satisfies nothing), summed over the terminal observations or in EACH listed checkpoint.
fn required_checks(
    slot: &GauntletSlot,
    reference: &EngineCapture,
    candidate: &EngineCapture,
    checks: &[GauntletCheck],
) -> Vec<GauntletCheck> {
    // A waived or presence-only value is never compared, so it never counts.
    let compared_count = |bytes: &[u8], prefix: &str| -> usize {
        parse_observation(bytes).map_or(0, |values| {
            let compared: Vec<ObservedValue> = values
                .into_iter()
                .filter(|v| {
                    !slot.excludes_observable(&v.name) && !slot.ignores_r_observable(&v.name)
                })
                .collect();
            numeric_observables(&compared, prefix)
        })
    };
    let passed_check = |kind: &str, path: &str| {
        checks
            .iter()
            .any(|c| c.passed && c.kind == kind && c.path == path)
    };
    slot.required_checks
        .iter()
        .map(|rc| {
            let entry = slot
                .expected_outputs
                .get(rc.expected_output)
                .map_or("?", String::as_str);
            let (passed, evidence) = match rc.kind {
                RequiredCheckKind::Table | RequiredCheckKind::Figure => {
                    let kinds: &[&str] = if rc.kind == RequiredCheckKind::Table {
                        &["table", "dataset"]
                    } else {
                        &["figure"]
                    };
                    let mut missing = Vec::new();
                    let mut rows = Vec::new();
                    for path in &rc.required_paths {
                        if !kinds.iter().any(|k| passed_check(k, path)) {
                            missing.push(path.as_str());
                            continue;
                        }
                        let Some(want) = rc.exact_rows else {
                            continue;
                        };
                        for (label, capture) in [("stata-se", reference), ("rustata", candidate)] {
                            match capture.outputs.get(path).map(|b| dta_observation_count(b)) {
                                Some(Ok(n)) if n as u64 == want => {}
                                Some(Ok(n)) => {
                                    rows.push(format!("{path}: {label} has {n} rows (need exactly {want})"));
                                }
                                Some(Err(e)) => rows.push(format!("{path}: {label} rows: {e}")),
                                None => rows.push(format!("{path}: {label} produced no such output")),
                            }
                        }
                    }
                    let n = rc.required_paths.len();
                    let mut evidence = format!(
                        "{}/{n} exact paths with a passing {} check",
                        n - missing.len(),
                        kinds.join(" / ")
                    );
                    if let Some(want) = rc.exact_rows {
                        let _ = write!(evidence, ", each with exactly {want} rows in both engines");
                    }
                    if !missing.is_empty() {
                        let _ = write!(evidence, "; missing / failing {missing:?}");
                    }
                    if !rows.is_empty() {
                        let _ = write!(evidence, "; {}", rows.join("; "));
                    }
                    (missing.is_empty() && rows.is_empty(), evidence)
                }
                RequiredCheckKind::Observable if rc.checkpoints.is_empty() => {
                    let n: usize = (1..=slot.runs.len())
                        .filter(|k| passed_check("observables", &format!("{OBS_FILE_PREFIX}{k}.txt")))
                        .filter_map(|k| reference.observables.get(&k))
                        .map(|bytes| compared_count(bytes, &rc.prefix))
                        .sum();
                    (
                        n >= rc.min_count,
                        format!(
                            "{n} compared numeric terminal values under {:?} (need >= {})",
                            rc.prefix, rc.min_count
                        ),
                    )
                }
                RequiredCheckKind::Observable => {
                    let mut short = Vec::new();
                    let mut counts = Vec::new();
                    for id in &rc.checkpoints {
                        let n = if passed_check("checkpoint", &checkpoint_file(id)) {
                            reference
                                .checkpoints
                                .get(id)
                                .map_or(0, |bytes| compared_count(bytes, &rc.prefix))
                        } else {
                            0
                        };
                        counts.push(format!("{id}={n}"));
                        if n < rc.min_count {
                            short.push(id.as_str());
                        }
                    }
                    let mut evidence = format!(
                        "compared numeric values under {:?} (need >= {} in EACH of {} checkpoints): {}",
                        rc.prefix,
                        rc.min_count,
                        rc.checkpoints.len(),
                        counts.join(" ")
                    );
                    if !short.is_empty() {
                        let _ = write!(evidence, "; unsatisfied (failed / missing / short) {short:?}");
                    }
                    (short.is_empty(), evidence)
                }
            };
            GauntletCheck {
                kind: "required".to_string(),
                path: format!("expected_outputs[{}]", rc.expected_output),
                passed,
                detail: bounded(format!("{evidence} — {entry}: {}", rc.note)),
            }
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// Reference capture cache (fail-closed invariants)
// ---------------------------------------------------------------------------------------------

/// Key components of one slot's reference capture.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefCacheKeyComponents {
    pub schema: String,
    pub schema_version: u32,
    pub slot_id: String,
    /// SHA-256 of the canonical JSON of the slot's roster metadata.
    pub slot_metadata_sha256: String,
    /// The pinned dependency packages staged into the private `PLUS`.
    pub dependency_packages: Vec<DependencyPackage>,
    pub harness_sha256: String,
    pub stata_se: StataSeIdentity,
}

impl RefCacheKeyComponents {
    /// The key (SHA-256 of the canonical JSON).
    pub fn key(&self) -> Result<String, DifferentialError> {
        crate::report::ref_cache::canonical_sha256(self)
    }
}

/// One persisted reference output: a content-addressed blob, or digest-only evidence (no blob
/// is ever written for it) for an output too big to decode or byte-identical to a pinned
/// third-party payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CachedOutput {
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
    pub digest_only: bool,
}

/// Persisted alternate-`sortseed` Stata reference observations for a `sortseed_invariance` slot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CachedAltObservables {
    pub sortseed: u32,
    pub observables: Vec<OutputRecord>,
    pub checkpoints: Vec<OutputRecord>,
}

/// A persisted clean reference capture (no stdout, no log, never an aborted run, one valid
/// observation per declared entrypoint and per declared checkpoint, no pinned payload bytes).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CachedReference {
    pub schema: String,
    pub schema_version: u32,
    pub key: String,
    pub slot_id: String,
    pub entry_rcs: Vec<i32>,
    pub completed: bool,
    pub wall_secs: f64,
    pub outputs: Vec<CachedOutput>,
    pub observables: Vec<OutputRecord>,
    /// One `__gauntlet_chk_<id>.txt` blob per declared checkpoint.
    pub checkpoints: Vec<OutputRecord>,
    /// Secondary `sortseed` Stata reference observations when `slot.sortseed_invariance.is_some()`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt_sortseed: Option<CachedAltObservables>,
}

/// Why the capture's observations are not exactly one valid observation per declared
/// entrypoint and per declared checkpoint (`None` = they are).
fn observation_problem(slot: &GauntletSlot, capture: &EngineCapture) -> Option<String> {
    for k in 1..=slot.runs.len() {
        if let Err(e) = entry_observation("reference", k, capture) {
            return Some(e);
        }
    }
    if let Some(k) = capture
        .observables
        .keys()
        .find(|k| !(1..=slot.runs.len()).contains(*k))
    {
        return Some(format!("observation for undeclared entrypoint {k}"));
    }
    for ck in &slot.checkpoints {
        if let Err(e) = checkpoint_observation("reference", &ck.id, capture) {
            return Some(e);
        }
    }
    if let Some(id) = capture
        .checkpoints
        .keys()
        .find(|id| !slot.checkpoints.iter().any(|ck| &ck.id == *id))
    {
        return Some(format!("dump of undeclared checkpoint {id}"));
    }
    if slot.sortseed_invariance.is_some() {
        for k in 1..=slot.runs.len() {
            if let Err(e) = alt_entry_observation("reference (alt sortseed)", k, capture) {
                return Some(e);
            }
        }
        for ck in &slot.checkpoints {
            if let Err(e) = alt_checkpoint_observation("reference (alt sortseed)", &ck.id, capture)
            {
                return Some(e);
            }
        }
    }
    None
}

/// Why a capture may not be cached (`None` = cacheable).
#[must_use]
pub fn uncacheable_reason(slot: &GauntletSlot, capture: &EngineCapture) -> Option<String> {
    if capture.timed_out {
        return Some("timed out".to_string());
    }
    if let Some(err) = &capture.error {
        return Some(format!("aborted: {err}"));
    }
    if !capture.completed {
        return Some("harness did not reach its completion marker".to_string());
    }
    if capture.entry_rcs.len() != slot.runs.len() || capture.entry_rcs.iter().any(|r| *r != Some(0))
    {
        return Some(format!(
            "non-zero / missing entrypoint rc {:?}",
            capture.entry_rcs
        ));
    }
    if let Some(log) = capture.outputs.keys().find(|p| is_never_captured(p)) {
        return Some(format!("carries a raw Stata log {log}"));
    }
    observation_problem(slot, capture)
}

/// The gauntlet's stata-se reference cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GauntletRefCache {
    root: Option<PathBuf>,
    refresh: bool,
    disabled_reason: Option<String>,
}

/// Cache status of one slot's reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefCacheProvenance {
    /// `hit`, `miss`, `refreshed`, `disabled`.
    pub status: String,
    pub key_prefix: Option<String>,
    /// Whether the live capture was persisted (and if not, why).
    pub persisted: Option<bool>,
    pub detail: String,
}

/// Cache configuration recorded in the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RefCacheEvidence {
    pub enabled: bool,
    pub root: Option<String>,
    pub refresh: bool,
    pub schema: String,
    pub schema_version: u32,
    pub disabled_reason: Option<String>,
}

impl GauntletRefCache {
    #[must_use]
    pub fn at(root: impl Into<PathBuf>, refresh: bool) -> Self {
        Self {
            root: Some(root.into()),
            refresh,
            disabled_reason: None,
        }
    }

    #[must_use]
    pub fn disabled(reason: impl Into<String>) -> Self {
        Self {
            root: None,
            refresh: false,
            disabled_reason: Some(reason.into()),
        }
    }

    /// From `RUSTATA_GAUNTLET_REF_CACHE` / `RUSTATA_GAUNTLET_REFRESH_REF_CACHE` / `HOME`.
    /// Fails closed on a relative root or a root inside the git workspace.
    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Result<Self, DifferentialError> {
        let refresh = match get(ENV_GAUNTLET_REFRESH).as_deref().map(str::trim) {
            None | Some("" | "0") => false,
            Some("1") => true,
            Some(other) => {
                return Err(DifferentialError::InvalidEnv {
                    var: ENV_GAUNTLET_REFRESH.to_string(),
                    value: other.to_string(),
                    expected: "1 or 0".to_string(),
                });
            }
        };
        let root = match get(ENV_GAUNTLET_REF_CACHE).as_deref().map(str::trim) {
            Some(off) if ["off", "0", "disabled"].contains(&off.to_ascii_lowercase().as_str()) => {
                return Ok(Self::disabled(format!("{ENV_GAUNTLET_REF_CACHE}={off}")));
            }
            Some(path) if !path.is_empty() => PathBuf::from(path),
            _ => match get("HOME").map(PathBuf::from).filter(|h| h.is_absolute()) {
                Some(home) => home.join(".cache").join(GAUNTLET_REF_CACHE_DIR),
                None => return Ok(Self::disabled("HOME is not an absolute path")),
            },
        };
        if !root.is_absolute() || inside_workspace(&root) {
            return Err(DifferentialError::InvalidEnv {
                var: ENV_GAUNTLET_REF_CACHE.to_string(),
                value: root.display().to_string(),
                expected: "an absolute directory OUTSIDE the git workspace (or `off`)".to_string(),
            });
        }
        Ok(Self::at(root, refresh))
    }

    pub fn from_env() -> Result<Self, DifferentialError> {
        Self::from_vars(|name| std::env::var(name).ok())
    }

    #[must_use]
    pub fn evidence(&self) -> RefCacheEvidence {
        RefCacheEvidence {
            enabled: self.root.is_some(),
            root: self.root.as_ref().map(|r| r.display().to_string()),
            refresh: self.refresh,
            schema: REF_CAPTURE_SCHEMA.to_string(),
            schema_version: REF_CAPTURE_SCHEMA_VERSION,
            disabled_reason: self.disabled_reason.clone(),
        }
    }

    fn version_dir(&self) -> Option<PathBuf> {
        self.root
            .as_ref()
            .map(|r| r.join(format!("v{REF_CAPTURE_SCHEMA_VERSION}")))
    }

    /// `<root>/v<N>/slots/<sanitized id>.json`.
    #[must_use]
    pub fn entry_path(&self, slot_id: &str) -> Option<PathBuf> {
        let sanitized: String = slot_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        self.version_dir()
            .map(|d| d.join("slots").join(format!("slot{sanitized}.json")))
    }

    fn blob_path(&self, sha256: &str) -> Option<PathBuf> {
        if !is_sha256(sha256) {
            return None;
        }
        self.version_dir()
            .map(|d| d.join("blobs").join(&sha256[..2]).join(sha256))
    }

    /// Load a matching clean capture (`None` on miss; corruption is a miss with detail). Fails
    /// closed (a miss) unless every declared entrypoint and every declared checkpoint has one
    /// valid observation, every blob matches its digest, and no blob holds a `pinned` payload.
    pub fn load(
        &self,
        slot: &GauntletSlot,
        key: &str,
        pinned: &PinnedPayloads,
    ) -> (Option<EngineCapture>, String) {
        let Some(path) = self.entry_path(&slot.id) else {
            return (None, "cache disabled".to_string());
        };
        if self.refresh {
            return (None, "refresh requested".to_string());
        }
        let raw = match fs::read(&path) {
            Ok(raw) => raw,
            Err(_) => return (None, "no entry".to_string()),
        };
        let entry: CachedReference = match serde_json::from_slice(&raw) {
            Ok(e) => e,
            Err(err) => return (None, format!("corrupt entry: {err}")),
        };
        if entry.schema != REF_CAPTURE_SCHEMA
            || entry.schema_version != REF_CAPTURE_SCHEMA_VERSION
            || entry.slot_id != slot.id
        {
            return (None, "entry schema / slot mismatch".to_string());
        }
        if entry.key != key {
            return (None, "stale entry (key changed)".to_string());
        }
        if !entry.completed
            || entry.entry_rcs.len() != slot.runs.len()
            || entry.entry_rcs.iter().any(|rc| *rc != 0)
        {
            return (None, "corrupt entry: not a clean capture".to_string());
        }
        let mut capture = EngineCapture {
            completed: true,
            entry_rcs: entry.entry_rcs.iter().map(|rc| Some(*rc)).collect(),
            wall_secs: entry.wall_secs,
            ..EngineCapture::default()
        };
        let read_blob = |path: &str, sha256: &str, bytes: u64| -> Result<Vec<u8>, String> {
            if is_never_captured(path) {
                return Err(format!("corrupt entry: persisted log {path}"));
            }
            if pinned.contains(sha256) {
                return Err(format!(
                    "corrupt entry: {path} persists a pinned payload blob {}",
                    &sha256[..sha256.len().min(16)]
                ));
            }
            let blob = self
                .blob_path(sha256)
                .ok_or_else(|| "corrupt entry: bad digest".to_string())?;
            match fs::read(&blob) {
                Ok(b) if b.len() as u64 == bytes && sha256_hex(&b) == sha256 => Ok(b),
                _ => Err(format!("corrupt blob for {path}")),
            }
        };
        for rec in &entry.outputs {
            if rec.digest_only {
                if is_never_captured(&rec.path) || !is_sha256(&rec.sha256) {
                    return (None, format!("corrupt digest-only record {}", rec.path));
                }
                capture
                    .outputs
                    .insert(rec.path.clone(), digest_only_marker(&rec.sha256, rec.bytes));
                continue;
            }
            match read_blob(&rec.path, &rec.sha256, rec.bytes) {
                Ok(bytes) => {
                    capture.outputs.insert(rec.path.clone(), bytes);
                }
                Err(e) => return (None, e),
            }
        }
        for rec in &entry.observables {
            let Some(k) = rec
                .path
                .strip_prefix(OBS_FILE_PREFIX)
                .and_then(|r| r.strip_suffix(".txt"))
                .and_then(|n| n.parse::<usize>().ok())
            else {
                return (None, "corrupt entry: observable path".to_string());
            };
            match read_blob(&rec.path, &rec.sha256, rec.bytes) {
                Ok(bytes) => {
                    if capture.observables.insert(k, bytes).is_some() {
                        return (None, format!("corrupt entry: observation {k} listed twice"));
                    }
                }
                Err(e) => return (None, e),
            }
        }
        for rec in &entry.checkpoints {
            let Some(id) = rec
                .path
                .strip_prefix(CHECKPOINT_FILE_PREFIX)
                .and_then(|r| r.strip_suffix(".txt"))
                .filter(|id| is_checkpoint_id(id))
            else {
                return (None, "corrupt entry: checkpoint path".to_string());
            };
            match read_blob(&rec.path, &rec.sha256, rec.bytes) {
                Ok(bytes) => {
                    if capture.checkpoints.insert(id.to_string(), bytes).is_some() {
                        return (None, format!("corrupt entry: checkpoint {id} listed twice"));
                    }
                }
                Err(e) => return (None, e),
            }
        }
        if let Some(inv) = &slot.sortseed_invariance {
            let Some(alt) = &entry.alt_sortseed else {
                return (
                    None,
                    "stale entry (missing alt sortseed capture)".to_string(),
                );
            };
            if alt.sortseed != inv.alternate_sortseed {
                return (
                    None,
                    format!(
                        "stale entry (alt sortseed {} != {})",
                        alt.sortseed, inv.alternate_sortseed
                    ),
                );
            }
            for rec in &alt.observables {
                let Some(k) = rec
                    .path
                    .strip_prefix(OBS_FILE_PREFIX)
                    .and_then(|r| r.strip_suffix(".txt"))
                    .and_then(|n| n.parse::<usize>().ok())
                else {
                    return (None, "corrupt entry: alt observable path".to_string());
                };
                match read_blob(&rec.path, &rec.sha256, rec.bytes) {
                    Ok(bytes) => {
                        if capture.alt_observables.insert(k, bytes).is_some() {
                            return (
                                None,
                                format!("corrupt entry: alt observation {k} listed twice"),
                            );
                        }
                    }
                    Err(e) => return (None, e),
                }
            }
            for rec in &alt.checkpoints {
                let Some(id) = rec
                    .path
                    .strip_prefix(CHECKPOINT_FILE_PREFIX)
                    .and_then(|r| r.strip_suffix(".txt"))
                    .filter(|id| is_checkpoint_id(id))
                else {
                    return (None, "corrupt entry: alt checkpoint path".to_string());
                };
                match read_blob(&rec.path, &rec.sha256, rec.bytes) {
                    Ok(bytes) => {
                        if capture
                            .alt_checkpoints
                            .insert(id.to_string(), bytes)
                            .is_some()
                        {
                            return (
                                None,
                                format!("corrupt entry: alt checkpoint {id} listed twice"),
                            );
                        }
                    }
                    Err(e) => return (None, e),
                }
            }
        }
        if let Some(problem) = observation_problem(slot, &capture) {
            return (None, format!("corrupt entry: {problem}"));
        }
        (Some(capture), "hit".to_string())
    }

    /// Persist a clean capture atomically (blobs first, entry last). Refuses an uncacheable one
    /// (including one lacking a valid observation for any declared entrypoint). An output whose
    /// bytes match a `pinned` payload (or that is already digest-only evidence) is recorded
    /// digest-only: its bytes are never written to a blob.
    pub fn store(
        &self,
        slot: &GauntletSlot,
        key: &str,
        capture: &EngineCapture,
        pinned: &PinnedPayloads,
    ) -> Result<(), String> {
        if let Some(reason) = uncacheable_reason(slot, capture) {
            return Err(format!("not cached: {reason}"));
        }
        let path = self
            .entry_path(&slot.id)
            .ok_or_else(|| "cache disabled".to_string())?;
        let mut outputs = Vec::new();
        let mut observables = Vec::new();
        let write_blob = |bytes: &[u8]| -> Result<String, String> {
            let sha = sha256_hex(bytes);
            let blob = self
                .blob_path(&sha)
                .ok_or_else(|| "bad digest".to_string())?;
            if fs::read(&blob).is_ok_and(|b| sha256_hex(&b) == sha) {
                return Ok(sha);
            }
            bundles::write_atomic(&blob, bytes).map_err(|e| e.to_string())?;
            Ok(sha)
        };
        for (p, bytes) in &capture.outputs {
            let (sha, len) = output_digest(bytes);
            if parse_digest_only(bytes).is_some() || pinned.contains(&sha) {
                outputs.push(CachedOutput {
                    path: p.clone(),
                    sha256: sha,
                    bytes: len,
                    digest_only: true,
                });
                continue;
            }
            let sha = write_blob(bytes)?;
            outputs.push(CachedOutput {
                path: p.clone(),
                sha256: sha,
                bytes: len,
                digest_only: false,
            });
        }
        for (k, bytes) in &capture.observables {
            if pinned.contains(&sha256_hex(bytes)) {
                return Err(format!(
                    "not cached: observation {k} matches a pinned payload digest"
                ));
            }
            let sha = write_blob(bytes)?;
            observables.push(OutputRecord {
                path: format!("{OBS_FILE_PREFIX}{k}.txt"),
                sha256: sha,
                bytes: bytes.len() as u64,
            });
        }
        let mut checkpoints = Vec::new();
        for (id, bytes) in &capture.checkpoints {
            if pinned.contains(&sha256_hex(bytes)) {
                return Err(format!(
                    "not cached: checkpoint {id} matches a pinned payload digest"
                ));
            }
            let sha = write_blob(bytes)?;
            checkpoints.push(OutputRecord {
                path: checkpoint_file(id),
                sha256: sha,
                bytes: bytes.len() as u64,
            });
        }
        let alt_sortseed = if let Some(inv) = &slot.sortseed_invariance {
            let mut alt_obs = Vec::new();
            for (k, bytes) in &capture.alt_observables {
                if pinned.contains(&sha256_hex(bytes)) {
                    return Err(format!(
                        "not cached: alt observation {k} matches a pinned payload digest"
                    ));
                }
                let sha = write_blob(bytes)?;
                alt_obs.push(OutputRecord {
                    path: format!("{OBS_FILE_PREFIX}{k}.txt"),
                    sha256: sha,
                    bytes: bytes.len() as u64,
                });
            }
            let mut alt_chks = Vec::new();
            for (id, bytes) in &capture.alt_checkpoints {
                if pinned.contains(&sha256_hex(bytes)) {
                    return Err(format!(
                        "not cached: alt checkpoint {id} matches a pinned payload digest"
                    ));
                }
                let sha = write_blob(bytes)?;
                alt_chks.push(OutputRecord {
                    path: checkpoint_file(id),
                    sha256: sha,
                    bytes: bytes.len() as u64,
                });
            }
            Some(CachedAltObservables {
                sortseed: inv.alternate_sortseed,
                observables: alt_obs,
                checkpoints: alt_chks,
            })
        } else {
            None
        };
        let entry = CachedReference {
            schema: REF_CAPTURE_SCHEMA.to_string(),
            schema_version: REF_CAPTURE_SCHEMA_VERSION,
            key: key.to_string(),
            slot_id: slot.id.clone(),
            entry_rcs: capture.entry_rcs.iter().map(|r| r.unwrap_or(-1)).collect(),
            completed: capture.completed,
            wall_secs: capture.wall_secs,
            outputs,
            observables,
            checkpoints,
            alt_sortseed,
        };
        let json = serde_json::to_vec_pretty(&entry).map_err(|e| e.to_string())?;
        bundles::write_atomic(&path, &json).map_err(|e| e.to_string())
    }
}

// ---------------------------------------------------------------------------------------------
// Report and fixed-denominator accounting
// ---------------------------------------------------------------------------------------------

/// Slot outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotStatus {
    Pass,
    Fail,
    Blocked,
}

/// One engine's evidence in the report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineEvidence {
    pub engine: GauntletEngine,
    pub completed: bool,
    pub timed_out: bool,
    pub entry_rcs: Vec<Option<i32>>,
    pub wall_secs: f64,
    pub outputs: Vec<OutputRecord>,
    pub error: Option<String>,
    /// Rustata console tail only (stata-se console output is never read).
    pub diagnostic_tail: Option<String>,
}

impl EngineEvidence {
    fn of(engine: GauntletEngine, c: &EngineCapture) -> Self {
        Self {
            engine,
            completed: c.completed,
            timed_out: c.timed_out,
            entry_rcs: c.entry_rcs.clone(),
            wall_secs: c.wall_secs,
            outputs: c
                .outputs
                .iter()
                .map(|(p, b)| {
                    let (sha256, bytes) = output_digest(b);
                    OutputRecord {
                        path: p.clone(),
                        sha256,
                        bytes,
                    }
                })
                .collect(),
            error: c.error.clone(),
            diagnostic_tail: c.diagnostic_tail.clone(),
        }
    }
}

/// One slot row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SlotReport {
    pub id: String,
    pub role: SlotRole,
    pub canary: bool,
    pub title: String,
    pub source: String,
    pub pinned_version: String,
    pub bundle_license: String,
    pub dependency_license: String,
    pub data_access: String,
    pub status: SlotStatus,
    pub blocker: Option<SlotBlocker>,
    pub exclusions: Vec<ExclusionHandling>,
    pub patches_applied: Vec<String>,
    pub provisioning: Option<String>,
    pub reference: Option<EngineEvidence>,
    pub candidate: Option<EngineEvidence>,
    pub reference_cache: Option<RefCacheProvenance>,
    pub checks: Vec<GauntletCheck>,
    pub tables_checked: usize,
    pub tables_passed: usize,
    pub figures_checked: usize,
    pub figures_passed: usize,
    pub observables_checked: usize,
    pub observables_passed: usize,
    pub failures: Vec<String>,
}

impl SlotReport {
    /// A row carrying the slot's identity and metadata, status `fail` until evaluated.
    #[must_use]
    pub fn new(slot: &GauntletSlot) -> Self {
        Self {
            id: slot.id.clone(),
            role: slot.role,
            canary: slot.canary,
            title: slot.title.clone(),
            source: slot.source.clone(),
            pinned_version: slot.pinned_version.clone(),
            bundle_license: slot.bundle_license.clone(),
            dependency_license: slot.dependency_license.clone(),
            data_access: slot.data_access.clone(),
            status: SlotStatus::Fail,
            blocker: slot.blocker.clone(),
            exclusions: slot.exclusion_handling.clone(),
            patches_applied: slot
                .patches
                .iter()
                .map(|p| {
                    format!(
                        "{}:{}-{} ({:?}: {})",
                        p.file, p.first_line, p.last_line, p.kind, p.reason
                    )
                })
                .collect(),
            provisioning: None,
            reference: None,
            candidate: None,
            reference_cache: None,
            checks: Vec::new(),
            tables_checked: 0,
            tables_passed: 0,
            figures_checked: 0,
            figures_passed: 0,
            observables_checked: 0,
            observables_passed: 0,
            failures: Vec::new(),
        }
    }

    /// Tally the checks and settle the status: `blocked` iff a blocker is recorded; else `pass`
    /// iff every check passed, at least one entrypoint rc check ran and at least one declared
    /// output requirement (`required` check) was satisfied; else `fail`.
    pub fn finish(&mut self) {
        let count = |kinds: &[&str], passed: bool| {
            self.checks
                .iter()
                .filter(|c| kinds.contains(&c.kind.as_str()) && (!passed || c.passed))
                .count()
        };
        self.tables_checked = count(&["table", "dataset"], false);
        self.tables_passed = count(&["table", "dataset"], true);
        self.figures_checked = count(&["figure"], false);
        self.figures_passed = count(&["figure"], true);
        // Terminal and checkpoint observations alike.
        self.observables_checked = count(&["observables", "checkpoint"], false);
        self.observables_passed = count(&["observables", "checkpoint"], true);
        for c in &self.checks {
            if !c.passed {
                self.failures
                    .push(bounded(format!("{} {}: {}", c.kind, c.path, c.detail)));
            }
        }
        let ran = self.checks.iter().any(|c| c.kind == "entrypoint_rc");
        let required = self.checks.iter().any(|c| c.kind == "required");
        if ran && !required && self.blocker.is_none() {
            self.failures.push(
                "required no output requirement was checked: an unverified slot never passes"
                    .to_string(),
            );
        }
        self.failures.sort();
        self.failures.dedup();
        self.status = if self.blocker.is_some() {
            SlotStatus::Blocked
        } else if ran && self.failures.is_empty() {
            SlotStatus::Pass
        } else {
            SlotStatus::Fail
        };
    }
}

/// The fixed-denominator scoreboard. Original, canary and reserve counts are SEPARATE.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scoreboard {
    pub original_total: usize,
    pub original_pass: usize,
    pub original_fail: usize,
    pub original_blocked: usize,
    pub canary_total: usize,
    pub canary_pass: usize,
    pub reserve_total: usize,
    pub reserve_pass: usize,
    pub reserve_fail: usize,
    pub reserve_blocked: usize,
}

impl Scoreboard {
    /// Tally rows. Totals are the FIXED denominators (20 / 5 / 3), never the row count.
    #[must_use]
    pub fn tally(rows: &[SlotReport]) -> Self {
        let mut s = Self {
            original_total: ORIGINAL_SLOTS,
            canary_total: CANARY_SLOTS,
            reserve_total: RESERVE_SLOTS,
            ..Self::default()
        };
        for row in rows {
            match (row.role, row.status) {
                (SlotRole::Original, SlotStatus::Pass) => {
                    s.original_pass += 1;
                    if row.canary {
                        s.canary_pass += 1;
                    }
                }
                (SlotRole::Original, SlotStatus::Fail) => s.original_fail += 1,
                (SlotRole::Original, SlotStatus::Blocked) => s.original_blocked += 1,
                (SlotRole::Reserve, SlotStatus::Pass) => s.reserve_pass += 1,
                (SlotRole::Reserve, SlotStatus::Fail) => s.reserve_fail += 1,
                (SlotRole::Reserve, SlotStatus::Blocked) => s.reserve_blocked += 1,
            }
        }
        s
    }

    /// `original_pass/20 · original_blocked/20 · canary_pass/5 · reserve_pass/3`.
    #[must_use]
    pub fn headline(&self) -> String {
        format!(
            "original_pass {}/{} · original_blocked {}/{} · canary_pass {}/{} · reserve_pass {}/{}",
            self.original_pass,
            self.original_total,
            self.original_blocked,
            self.original_total,
            self.canary_pass,
            self.canary_total,
            self.reserve_pass,
            self.reserve_total
        )
    }
}

/// The gauntlet report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GauntletReport {
    pub schema: String,
    pub schema_version: u32,
    pub generated_at_utc: String,
    pub roster_schema_version: u32,
    pub frozen_roster_version: u32,
    pub frozen_roster_sha256: String,
    pub git: GitEvidence,
    pub release_binary: ReleaseBinaryEvidence,
    pub release_binary_sha256_after_run: String,
    pub engine_threads_per_capture: usize,
    pub parity_jobs: usize,
    pub mode: String,
    pub stata_se: Option<StataSeIdentity>,
    pub reference_cache: RefCacheEvidence,
    pub rtol: f64,
    pub atol: f64,
    pub filtered: bool,
    pub filter_tokens: Vec<String>,
    /// True only for an unfiltered run covering all 20 originals and 3 reserves.
    pub full_denominator: bool,
    pub slots: Vec<SlotReport>,
    pub scoreboard: Scoreboard,
}

impl GauntletReport {
    /// Every accounting / provenance violation (empty = a well-formed report). Fail closed.
    #[must_use]
    pub fn problems(&self) -> Vec<String> {
        let mut p = Vec::new();
        if self.schema != REPORT_SCHEMA || self.schema_version != REPORT_SCHEMA_VERSION {
            p.push("report schema".to_string());
        }
        if self.engine_threads_per_capture != ENGINE_THREADS_PER_CAPTURE {
            p.push(format!(
                "engine_threads_per_capture {} (must be {ENGINE_THREADS_PER_CAPTURE})",
                self.engine_threads_per_capture
            ));
        }
        if self.release_binary.sha256 != self.release_binary_sha256_after_run {
            p.push("release binary changed during the run".to_string());
        }
        if !self.release_binary.fresh {
            p.push(format!(
                "release binary is stale: {:?}",
                self.release_binary.stale_inputs
            ));
        }
        let recomputed = Scoreboard::tally(&self.slots);
        if recomputed != self.scoreboard {
            p.push(format!(
                "scoreboard {:?} does not match the rows {:?}",
                self.scoreboard, recomputed
            ));
        }
        let ids: Vec<&str> = self.slots.iter().map(|s| s.id.as_str()).collect();
        let mut unique = ids.clone();
        unique.sort_unstable();
        unique.dedup();
        if unique.len() != ids.len() {
            p.push(format!("duplicate slot rows {ids:?}"));
        }
        let known: BTreeSet<&str> = ORIGINAL_IDS.iter().chain(&RESERVE_IDS).copied().collect();
        for id in &ids {
            if !known.contains(id) {
                p.push(format!("unknown slot row {id}"));
            }
        }
        let full: Vec<&str> = ORIGINAL_IDS.iter().chain(&RESERVE_IDS).copied().collect();
        let covers_all = ids == full;
        if self.full_denominator && (self.filtered || !covers_all) {
            p.push("a filtered / partial report claims the full denominator".to_string());
        }
        if !self.filtered && !covers_all {
            p.push(format!(
                "unfiltered report must carry exactly the 20 originals + 3 reserves in order (got {ids:?})"
            ));
        }
        for row in &self.slots {
            let want_role = if row.id.starts_with('R') {
                SlotRole::Reserve
            } else {
                SlotRole::Original
            };
            if row.role != want_role {
                p.push(format!("{}: role {:?}", row.id, row.role));
            }
            if row.canary != CANARY_IDS.contains(&row.id.as_str()) {
                p.push(format!("{}: canary flag", row.id));
            }
            for (field, v) in [
                ("bundle_license", &row.bundle_license),
                ("dependency_license", &row.dependency_license),
                ("data_access", &row.data_access),
            ] {
                if v.trim().is_empty() {
                    p.push(format!("{}: empty {field}", row.id));
                }
            }
            match row.status {
                SlotStatus::Pass => {
                    if row.blocker.is_some() {
                        p.push(format!("{}: pass with a blocker", row.id));
                    }
                    if row.checks.iter().any(|c| !c.passed) || !row.failures.is_empty() {
                        p.push(format!("{}: pass with failing checks", row.id));
                    }
                    if !row.checks.iter().any(|c| c.kind == "entrypoint_rc") {
                        p.push(format!("{}: pass without any executed entrypoint", row.id));
                    }
                    if !row.checks.iter().any(|c| c.kind == "required" && c.passed) {
                        p.push(format!(
                            "{}: pass without a satisfied output requirement",
                            row.id
                        ));
                    }
                }
                SlotStatus::Blocked => {
                    if row
                        .blocker
                        .as_ref()
                        .is_none_or(|b| b.root_cause.trim().is_empty() || b.line == 0)
                    {
                        p.push(format!("{}: blocked without root cause + line", row.id));
                    }
                }
                SlotStatus::Fail => {
                    if row.failures.is_empty() {
                        p.push(format!("{}: fail without a recorded failure", row.id));
                    }
                }
            }
        }
        p
    }
}

/// Render the Markdown report.
#[must_use]
pub fn render_markdown(report: &GauntletReport) -> String {
    let s = &report.scoreboard;
    let mut md = String::new();
    let _ = writeln!(md, "# Papers 11–30 fixed-denominator gauntlet (AIE-106)\n");
    let _ = writeln!(md, "**{}**\n", s.headline());
    let _ = writeln!(
        md,
        "- original: pass {} · fail {} · blocked {} (of {})",
        s.original_pass, s.original_fail, s.original_blocked, s.original_total
    );
    let _ = writeln!(
        md,
        "- canaries: pass {} of {}",
        s.canary_pass, s.canary_total
    );
    let _ = writeln!(
        md,
        "- reserves: pass {} · fail {} · blocked {} (of {}; never substituted into the original denominator)",
        s.reserve_pass, s.reserve_fail, s.reserve_blocked, s.reserve_total
    );
    let _ = writeln!(md, "- generated: {}", report.generated_at_utc);
    let _ = writeln!(
        md,
        "- git: `{}` (clean: {})",
        report.git.sha, report.git.clean
    );
    let _ = writeln!(
        md,
        "- release binary: `{}` sha256 `{}` (fresh: {}, after run `{}`)",
        report.release_binary.path,
        report.release_binary.sha256,
        report.release_binary.fresh,
        report.release_binary_sha256_after_run
    );
    let _ = writeln!(
        md,
        "- engine_threads_per_capture: {} · parity jobs: {} · mode: {}",
        report.engine_threads_per_capture, report.parity_jobs, report.mode
    );
    let _ = writeln!(
        md,
        "- tolerance: rtol {} · atol {} · filtered: {} {:?} · full denominator: {}",
        report.rtol, report.atol, report.filtered, report.filter_tokens, report.full_denominator
    );
    if let Some(id) = &report.stata_se {
        let _ = writeln!(md, "- stata-se: {} (`{}`)", id.version, id.sha256);
    }
    let _ = writeln!(
        md,
        "- reference cache: {}",
        report.reference_cache.root.as_deref().unwrap_or("disabled")
    );
    let _ = writeln!(
        md,
        "\n| Slot | Canary | Status | Tables | Figures | e()/r() obs | Required | Ref cache | Licenses (bundle / dependency) | Data access | Blocker / first failure |"
    );
    let _ = writeln!(md, "|---|---|---|---|---|---|---|---|---|---|---|");
    for row in &report.slots {
        let required = row.checks.iter().filter(|c| c.kind == "required");
        let (required_passed, required_total) =
            required.fold((0, 0), |(p, t), c| (p + usize::from(c.passed), t + 1));
        let note = row.blocker.as_ref().map_or_else(
            || row.failures.first().cloned().unwrap_or_default(),
            |b| format!("{:?} at {}:{} — {}", b.kind, b.file, b.line, b.root_cause),
        );
        let _ = writeln!(
            md,
            "| {} {} | {} | **{:?}** | {}/{} | {}/{} | {}/{} | {}/{} | {} | {} / {} | {} | {} |",
            row.id,
            cell(&row.title),
            if row.canary { "yes" } else { "" },
            row.status,
            row.tables_passed,
            row.tables_checked,
            row.figures_passed,
            row.figures_checked,
            row.observables_passed,
            row.observables_checked,
            required_passed,
            required_total,
            row.reference_cache
                .as_ref()
                .map_or("—", |c| c.status.as_str()),
            cell(&row.bundle_license),
            cell(&row.dependency_license),
            cell(&row.data_access),
            cell(&note.chars().take(300).collect::<String>())
        );
    }
    let _ = writeln!(md, "\n## Per-slot detail\n");
    for row in &report.slots {
        let _ = writeln!(md, "### {} — {:?}\n", row.id, row.status);
        let _ = writeln!(md, "- source: {} ({})", row.source, row.pinned_version);
        for ex in &row.exclusions {
            let _ = writeln!(
                md,
                "- exclusion {}: {:?} — {}",
                ex.exclusion_index, ex.handling, ex.provenance
            );
        }
        for p in &row.patches_applied {
            let _ = writeln!(md, "- patch: {}", cell(p));
        }
        for (label, ev) in [("stata-se", &row.reference), ("rustata", &row.candidate)] {
            if let Some(ev) = ev {
                let _ = writeln!(
                    md,
                    "- {label}: completed {} · rcs {:?} · {:.1}s · {} outputs{}",
                    ev.completed,
                    ev.entry_rcs,
                    ev.wall_secs,
                    ev.outputs.len(),
                    ev.error
                        .as_ref()
                        .map_or_else(String::new, |e| format!(" · error: {}", cell(e)))
                );
            }
        }
        for f in row.failures.iter().take(12) {
            let _ = writeln!(md, "- FAIL {}", cell(f));
        }
        if row.failures.len() > 12 {
            let _ = writeln!(
                md,
                "- … {} more failures in the JSON report",
                row.failures.len() - 12
            );
        }
        md.push('\n');
    }
    md
}

fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ")
}

/// Write `<target>/gauntlet-papers-11-30.{json,md}` atomically; returns both paths.
pub fn write_report(
    report: &GauntletReport,
    target_dir: &Path,
) -> Result<(PathBuf, PathBuf), DifferentialError> {
    let json = target_dir.join(format!("{REPORT_STEM}.json"));
    let md = target_dir.join(format!("{REPORT_STEM}.md"));
    bundles::write_atomic(&json, &serde_json::to_vec_pretty(report)?)?;
    bundles::write_atomic(&md, render_markdown(report).as_bytes())?;
    Ok((json, md))
}

// ---------------------------------------------------------------------------------------------
// Settings and the live run
// ---------------------------------------------------------------------------------------------

/// Parse `RUSTATA_GAUNTLET_FILTER` (`#12,R1`, `12`, `r1`) into canonical slot ids.
pub fn parse_filter(raw: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for token in raw.split(',').map(str::trim).filter(|t| !t.is_empty()) {
        let id = if let Some(n) = token.strip_prefix('#') {
            format!("#{n}")
        } else if token.chars().all(|c| c.is_ascii_digit()) {
            format!("#{token}")
        } else {
            token.to_ascii_uppercase()
        };
        if !ORIGINAL_IDS.contains(&id.as_str()) && !RESERVE_IDS.contains(&id.as_str()) {
            return Err(format!("unknown gauntlet slot {token:?}"));
        }
        if !out.contains(&id) {
            out.push(id);
        }
    }
    if out.is_empty() {
        return Err("empty gauntlet filter".to_string());
    }
    Ok(out)
}

/// Inputs of one live gauntlet run.
pub struct GauntletRun<'a> {
    pub roster: &'a GauntletRoster,
    pub cache_root: PathBuf,
    pub binaries: GauntletBinaries,
    pub ref_cache: GauntletRefCache,
    pub stata_identity: Result<StataSeIdentity, String>,
    pub release_binary: ReleaseBinaryEvidence,
    pub git: GitEvidence,
    pub jobs: usize,
    pub filter: Option<Vec<String>>,
    /// Where the full Rustata console capture of each slot is written (gitignored target
    /// directory; Rustata output only, never a Stata log).
    pub diagnostics_dir: Option<PathBuf>,
}

fn run_slot(run: &GauntletRun<'_>, slot: &GauntletSlot, slots: &EngineSlots) -> SlotReport {
    let mut row = SlotReport::new(slot);
    let started = Instant::now();
    // Staging is a pure function of pinned inputs (every deposit file, archive member set,
    // patch and dependency file is verified against its SHA-256 pin before an engine runs), so
    // the key covers the slot metadata, the pinned dependency packages, the harness and the
    // stata-se identity; a drifted input fails staging closed instead of reusing a capture.
    let key_components = || -> Result<RefCacheKeyComponents, String> {
        let identity = run.stata_identity.clone()?;
        let dependency_packages = slot
            .dependencies
            .iter()
            .map(|name| {
                run.roster
                    .package(name)
                    .cloned()
                    .ok_or_else(|| format!("unknown dependency {name}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(RefCacheKeyComponents {
            schema: REF_CAPTURE_SCHEMA.to_string(),
            schema_version: REF_CAPTURE_SCHEMA_VERSION,
            slot_id: slot.id.clone(),
            slot_metadata_sha256: crate::report::ref_cache::canonical_sha256(slot)
                .map_err(|e| e.to_string())?,
            dependency_packages,
            harness_sha256: sha256_hex(harness_script(slot).as_bytes()),
            stata_se: identity,
        })
    };
    let key = key_components().and_then(|c| c.key().map_err(|e| e.to_string()));
    let pinned = run.roster.pinned_payloads();
    let (cached, cache_detail) = match &key {
        Ok(k) => run.ref_cache.load(slot, k, &pinned),
        Err(e) => (None, format!("no key: {e}")),
    };
    let (reference, provenance) = match cached {
        Some(capture) => (
            capture,
            RefCacheProvenance {
                status: "hit".to_string(),
                key_prefix: key.as_ref().ok().map(|k| k[..16].to_string()),
                persisted: None,
                detail: cache_detail,
            },
        ),
        None => {
            let (mut capture, tree) = slots.run(|| {
                run_engine(
                    GauntletEngine::StataSe,
                    run.roster,
                    slot,
                    &run.cache_root,
                    &run.binaries,
                )
            });
            if let Some(inv) = &slot.sortseed_invariance
                && capture.all_ok(slot.runs.len())
            {
                let (alt, _) = slots.run(|| {
                    run_engine_with_sortseed(
                        GauntletEngine::StataSe,
                        run.roster,
                        slot,
                        &run.cache_root,
                        &run.binaries,
                        Some(inv.alternate_sortseed),
                    )
                });
                if alt.all_ok(slot.runs.len()) {
                    capture.alt_observables = alt.observables;
                    capture.alt_checkpoints = alt.checkpoints;
                }
            }
            // Never persist bytes of a pinned payload or of any staged input.
            let pinned = match &tree {
                Some(tree) => pinned.clone().with_staged(tree),
                None => pinned.clone(),
            };
            let persisted = match (&key, run.ref_cache.root.is_some()) {
                (Ok(k), true) => Some(run.ref_cache.store(slot, k, &capture, &pinned)),
                _ => None,
            };
            let status = if run.ref_cache.root.is_none() || key.is_err() {
                "disabled"
            } else if run.ref_cache.refresh {
                "refreshed"
            } else {
                "miss"
            };
            (
                capture,
                RefCacheProvenance {
                    status: status.to_string(),
                    key_prefix: key.as_ref().ok().map(|k| k[..16].to_string()),
                    persisted: persisted.as_ref().map(Result::is_ok),
                    detail: match persisted {
                        Some(Err(e)) => format!("{cache_detail}; {e}"),
                        _ => cache_detail,
                    },
                },
            )
        }
    };
    let (candidate, _) = slots.run(|| {
        run_engine(
            GauntletEngine::Rustata,
            run.roster,
            slot,
            &run.cache_root,
            &run.binaries,
        )
    });
    row.checks = evaluate_slot(slot, &reference, &candidate);
    if !reference.all_ok(slot.runs.len()) {
        row.failures.push(format!(
            "stata-se reference did not run cleanly (rcs {:?}, completed {}{})",
            reference.entry_rcs,
            reference.completed,
            reference
                .error
                .as_ref()
                .map_or_else(String::new, |e| format!(", {e}"))
        ));
    }
    row.reference = Some(EngineEvidence::of(GauntletEngine::StataSe, &reference));
    row.candidate = Some(EngineEvidence::of(GauntletEngine::Rustata, &candidate));
    if let (Some(dir), Some(full)) = (&run.diagnostics_dir, &candidate.diagnostic_full) {
        let name: String = slot
            .id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect();
        let _ = bundles::write_atomic(&dir.join(format!("slot{name}.rustata.txt")), full);
    }
    row.reference_cache = Some(provenance);
    row.finish();
    eprintln!(
        "[gauntlet] {} {:?} ({:.1}s; tables {}/{}, figures {}/{}, obs {}/{}; ref cache {})",
        slot.id,
        row.status,
        started.elapsed().as_secs_f64(),
        row.tables_passed,
        row.tables_checked,
        row.figures_passed,
        row.figures_checked,
        row.observables_passed,
        row.observables_checked,
        row.reference_cache
            .as_ref()
            .map_or("—", |c| c.status.as_str())
    );
    row
}

/// Provision every selected slot (serial, paced), then run them `jobs` at a time and assemble
/// the report. A slot that cannot be provisioned is reported `fail` (or `blocked` when its
/// recorded blocker is an upstream download) — never dropped.
pub fn run_gauntlet(run: &GauntletRun<'_>) -> GauntletReport {
    let selected: Vec<&GauntletSlot> = match &run.filter {
        None => run.roster.slots.iter().collect(),
        Some(ids) => run
            .roster
            .slots
            .iter()
            .filter(|s| ids.contains(&s.id))
            .collect(),
    };
    let mut pacer = Pacer::new(bundles::DATAVERSE_PACING);
    let mut provisioned: BTreeMap<String, Result<ProvisionSummary, String>> = BTreeMap::new();
    for slot in &selected {
        let res = provision_slot(run.roster, slot, &run.cache_root, &mut pacer, |m| {
            eprintln!("[gauntlet] {} provision: {m}", slot.id);
        })
        .map_err(|e| e.to_string());
        provisioned.insert(slot.id.clone(), res);
    }
    let jobs = run.jobs.clamp(1, crate::report::MAX_PARITY_JOBS);
    let slots = EngineSlots::new(jobs);
    let rows = execute_ordered(&selected, jobs, |slot| match &provisioned[&slot.id] {
        Ok(summary) => {
            let mut row = run_slot(run, slot, &slots);
            row.provisioning = Some(format!(
                "verified {} · downloaded {} · dependency files {}",
                summary.verified, summary.downloaded, summary.dependency_files
            ));
            row
        }
        Err(err) => {
            let mut row = SlotReport::new(slot);
            row.provisioning = Some(format!("provisioning failed: {err}"));
            row.failures
                .push(format!("provisioning failed (fail closed): {err}"));
            row.finish();
            row
        }
    });
    let filtered = run.filter.is_some();
    let mut report = GauntletReport {
        schema: REPORT_SCHEMA.to_string(),
        schema_version: REPORT_SCHEMA_VERSION,
        generated_at_utc: bundles::utc_timestamp_now(),
        roster_schema_version: run.roster.schema_version,
        frozen_roster_version: run.roster.frozen_roster_version,
        frozen_roster_sha256: run.roster.frozen_roster_sha256.clone(),
        git: run.git.clone(),
        release_binary: run.release_binary.clone(),
        release_binary_sha256_after_run: fs::read(&run.binaries.rustata_release)
            .map(|b| sha256_hex(&b))
            .unwrap_or_else(|e| format!("unreadable: {e}")),
        engine_threads_per_capture: ENGINE_THREADS_PER_CAPTURE,
        parity_jobs: jobs,
        mode: "parity (fast 1-pass, no benchmark reps)".to_string(),
        stata_se: run.stata_identity.as_ref().ok().cloned(),
        reference_cache: run.ref_cache.evidence(),
        rtol: run.roster.denominator_policy.rtol,
        atol: run.roster.denominator_policy.atol,
        filtered,
        filter_tokens: run.filter.clone().unwrap_or_default(),
        full_denominator: false,
        slots: rows,
        scoreboard: Scoreboard::default(),
    };
    report.full_denominator = !filtered
        && report
            .slots
            .iter()
            .map(|s| s.id.as_str())
            .eq(ORIGINAL_IDS.iter().chain(&RESERVE_IDS).copied());
    report.scoreboard = Scoreboard::tally(&report.slots);
    report
}
