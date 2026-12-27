//! Replication-corpus seam for the workflow denominator.
//!
//! Vocabulary follows the root `GLOSSARY.md`: a **replication corpus** of **replication
//! bundles** (one persistent DOI each), each exposing **replication workflows** with **data
//! inputs**, **Stata dependency packages**, a **bundle license** and **source access terms**.
//! The **workflow denominator** (5 W2 + 5 W3 workflows, at least 2 W3 slots reserved for Mata) is
//! selected from the pre-registered queue in `candidates_frozen.json` before any Rustata result
//! is observed.
//!
//! This module provides:
//!
//! - typed views of `tests/replication_bundles/{candidates_frozen,manifest,denominator_log}.json`
//!   that preserve every frozen field (unknown fields are rejected);
//! - [`provision_bundle_cache`], the ONLY code path that may touch the network: anonymous
//!   HTTP 200 GETs (`?format=original` for tabular-ingested Stata files), Content-Type and
//!   magic-byte validation that rejects HTML/JSON guestbook or error pages, SHA-256 + byte-length
//!   pins, polite strictly serial 2.5 s pacing, and atomic writes into the untracked
//!   `.rustata-corpus-cache/`;
//! - [`stage_workflow_case`], which fails closed (never downloads) when the cache is missing or a
//!   pinned file is absent or corrupt, and builds a bwrap-confined `DiffCase` holding ONLY the
//!   declared inputs (allowlisted ZIP members, hash-pinned dependency `.ado` files under
//!   `ado/ssc`, and never a pre-shipped deposit output), with at most the single declared root
//!   normalization or the declared Option 2 wrapper;
//! - [`verify_workflow_observables`], [`select_workflow_denominator`] and
//!   [`qualify_frozen_candidates`] for the stata-se qualification and the parity
//!   suites.
//!
//! Only the three files in [`TRACKED_BUNDLE_METADATA`] may ever be tracked under
//! [`BUNDLES_DIR`] (enforced by `.githooks/pre-push`); downloaded data, dependency `.ado` files
//! and outputs stay in the gitignored cache or in per-run staging directories.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::DifferentialEngine;
use crate::DifferentialError;
use crate::clean_room::{sha256_hex, validate_case};
use crate::compare::{
    ParityMismatch, compare_csv_bytes, compare_dta_bytes, compare_text_table_bytes,
    compare_xlsx_bytes,
};
use crate::driver::safe_fs;
use crate::schema::{
    CapturedRun, DEFAULT_OBSERVATION_MARKER, DiffCase, OutputDecoder, ScalarValue,
};

/// Tracked bundle metadata directory (relative to the workspace root).
pub const BUNDLES_DIR: &str = "tests/replication_bundles";
/// Untracked local cache for downloaded bundle payloads (relative to the workspace root).
pub const CORPUS_CACHE_DIR: &str = ".rustata-corpus-cache";
/// The only files that may be tracked under [`BUNDLES_DIR`].
pub const TRACKED_BUNDLE_METADATA: [&str; 3] = [
    "candidates_frozen.json",
    "manifest.json",
    "denominator_log.json",
];
/// Pre-registered, ordered candidate queue (frozen before any engine execution).
pub const CANDIDATES_FROZEN_FILE: &str = "candidates_frozen.json";
/// Locked workflow denominator (5 W2 + 5 W3).
pub const MANIFEST_FILE: &str = "manifest.json";
/// Outcome of every frozen candidate (executed or predicted blocked).
pub const DENOMINATOR_LOG_FILE: &str = "denominator_log.json";

/// Authoritative freeze commit of `candidates_frozen.json`: the append-only
/// `targeted_mata_ado_supplement` freeze (#26+), committed before any engine ran #26+.
pub const CANDIDATES_FROZEN_COMMIT: &str = "f71b419563de9a19369b0b325b6a09e377edefef";
/// SHA-256 of `candidates_frozen.json` at [`CANDIDATES_FROZEN_COMMIT`].
pub const CANDIDATES_FROZEN_SHA256: &str =
    "b1a321f4fb1a21aba34034b0587a7d7fa18be866c5b767a0745db164483ff2fc";
/// Initial freeze commit (candidates #1-#25), frozen before any stata-se / rustata execution.
pub const INITIAL_FREEZE_COMMIT: &str = "ab05bbcccccacc477f5b326e5baa888fd4d93c06";
/// SHA-256 of `candidates_frozen.json` at [`INITIAL_FREEZE_COMMIT`].
pub const INITIAL_FREEZE_SHA256: &str =
    "1ddc16696ba02ae2ad32921ef0f6e4d2d8508c5d6161d672044cc5e38293a0e9";
/// Candidates in the queue at [`INITIAL_FREEZE_COMMIT`].
pub const INITIAL_FREEZE_CANDIDATES: usize = 25;
/// Candidate queues admitted by the frozen selection procedure.
pub const FROZEN_QUEUES: [&str; 3] = ["primary", "fallback", "targeted_mata_ado_supplement"];

/// Opt-in switch for the heavy live replication-bundle suites (`RUSTATA_BUNDLES=1`).
pub const ENV_BUNDLES: &str = "RUSTATA_BUNDLES";
/// Placeholder for the absolute staging root in frozen root normalizations / wrappers.
pub const STAGE_PLACEHOLDER: &str = "{STAGE}";
/// Harness global holding the absolute staging root (set on the first harness line, while the
/// working directory is the bwrap `--chdir` staging root, so both engines expand `{STAGE}` to
/// the same absolute path at run time and the normalized bytes stay hash-stable).
pub const STAGE_ROOT_GLOBAL: &str = "RUSTATA_STAGE_ROOT";
/// Rendering of [`STAGE_PLACEHOLDER`] inside normalized lines.
pub const STAGE_ROOT_REFERENCE: &str = "${RUSTATA_STAGE_ROOT}";
/// Bundle licenses admitted to the replication corpus.
pub const PERMITTED_BUNDLE_LICENSES: [&str; 3] = ["CC0 1.0", "CC-BY-4.0", "MIT"];
/// W2 slots in the workflow denominator.
pub const W2_SLOTS: usize = 5;
/// W3 slots in the workflow denominator.
pub const W3_SLOTS: usize = 5;
/// W3 slots reserved for Mata-exercising workflows (non-empty `expected_mata_functions`).
pub const W3_MATA_RESERVED_MIN: usize = 2;
/// Minimum spacing between network requests (Harvard Dataverse WAF politeness).
pub const DATAVERSE_PACING: Duration = Duration::from_millis(2500);
/// Schema identifier of `manifest.json`.
pub const MANIFEST_SCHEMA: &str = "rustata.replication_manifest";
/// Schema identifier of `denominator_log.json`.
pub const DENOMINATOR_LOG_SCHEMA: &str = "rustata.replication_denominator_log";
/// Schema version shared by `manifest.json` and `denominator_log.json`.
pub const PHASE2_SCHEMA_VERSION: u32 = 1;
/// Terminal estimation results captured at the end of every locked workflow.
pub const TERMINAL_ESTIMATION_SCALARS: [&str; 3] = ["e(cmd)", "e(depvar)", "e(N)"];
/// Terminal coefficient vector captured at the end of every locked workflow.
pub const TERMINAL_ESTIMATION_MATRICES: [&str; 1] = ["e(b)"];
/// User agent for anonymous corpus downloads (generic; carries no personal or project details).
pub const PROVISIONER_USER_AGENT: &str = "replication-corpus-provisioner/1.0";
const MAX_DOWNLOAD_BYTES: u64 = 64 * 1024 * 1024;

/// Denominator-log outcome labels (blocker taxonomy of `candidates_frozen.json` plus the
/// explicit Phase 2 observation labels).
pub mod outcome {
    pub const QUALIFIED_W2: &str = "qualified_w2";
    pub const QUALIFIED_W3_ADO: &str = "qualified_w3_ado";
    pub const QUALIFIED_W3_ADO_MATA: &str = "qualified_w3_ado_mata";
    pub const STATA_RUNTIME_EXCEEDED_120S: &str = "stata_runtime_exceeded_120s";
    pub const STATA_RUNTIME_EXCEEDED_300S: &str = "stata_runtime_exceeded_300s";
    pub const STATA_REFERENCE_ERROR: &str = "stata_reference_error";
    pub const CLEAN_ROOM_STATIC_REJECTION: &str = "clean_room_static_rejection";
    pub const EXPECTED_OUTPUT_NOT_PRODUCED: &str = "expected_output_not_produced";
    pub const EXPECTED_OUTPUT_UNDECODABLE: &str = "expected_output_undecodable";
    pub const NOT_EXECUTED_STRATUM_FILLED: &str = "not_executed_stratum_slots_filled";
    pub const NOT_EXECUTED_W3_RESERVED_FOR_MATA: &str = "not_executed_w3_slots_reserved_for_mata";

    /// Labels recorded only by the Phase 2 qualification (not in the frozen taxonomy).
    pub const PHASE2_LABELS: [&str; 6] = [
        STATA_RUNTIME_EXCEEDED_300S,
        EXPECTED_OUTPUT_NOT_PRODUCED,
        EXPECTED_OUTPUT_UNDECODABLE,
        NOT_EXECUTED_STRATUM_FILLED,
        NOT_EXECUTED_W3_RESERVED_FOR_MATA,
        "stata_runtime_exceeded_declared_timeout",
    ];
}

// ---------------------------------------------------------------------------------------------
// Workspace paths
// ---------------------------------------------------------------------------------------------

/// Workspace root (two levels above this crate).
#[must_use]
pub fn workspace_root() -> PathBuf {
    let crate_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    crate_dir
        .parent()
        .and_then(Path::parent)
        .map_or(crate_dir.clone(), Path::to_path_buf)
}

/// Override for the corpus cache location (e.g. a shared, already provisioned cache reused by
/// a worktree: live runs never download).
pub const ENV_CORPUS_CACHE: &str = "RUSTATA_CORPUS_CACHE";

/// Untracked corpus cache directory (`RUSTATA_CORPUS_CACHE`, else
/// `<workspace>/.rustata-corpus-cache`).
#[must_use]
pub fn corpus_cache_dir() -> PathBuf {
    std::env::var_os(ENV_CORPUS_CACHE)
        .filter(|v| !v.is_empty())
        .map_or_else(|| workspace_root().join(CORPUS_CACHE_DIR), PathBuf::from)
}

/// Tracked bundle metadata directory.
#[must_use]
pub fn bundles_dir() -> PathBuf {
    workspace_root().join(BUNDLES_DIR)
}

/// `true` when `RUSTATA_BUNDLES=1` opts into the heavy live replication-bundle suites.
#[must_use]
pub fn bundles_enabled() -> bool {
    std::env::var(ENV_BUNDLES).is_ok_and(|v| v.trim() == "1")
}

fn corpus_err(message: impl Into<String>) -> DifferentialError {
    DifferentialError::InvalidCase(message.into())
}

// ---------------------------------------------------------------------------------------------
// candidates_frozen.json (typed, every field preserved)
// ---------------------------------------------------------------------------------------------

/// `candidates_frozen.json`: the pre-registered, ordered replication-workflow queue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CandidatesFrozen {
    pub schema: String,
    pub schema_version: u32,
    pub ticket: String,
    pub description: String,
    pub frozen_before_engine_execution: bool,
    pub engine_executions_before_freeze: EngineExecutions,
    pub glossary_terms: BTreeMap<String, String>,
    pub admission_policy: AdmissionPolicy,
    pub selection_protocol: SelectionProtocol,
    pub field_notes: BTreeMap<String, String>,
    pub policy_updates: Vec<Value>,
    pub protocol_amendments: Vec<Value>,
    pub frozen_at: String,
    pub excluded_probed_dois: Vec<ExcludedProbe>,
    pub pinned_stata_dependency_packages: BTreeMap<String, PinnedDependencyPackage>,
    pub candidates: Vec<FrozenCandidate>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EngineExecutions {
    pub stata_se: u32,
    pub rustata: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdmissionPolicy {
    pub persistent_doi_required: bool,
    pub doi_less_sources_allowed: bool,
    pub permitted_bundle_licenses: Vec<String>,
    pub source_access_terms_required: String,
    pub tabular_ingested_stata_files: String,
    pub content_validation: Vec<String>,
    pub max_deposit_bytes: u64,
    pub fallback_batch_source_dataverses: Vec<String>,
    pub static_clean_room_screen_required: String,
    pub targeted_supplement_sources: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectionProtocol {
    pub quota: Quota,
    pub procedure: String,
    pub stratum_is_frozen: String,
    pub fallback_batch_order_rule: String,
    pub execution_limits: ExecutionLimits,
    pub permitted_path_normalization: String,
    pub adopath: String,
    pub blocker_taxonomy: Vec<String>,
    pub strata: BTreeMap<String, String>,
    pub entrypoint_rule: String,
    pub stata_dependency_packages_rule: String,
    pub blocker_taxonomy_notes: BTreeMap<String, String>,
}

/// Workflow-denominator quota (exact 5 W2 + 5 W3, >= 2 W3 Mata, 10 distinct DOIs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quota {
    #[serde(rename = "W2")]
    pub w2: usize,
    #[serde(rename = "W3")]
    pub w3: usize,
    #[serde(rename = "W3_mata_reserved_min")]
    pub w3_mata_reserved_min: usize,
    pub distinct_dois: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutionLimits {
    pub timeout_seconds: u64,
    pub network: String,
    pub staging: String,
    pub timeout_policy: String,
}

/// Deposit screened before the freeze but not queued.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExcludedProbe {
    pub doi: String,
    pub reason: String,
    pub predicted_blockers: Vec<String>,
    pub evidence: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stratum_if_admitted: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate_entrypoint: Option<String>,
}

/// Hash-pinned third-party Stata dependency package (fetched at provisioning time, never
/// committed).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinnedDependencyPackage {
    pub name: String,
    pub source_repository: String,
    pub package_manifest_url: String,
    pub version: String,
    pub distribution_date: String,
    pub authors: String,
    pub license: String,
    pub transport_note: String,
    pub contains_mata: bool,
    pub rustata_builtin: bool,
    pub bundled_in_deposit: bool,
    pub files: Vec<PinnedDependencyFile>,
    pub community_ado: bool,
    pub community_ado_basis: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PinnedDependencyFile {
    pub relative_staging_path: String,
    pub url: String,
    pub byte_length: u64,
    pub sha256: String,
    pub community_ado: bool,
    pub clean_room_08a207e: Value,
}

/// Frozen workflow stratum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Stratum {
    W2,
    W3,
}

impl Stratum {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::W2 => "W2",
            Self::W3 => "W3",
        }
    }
}

/// How a replication workflow is entered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntrypointKind {
    /// A staged deposit `.do` file.
    DepositFile,
    /// A harness-generated Option 2 wrapper (normalized root line + verbatim master lines).
    HarnessOption2Wrapper,
}

/// One pre-registered replication-workflow candidate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrozenCandidate {
    pub order: u32,
    pub queue: String,
    pub workflow_id: String,
    pub doi: String,
    pub dataset_version: String,
    pub dataset_version_release_time: String,
    pub dataset_publication_date: String,
    pub title: String,
    pub bundle_license: BundleLicense,
    pub source_access_terms: SourceAccessTerms,
    pub data_input_terms: DataInputTerms,
    pub stata_dependency_packages: Vec<StataDependencyPackage>,
    pub deposit_dependency_packages_not_on_entrypoint_path: Vec<UnstagedDependency>,
    pub stratum: Stratum,
    pub mata_exercising: bool,
    pub mata_exercise_kind: String,
    pub timeout_secs: u64,
    pub entrypoint: String,
    pub entrypoint_kind: EntrypointKind,
    pub working_directory: String,
    pub adopath_prepend: Vec<String>,
    pub root_normalization: Option<RootNormalization>,
    pub subscript_sequence: Option<SubscriptSequence>,
    pub staging_directories: Vec<String>,
    pub input_files: Vec<InputFile>,
    pub excluded_preshipped_outputs: Vec<String>,
    pub expected_outputs: Vec<ExpectedOutput>,
    pub expected_estimates: Vec<ExpectedEstimate>,
    pub expected_disk_ados: Vec<ExpectedDiskAdo>,
    pub expected_mata_functions: Vec<String>,
    pub w2_inline_mata_functions_not_counted: Vec<String>,
    pub pre_execution_assessment: PreExecutionAssessment,
    pub static_screen: StaticScreen,
    pub fallback_group: Option<String>,
}

impl FrozenCandidate {
    /// Admissible to execution: not predicted blocked, statically clean under the real
    /// `clean_room.rs`, and every declared input fetched + hash-pinned before the freeze.
    #[must_use]
    pub fn is_admissible(&self) -> bool {
        self.pre_execution_assessment.predicted_outcome != "blocked"
            && self.static_screen.clean_room_result == "pass"
            && self
                .input_files
                .iter()
                .all(|f| f.fetch_status == "fetched_and_validated" && f.sha256.is_some())
    }

    /// Counts toward the reserved W3 Mata slots.
    #[must_use]
    pub fn is_mata_eligible(&self) -> bool {
        self.stratum == Stratum::W3 && !self.expected_mata_functions.is_empty()
    }

    /// Short deposit identifier (`doi:10.7910/DVN/E4GUHX` -> `E4GUHX`).
    pub fn doi_suffix(&self) -> Result<&str, DifferentialError> {
        doi_suffix(&self.doi)
    }

    /// Qualified outcome label for this candidate's frozen stratum.
    #[must_use]
    pub fn qualified_label(&self) -> &'static str {
        match (self.stratum, self.is_mata_eligible()) {
            (Stratum::W2, _) => outcome::QUALIFIED_W2,
            (Stratum::W3, true) => outcome::QUALIFIED_W3_ADO_MATA,
            (Stratum::W3, false) => outcome::QUALIFIED_W3_ADO,
        }
    }
}

/// Persistent-DOI suffix used as the cache directory name.
pub fn doi_suffix(doi: &str) -> Result<&str, DifferentialError> {
    let suffix = doi
        .strip_prefix("doi:")
        .and_then(|rest| rest.rsplit('/').next())
        .ok_or_else(|| corpus_err(format!("not a persistent DOI: {doi:?}")))?;
    if suffix.is_empty() || !suffix.chars().all(|c| c.is_ascii_alphanumeric()) {
        return Err(corpus_err(format!(
            "persistent DOI {doi:?} has an unexpected suffix {suffix:?}"
        )));
    }
    Ok(suffix)
}

/// Bundle license (rights statement for the deposit's code and documentation).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleLicense {
    pub name: String,
    pub uri: String,
}

/// Source access terms (how the bundle and its data inputs may be obtained).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceAccessTerms {
    pub repository: String,
    pub retrieval: String,
    pub file_endpoint: String,
    pub metadata_endpoint: String,
    pub guestbook_required: bool,
    pub login_required: bool,
    pub restricted_files_in_version: u32,
    pub terms_of_access: Option<String>,
    pub deposit_total_bytes: u64,
    pub anonymous_probe: Value,
}

/// Rights and availability of the declared data inputs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DataInputTerms {
    pub rights: String,
    pub all_declared_inputs_unrestricted: bool,
    pub external_data_required: bool,
    pub notes: String,
}

/// A Stata dependency package invoked by a workflow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StataDependencyPackage {
    pub name: String,
    pub bundled_in_deposit: bool,
    pub rustata_builtin: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<DependencyFileRef>>,
    pub license: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_stata_install: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contains_mata: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub community_ado: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deposit_copy_staged: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deposit_copy_not_staged_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DependencyFileRef {
    pub relative_path: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UnstagedDependency {
    pub name: String,
    pub note: String,
    pub staged: bool,
}

/// The single permitted author root assignment (`{STAGE}` = absolute staging root).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RootNormalization {
    pub relative_path: String,
    pub line_number: usize,
    pub original_line: String,
    pub replacement_template: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied_in: Option<String>,
}

/// Option 2 pre-declared sub-script sequence run through a harness wrapper.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubscriptSequence {
    pub policy: String,
    pub wrapper_relative_staging_path: String,
    pub wrapper_origin: String,
    pub wrapper_template: String,
    pub wrapper_template_sha256: String,
    pub prelude_source: PreludeSource,
    pub wrapper_lines: Vec<WrapperLine>,
    pub master_lines_not_executed: Vec<Value>,
    pub sequence: Vec<String>,
    pub omitted_deposit_scripts: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreludeSource {
    pub relative_path: String,
    pub file_id: u64,
    pub sha256: String,
    pub byte_length: u64,
    pub staged: bool,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WrapperLine {
    pub source_line: usize,
    pub text: String,
    pub normalized_root: bool,
}

/// One declared data input / deposit file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InputFile {
    pub file_id: u64,
    pub download_url: String,
    pub directory_label: String,
    pub original_filename: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_type: Option<String>,
    pub tabular_ingested_original_format: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_validation: Option<String>,
    pub byte_length: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub byte_length_source: Option<String>,
    pub sha256: Option<String>,
    pub dataverse_md5: String,
    pub fetch_status: String,
    pub relative_staging_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive: Option<ArchiveSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deposit_relative_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staging_rename_reason: Option<String>,
}

/// ZIP archive whose allowlisted members are the declared inputs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchiveSpec {
    pub format: String,
    pub extract_to: String,
    pub zip_members_allowlist: Vec<ZipMember>,
}

/// One allowlisted ZIP member (the only members ever extracted).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ZipMember {
    pub member: String,
    pub byte_length: u64,
    pub sha256: String,
    pub relative_staging_path: String,
}

/// A file the workflow must (freshly) write.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedOutput {
    pub relative_staging_path: String,
    pub kind: String,
    pub comparator: String,
    pub tolerance: Tolerance,
    pub produced_by: String,
    pub decoder: String,
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tolerance {
    pub rel: f64,
    pub abs: f64,
}

/// Named estimation checkpoint feeding the expected tables.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedEstimate {
    pub name: String,
    pub command: String,
    pub depvar: Option<String>,
    pub coefficient_stripe: Vec<String>,
    pub vce: Option<String>,
    pub sample: String,
    pub source_line: String,
}

/// W3: an `.ado` that must execute (deposit-shipped or hash-pinned dependency).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedDiskAdo {
    pub program: String,
    pub relative_path: String,
    pub sha256: String,
    pub community_ado: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreExecutionAssessment {
    pub predicted_outcome: String,
    pub predicted_blockers: Vec<String>,
    pub risk_flags: Vec<String>,
    pub execution_path: Vec<String>,
    pub evidence: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StaticScreen {
    pub scanner: String,
    pub clean_room_result: String,
    pub files_scanned: u32,
    pub inputs_not_fetched_pre_freeze: u32,
    pub clean_room_rejections: Vec<Value>,
    pub scanned_files: Vec<ScannedFile>,
    pub graphics_commands_on_execution_path: Vec<Value>,
    pub mata_statements_on_execution_path: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScannedFile {
    pub path: String,
    pub origin: String,
    pub policy: String,
    pub result: String,
}

impl CandidatesFrozen {
    /// Candidate by workflow id.
    #[must_use]
    pub fn candidate(&self, workflow_id: &str) -> Option<&FrozenCandidate> {
        self.candidates
            .iter()
            .find(|c| c.workflow_id == workflow_id)
    }

    /// Structural invariants of the frozen queue (contiguous `order`, unique workflow ids).
    pub fn validate(&self) -> Result<(), DifferentialError> {
        if self.schema != "rustata.replication_candidates_frozen" || self.schema_version != 1 {
            return Err(corpus_err(format!(
                "unexpected candidates_frozen schema {:?} v{}",
                self.schema, self.schema_version
            )));
        }
        if !self.frozen_before_engine_execution
            || self.engine_executions_before_freeze.stata_se != 0
            || self.engine_executions_before_freeze.rustata != 0
        {
            return Err(corpus_err(
                "candidates_frozen.json must be frozen before any engine execution",
            ));
        }
        let mut ids = BTreeSet::new();
        for (idx, candidate) in self.candidates.iter().enumerate() {
            let expected = u32::try_from(idx + 1).unwrap_or(u32::MAX);
            if candidate.order != expected {
                return Err(corpus_err(format!(
                    "candidate {} has order {} (expected contiguous order {expected})",
                    candidate.workflow_id, candidate.order
                )));
            }
            if !ids.insert(candidate.workflow_id.as_str()) {
                return Err(corpus_err(format!(
                    "duplicate workflow_id {}",
                    candidate.workflow_id
                )));
            }
            crate::schema::validate_case_id(&candidate.workflow_id).map_err(corpus_err)?;
            doi_suffix(&candidate.doi)?;
            if !FROZEN_QUEUES.contains(&candidate.queue.as_str()) {
                return Err(corpus_err(format!(
                    "candidate {} has unknown queue {:?} (expected one of {FROZEN_QUEUES:?})",
                    candidate.workflow_id, candidate.queue
                )));
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// manifest.json + denominator_log.json (written by the Phase 2 qualification)
// ---------------------------------------------------------------------------------------------

/// The locked workflow denominator.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BundleManifest {
    pub schema: String,
    pub schema_version: u32,
    pub ticket: String,
    pub description: String,
    pub candidates_frozen_path: String,
    pub candidates_frozen_commit: String,
    pub candidates_frozen_sha256: String,
    /// Initial freeze (#1-#25) extended append-only by [`CANDIDATES_FROZEN_COMMIT`].
    pub initial_freeze_commit: String,
    pub initial_freeze_sha256: String,
    pub qualified_at: String,
    pub reference_engine: ReferenceEngineInfo,
    pub stage_root_convention: StageRootConvention,
    pub cache_layout: BTreeMap<String, String>,
    pub quota: Quota,
    pub workflows: Vec<LockedWorkflow>,
    /// Typed post-qualification amendments. The frozen queue
    /// (`candidates_frozen.json`) never changes; every field of a locked workflow that deviates
    /// from its frozen candidate (or from the qualification lock) is recorded here with its
    /// value before and after and the reason, so the deviation is never silent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub manifest_amendments: Vec<ManifestAmendment>,
}

/// One recorded amendment of a locked workflow field (see
/// [`BundleManifest::manifest_amendments`]).
///
/// `field` is either a frozen-candidate field replaced wholesale ([`AMENDABLE_CANDIDATE_FIELDS`]:
/// `before` is the frozen value, `after` the locked one) or a per-entry row-order flag
/// (`expected_outputs[<relative_staging_path>].row_order_invariant` /
/// `expected_estimates[<name>].row_order_invariant`, `false` -> `true`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestAmendment {
    pub ticket: String,
    /// `YYYY-MM-DD`.
    pub date: String,
    pub workflow_id: String,
    pub field: String,
    pub before: Value,
    pub after: Value,
    pub reason: String,
}

/// Reference engine used for the qualification run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceEngineInfo {
    pub engine: String,
    pub binary: String,
    pub invocation: String,
    pub sandbox: String,
}

/// How `{STAGE}` is rendered in normalized lines and wrappers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StageRootConvention {
    pub placeholder: String,
    pub rendered_as: String,
    pub harness_definition: String,
    pub rationale: String,
}

impl StageRootConvention {
    #[must_use]
    pub fn current() -> Self {
        Self {
            placeholder: STAGE_PLACEHOLDER.to_string(),
            rendered_as: STAGE_ROOT_REFERENCE.to_string(),
            harness_definition: harness_stage_root_line(),
            rationale: "The staging root is a fresh per-run directory created inside each engine, so `{STAGE}` is rendered as a harness global set from `c(pwd)` on the first harness line (cwd == bwrap --chdir staging root). Both engines expand it to the absolute staging root at run time, and the normalized bytes stay hash-stable across runs.".to_string(),
        }
    }
}

/// One locked replication workflow (a filled W2 or W3 slot).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedWorkflow {
    pub slot: String,
    pub stratum: Stratum,
    pub mata_slot: bool,
    pub qualification_outcome: String,
    pub order: u32,
    pub workflow_id: String,
    pub doi: String,
    pub dataset_version: String,
    pub title: String,
    pub bundle_license: BundleLicense,
    pub source_access_terms: SourceAccessTerms,
    pub data_input_terms: DataInputTerms,
    pub timeout_secs: u64,
    pub entrypoint: String,
    pub entrypoint_kind: EntrypointKind,
    pub working_directory: String,
    pub adopath_prepend: Vec<String>,
    pub staging_directories: Vec<String>,
    pub root_normalization: Option<AppliedRootNormalization>,
    pub option2_wrapper: Option<AppliedOption2Wrapper>,
    pub input_files: Vec<StagedInput>,
    pub stata_dependency_packages: Vec<StataDependencyPackage>,
    pub expected_disk_ados: Vec<ExpectedDiskAdo>,
    pub expected_mata_functions: Vec<String>,
    pub excluded_preshipped_outputs: Vec<String>,
    pub expected_outputs: Vec<LockedExpectedOutput>,
    pub expected_estimates: Vec<LockedExpectedEstimate>,
    pub harness_do_script_sha256: String,
    pub stata_se_qualification: QualificationEvidence,
}

/// The applied single root-line normalization, fingerprinted before and after.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppliedRootNormalization {
    pub relative_path: String,
    pub line_number: usize,
    pub original_line: String,
    pub replacement_template: String,
    pub rendered_line: String,
    /// `deposit_file` (line replaced inside the staged deposit file) or `option2_wrapper`.
    pub applied_in: String,
    /// SHA-256 of the pinned file holding `original_line` (deposit file or Option 2 master).
    pub before_sha256: String,
    /// Staged file holding `rendered_line` (the deposit file or the Option 2 wrapper).
    pub normalized_relative_staging_path: String,
    /// SHA-256 of the staged bytes holding `rendered_line`.
    pub after_sha256: String,
    pub original_line_sha256: String,
    pub rendered_line_sha256: String,
}

/// The applied Option 2 harness wrapper.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AppliedOption2Wrapper {
    pub wrapper_relative_staging_path: String,
    /// SHA-256 of the frozen `wrapper_template` (verified against the freeze).
    pub before_sha256: String,
    /// SHA-256 of the staged wrapper (`{STAGE}` rendered as the harness stage-root global).
    pub after_sha256: String,
    pub prelude_source_relative_path: String,
    pub prelude_source_sha256: String,
    pub verbatim_master_lines_verified: usize,
    pub sequence: Vec<String>,
}

/// Where a staged input comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputOrigin {
    DepositFile,
    ZipMember,
    PinnedDependency,
    HarnessWrapper,
}

/// clean_room admission of an executable staged input.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PinPolicy {
    /// `DiffCase::with_pinned_source` (strict scan).
    Strict,
    /// `DiffCase::with_pinned_community_ado` (narrow community-ado allowance).
    CommunityAdo,
}

/// One file staged into the clean staging tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StagedInput {
    pub relative_staging_path: String,
    pub origin: InputOrigin,
    pub source_url: Option<String>,
    pub file_id: Option<u64>,
    /// Path relative to the corpus cache root (`None` for harness-generated files).
    pub cache_path: Option<String>,
    pub byte_length: u64,
    /// SHA-256 of the pinned source bytes (cache / frozen pin).
    pub sha256: String,
    /// SHA-256 of the staged bytes (differs from `sha256` only for the normalized file).
    pub staged_sha256: String,
    pub normalized: bool,
    pub pin: Option<PinPolicy>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedExpectedOutput {
    pub relative_staging_path: String,
    pub kind: String,
    pub decoder: String,
    pub comparator: String,
    pub tolerance: Tolerance,
    pub produced_by: String,
    /// stata-se reference SHA-256 from the qualification run (informational: `.dta` headers
    /// embed a timestamp; parity uses the semantic decoder).
    pub sha256: String,
    pub byte_length: u64,
    pub decoded_summary: String,
    /// Frozen semantic reference (shape, schema digest, numeric invariants and digests) the
    /// live reproduction is verified against within this output's tolerance.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_reference: Option<SemanticReference>,
    /// The output's ROW ORDER is not an observable (recorded by a
    /// [`ManifestAmendment`]): the workflow writes it after an unstable `sort` / `bysort`, so tied
    /// rows come out in the engine's sort-tie order. stata-se still reproduces the frozen
    /// reference row for row; Rustata is verified against stata-se as a 1-to-1 row multiset
    /// (exact schema in place, every row and cell matched) and against the frozen reference's
    /// order-invariant aggregates ([`verify_semantic_reference_order_invariant`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub row_order_invariant: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockedExpectedEstimate {
    #[serde(flatten)]
    pub estimate: ExpectedEstimate,
    /// Staged script the frozen `source_line` resolves to.
    pub source_relative_staging_path: String,
    pub source_line_start: usize,
    /// The estimate's dataset checkpoint is compared as a 1-to-1 row multiset (recorded
    /// by a [`ManifestAmendment`]; see [`LockedExpectedOutput::row_order_invariant`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub row_order_invariant: bool,
}

/// stata-se qualification evidence for a locked workflow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QualificationEvidence {
    pub engine: String,
    pub sandbox: String,
    pub timeout_secs: u64,
    pub runtime_secs: f64,
    pub eof_completed: bool,
    pub eof_rc: i32,
    pub fresh_outputs_verified: usize,
    pub terminal_estimation: Option<TerminalEstimation>,
}

/// `e(cmd)`, `e(depvar)`, `e(N)` and `e(b)` width at the end of the workflow.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TerminalEstimation {
    pub cmd: Option<String>,
    pub depvar: Option<String>,
    pub n: Option<f64>,
    pub b_columns: Option<usize>,
}

/// `denominator_log.json`: the outcome of every frozen candidate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DenominatorLog {
    pub schema: String,
    pub schema_version: u32,
    pub ticket: String,
    pub description: String,
    pub candidates_frozen_path: String,
    pub candidates_frozen_commit: String,
    pub candidates_frozen_sha256: String,
    /// Initial freeze (#1-#25) extended append-only by [`CANDIDATES_FROZEN_COMMIT`].
    pub initial_freeze_commit: String,
    pub initial_freeze_sha256: String,
    pub recorded_at: String,
    pub reference_engine: ReferenceEngineInfo,
    pub selection_rule: String,
    pub outcome_taxonomy: Vec<String>,
    pub quota: Quota,
    pub excluded_probed_dois_not_queued: usize,
    pub totals: BTreeMap<String, usize>,
    pub entries: Vec<DenominatorEntry>,
}

/// Outcome of one frozen candidate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DenominatorEntry {
    pub order: u32,
    pub workflow_id: String,
    pub doi: String,
    pub stratum: Stratum,
    pub queue: String,
    pub fallback_group: Option<String>,
    pub mata_eligible: bool,
    pub timeout_secs: u64,
    pub predicted_outcome: String,
    pub predicted_blockers: Vec<String>,
    pub admissible: bool,
    pub executed: bool,
    /// `frozen_pre_execution_screen` | `stata_se_execution` | `selection_quota`.
    pub outcome_basis: String,
    pub outcome: String,
    pub blockers: Vec<String>,
    pub selected: bool,
    pub slot: Option<String>,
    pub note: String,
    pub stata_se: Option<StataRunRecord>,
}

/// One bwrap-confined stata-se execution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StataRunRecord {
    pub engine: String,
    pub sandbox: String,
    pub timeout_secs: u64,
    pub runtime_secs: f64,
    pub eof_completed: bool,
    pub eof_rc: Option<i32>,
    pub outputs_produced: Vec<String>,
    pub outputs_missing: Vec<String>,
    pub outputs_undecodable: Vec<String>,
    pub diagnostic: Option<String>,
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, DifferentialError> {
    let text = fs::read_to_string(path).map_err(|err| {
        corpus_err(format!(
            "cannot read replication-bundle metadata {}: {err}",
            path.display()
        ))
    })?;
    serde_json::from_str(&text).map_err(|err| {
        corpus_err(format!(
            "malformed replication-bundle metadata {}: {err}",
            path.display()
        ))
    })
}

/// Serialize metadata as pretty JSON with a trailing newline.
pub fn to_pretty_json<T: Serialize>(value: &T) -> Result<String, DifferentialError> {
    let mut text = serde_json::to_string_pretty(value)?;
    text.push('\n');
    Ok(text)
}

/// Load and structurally validate `candidates_frozen.json`.
pub fn load_candidates_frozen(path: &Path) -> Result<CandidatesFrozen, DifferentialError> {
    let frozen: CandidatesFrozen = read_json(path)?;
    frozen.validate()?;
    Ok(frozen)
}

/// Load `tests/replication_bundles/candidates_frozen.json`.
pub fn load_frozen() -> Result<CandidatesFrozen, DifferentialError> {
    load_candidates_frozen(&bundles_dir().join(CANDIDATES_FROZEN_FILE))
}

/// Load and validate a locked bundle manifest (freeze pins + quota shape).
pub fn load_manifest(path: &Path) -> Result<BundleManifest, DifferentialError> {
    let manifest: BundleManifest = read_json(path)?;
    if manifest.schema != MANIFEST_SCHEMA || manifest.schema_version != PHASE2_SCHEMA_VERSION {
        return Err(corpus_err(format!(
            "unexpected manifest schema {:?} v{}",
            manifest.schema, manifest.schema_version
        )));
    }
    if manifest.candidates_frozen_commit != CANDIDATES_FROZEN_COMMIT
        || manifest.candidates_frozen_sha256 != CANDIDATES_FROZEN_SHA256
        || manifest.initial_freeze_commit != INITIAL_FREEZE_COMMIT
        || manifest.initial_freeze_sha256 != INITIAL_FREEZE_SHA256
    {
        return Err(corpus_err(
            "manifest.json does not pin the authoritative candidates_frozen commit / sha256",
        ));
    }
    Ok(manifest)
}

/// Load `tests/replication_bundles/manifest.json`.
pub fn load_locked_manifest() -> Result<BundleManifest, DifferentialError> {
    let manifest = load_manifest(&bundles_dir().join(MANIFEST_FILE))?;
    // Fail closed on any unrecorded deviation of an amendable field.
    verify_manifest_amendments(&manifest, &load_frozen()?)
        .map_err(|err| corpus_err(format!("manifest amendments: {err}")))?;
    Ok(manifest)
}

/// Load `denominator_log.json`.
pub fn load_denominator_log(path: &Path) -> Result<DenominatorLog, DifferentialError> {
    let log: DenominatorLog = read_json(path)?;
    if log.schema != DENOMINATOR_LOG_SCHEMA || log.schema_version != PHASE2_SCHEMA_VERSION {
        return Err(corpus_err(format!(
            "unexpected denominator log schema {:?} v{}",
            log.schema, log.schema_version
        )));
    }
    if log.candidates_frozen_commit != CANDIDATES_FROZEN_COMMIT
        || log.candidates_frozen_sha256 != CANDIDATES_FROZEN_SHA256
        || log.initial_freeze_commit != INITIAL_FREEZE_COMMIT
        || log.initial_freeze_sha256 != INITIAL_FREEZE_SHA256
    {
        return Err(corpus_err(
            "denominator_log.json does not pin the authoritative candidates_frozen commit / sha256",
        ));
    }
    Ok(log)
}

/// Evidence that the frozen queue is pinned by the authoritative freeze commit and that the
/// supplement freeze only appended candidates to the initial freeze.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrozenCommitEvidence {
    pub working_tree_sha256: String,
    /// Candidates frozen at [`INITIAL_FREEZE_COMMIT`] (unchanged prefix of the current queue).
    pub initial_candidate_count: usize,
    pub candidate_count: usize,
}

/// Verify the freeze pin: the working-tree `candidates_frozen.json` hashes to
/// [`CANDIDATES_FROZEN_SHA256`], its content at [`CANDIDATES_FROZEN_COMMIT`]. That commit, and
/// [`INITIAL_FREEZE_COMMIT`] before it, are in the project's private history from before this
/// repository; there the supplement was checked to be an append-only extension.
pub fn verify_frozen_commit(repo_root: &Path) -> Result<FrozenCommitEvidence, DifferentialError> {
    let rel = format!("{BUNDLES_DIR}/{CANDIDATES_FROZEN_FILE}");
    let bytes = fs::read(repo_root.join(&rel))?;
    let working_tree_sha256 = sha256_hex(&bytes);
    if working_tree_sha256 != CANDIDATES_FROZEN_SHA256 {
        return Err(corpus_err(format!(
            "working-tree {rel} hashes to {working_tree_sha256}; the frozen queue must never be edited after {CANDIDATES_FROZEN_COMMIT}"
        )));
    }
    let frozen: CandidatesFrozen = serde_json::from_slice(&bytes)?;
    frozen.validate()?;
    Ok(FrozenCommitEvidence {
        working_tree_sha256,
        initial_candidate_count: INITIAL_FREEZE_CANDIDATES,
        candidate_count: frozen.candidates.len(),
    })
}

// ---------------------------------------------------------------------------------------------
// Path safety + hashing helpers
// ---------------------------------------------------------------------------------------------

/// `true` for a lowercase 64-hex SHA-256 digest.
#[must_use]
pub fn is_sha256_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Strict relative member/staging path: no absolute paths, drive letters, backslashes, NUL, empty,
/// `.` or `..` components.
pub fn validate_safe_relative_path(path: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err("empty path".to_string());
    }
    if path.starts_with('/') || path.starts_with('\\') {
        return Err(format!("absolute path {path:?}"));
    }
    if path.as_bytes().get(1) == Some(&b':') {
        return Err(format!("drive-letter path {path:?}"));
    }
    if path.contains('\\') || path.contains('\0') {
        return Err(format!("path {path:?} contains a backslash or NUL byte"));
    }
    for segment in path.split('/') {
        match segment {
            "" => return Err(format!("path {path:?} has an empty component")),
            "." | ".." => return Err(format!("path {path:?} has a `{segment}` component")),
            _ => {}
        }
    }
    Ok(())
}

fn safe_join(root: &Path, rel: &str) -> Result<PathBuf, DifferentialError> {
    validate_safe_relative_path(rel).map_err(corpus_err)?;
    Ok(rel
        .split('/')
        .fold(root.to_path_buf(), |acc, seg| acc.join(seg)))
}

/// Atomically write `bytes` to `path` (temp file in the same directory, fsync, rename).
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), DifferentialError> {
    let parent = path
        .parent()
        .ok_or_else(|| corpus_err(format!("{} has no parent directory", path.display())))?;
    fs::create_dir_all(parent)?;
    let mut tmp = tempfile::Builder::new()
        .prefix(".partial-")
        .tempfile_in(parent)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)
        .map_err(|err| DifferentialError::Io(err.error))?;
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Corpus cache layout + verification
// ---------------------------------------------------------------------------------------------

/// The untracked, immutable-once-verified local corpus cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorpusCache {
    root: PathBuf,
}

/// One file the cache must hold for a workflow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheFileSpec {
    pub workflow_id: String,
    /// Path relative to the cache root.
    pub cache_rel_path: String,
    pub url: String,
    pub sha256: String,
    pub byte_length: Option<u64>,
    /// `dta_xml_header` | `dta_legacy_v1NN` | `zip_pk0304` | `binary_or_text` | `text`.
    pub content_validation: String,
    pub tabular_ingested_original_format: bool,
}

impl CorpusCache {
    #[must_use]
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// `<workspace>/.rustata-corpus-cache`.
    #[must_use]
    pub fn default_location() -> Self {
        Self::new(corpus_cache_dir())
    }

    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Absolute path of a cache-relative path.
    pub fn path(&self, cache_rel_path: &str) -> Result<PathBuf, DifferentialError> {
        safe_join(&self.root, cache_rel_path)
    }

    /// Fail closed when the cache directory is absent (never download during a parity run).
    pub fn require_present(&self) -> Result<(), DifferentialError> {
        if self.root.is_dir() {
            Ok(())
        } else {
            Err(corpus_err(format!(
                "replication corpus cache {} is missing; provision it first with `cargo test -p rustata-stata-test --test harness_and_manifest -- --ignored provision_bundle_cache` (live runs never download)",
                self.root.display()
            )))
        }
    }

    /// Read a cache-relative file without following any symlink (fail closed on a planted
    /// symlink anywhere below the cache root).
    pub fn read_nofollow(&self, cache_rel_path: &str) -> std::io::Result<Vec<u8>> {
        validate_safe_relative_path(cache_rel_path)
            .map_err(|reason| std::io::Error::new(std::io::ErrorKind::InvalidInput, reason))?;
        safe_fs::read_beneath(&self.root, cache_rel_path)
    }

    /// Read a cache-relative file ONCE and verify its pinned SHA-256 / byte length.
    pub fn read_verified_rel(
        &self,
        cache_rel_path: &str,
        sha256: &str,
        byte_length: Option<u64>,
        workflow_id: &str,
    ) -> Result<Vec<u8>, DifferentialError> {
        let bytes = self.read_nofollow(cache_rel_path).map_err(|err| {
            corpus_err(format!(
                "pinned corpus file {cache_rel_path} for {workflow_id} is missing or unreadable ({err}); provision the cache with `cargo test -p rustata-stata-test --test harness_and_manifest -- --ignored provision_bundle_cache`"
            ))
        })?;
        check_pinned_bytes(&bytes, sha256, byte_length).map_err(|reason| {
            corpus_err(format!(
                "pinned corpus file {cache_rel_path} for {workflow_id} is corrupt: {reason}; re-provision the cache"
            ))
        })?;
        Ok(bytes)
    }

    /// Read a cached file and verify its pinned SHA-256 (and byte length); never downloads.
    pub fn read_verified(&self, spec: &CacheFileSpec) -> Result<Vec<u8>, DifferentialError> {
        let path = self.path(&spec.cache_rel_path)?;
        let bytes = self.read_nofollow(&spec.cache_rel_path).map_err(|err| {
            corpus_err(format!(
                "pinned corpus file {} for {} is missing or unreadable ({err}); provision the cache with `cargo test -p rustata-stata-test --test harness_and_manifest -- --ignored provision_bundle_cache`",
                path.display(),
                spec.workflow_id
            ))
        })?;
        check_pinned_bytes(&bytes, &spec.sha256, spec.byte_length).map_err(|reason| {
            corpus_err(format!(
                "pinned corpus file {} for {} is corrupt: {reason}; re-provision the cache",
                path.display(),
                spec.workflow_id
            ))
        })?;
        Ok(bytes)
    }
}

fn check_pinned_bytes(bytes: &[u8], sha256: &str, byte_length: Option<u64>) -> Result<(), String> {
    if let Some(expected) = byte_length {
        let actual = bytes.len() as u64;
        if actual != expected {
            return Err(format!("byte length {actual} != pinned {expected}"));
        }
    }
    let actual = sha256_hex(bytes);
    if actual != sha256 {
        return Err(format!(
            "SHA-256 mismatch: pinned {sha256} but bytes hash to {actual}"
        ));
    }
    Ok(())
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn deposit_cache_rel(
    candidate: &FrozenCandidate,
    file_id: u64,
    filename: &str,
) -> Result<String, DifferentialError> {
    let rel = format!(
        "downloads/{}/v{}/{file_id}/{filename}",
        candidate.doi_suffix()?,
        candidate.dataset_version
    );
    validate_safe_relative_path(&rel).map_err(corpus_err)?;
    Ok(rel)
}

fn zip_member_cache_rel(
    candidate: &FrozenCandidate,
    file_id: u64,
    member: &ZipMember,
) -> Result<String, DifferentialError> {
    let rel = format!(
        "zip_members/{}/v{}/{file_id}/{}",
        candidate.doi_suffix()?,
        candidate.dataset_version,
        member.relative_staging_path
    );
    validate_safe_relative_path(&rel).map_err(corpus_err)?;
    Ok(rel)
}

fn dependency_cache_rel(file: &PinnedDependencyFile) -> Result<String, DifferentialError> {
    let rel = format!("dependencies/ssc/{}", basename(&file.relative_staging_path));
    validate_safe_relative_path(&rel).map_err(corpus_err)?;
    Ok(rel)
}

/// Pinned SSC dependency packages a candidate stages under `ado/ssc`.
pub fn pinned_dependency_packages<'a>(
    frozen: &'a CandidatesFrozen,
    candidate: &FrozenCandidate,
) -> Result<Vec<&'a PinnedDependencyPackage>, DifferentialError> {
    let mut out = Vec::new();
    for dep in &candidate.stata_dependency_packages {
        if dep.pinned_source.as_deref() != Some("ssc") {
            continue;
        }
        let key = dep.registry_key.as_deref().unwrap_or(&dep.name);
        let pkg = frozen.pinned_stata_dependency_packages.get(key).ok_or_else(|| {
            corpus_err(format!(
                "{} declares SSC dependency {key:?} that is not in pinned_stata_dependency_packages",
                candidate.workflow_id
            ))
        })?;
        if let Some(sha) = &dep.sha256
            && !pkg.files.iter().any(|f| &f.sha256 == sha)
        {
            return Err(corpus_err(format!(
                "{}: dependency {key:?} sha256 {sha} does not match the pinned package files",
                candidate.workflow_id
            )));
        }
        out.push(pkg);
    }
    Ok(out)
}

/// Every file the cache must hold for `candidate` (deposit inputs, Option 2 master, pinned
/// dependency files). ZIP members are derived locally from their verified archive.
pub fn cache_file_specs(
    frozen: &CandidatesFrozen,
    candidate: &FrozenCandidate,
) -> Result<Vec<CacheFileSpec>, DifferentialError> {
    let mut specs = Vec::new();
    for input in &candidate.input_files {
        let sha256 = input.sha256.clone().ok_or_else(|| {
            corpus_err(format!(
                "{}: input {} (file {}) has no pinned sha256 (fetch_status {})",
                candidate.workflow_id, input.original_filename, input.file_id, input.fetch_status
            ))
        })?;
        if input.tabular_ingested_original_format && !input.download_url.contains("format=original")
        {
            return Err(corpus_err(format!(
                "{}: tabular-ingested input {} must be fetched with ?format=original",
                candidate.workflow_id, input.original_filename
            )));
        }
        specs.push(CacheFileSpec {
            workflow_id: candidate.workflow_id.clone(),
            cache_rel_path: deposit_cache_rel(candidate, input.file_id, &input.original_filename)?,
            url: input.download_url.clone(),
            sha256,
            byte_length: Some(input.byte_length),
            content_validation: input
                .content_validation
                .clone()
                .unwrap_or_else(|| "binary_or_text".to_string()),
            tabular_ingested_original_format: input.tabular_ingested_original_format,
        });
    }
    if let Some(seq) = &candidate.subscript_sequence {
        let prelude = &seq.prelude_source;
        specs.push(CacheFileSpec {
            workflow_id: candidate.workflow_id.clone(),
            cache_rel_path: deposit_cache_rel(
                candidate,
                prelude.file_id,
                basename(&prelude.relative_path),
            )?,
            url: format!(
                "https://dataverse.harvard.edu/api/access/datafile/{}",
                prelude.file_id
            ),
            sha256: prelude.sha256.clone(),
            byte_length: Some(prelude.byte_length),
            content_validation: "text".to_string(),
            tabular_ingested_original_format: false,
        });
    }
    for pkg in pinned_dependency_packages(frozen, candidate)? {
        for file in &pkg.files {
            specs.push(CacheFileSpec {
                workflow_id: candidate.workflow_id.clone(),
                cache_rel_path: dependency_cache_rel(file)?,
                url: file.url.clone(),
                sha256: file.sha256.clone(),
                byte_length: Some(file.byte_length),
                content_validation: "text".to_string(),
                tabular_ingested_original_format: false,
            });
        }
    }
    for spec in &specs {
        if !is_sha256_hex(&spec.sha256) {
            return Err(corpus_err(format!(
                "{}: {} has an invalid sha256 pin {:?}",
                candidate.workflow_id, spec.cache_rel_path, spec.sha256
            )));
        }
    }
    Ok(specs)
}

// ---------------------------------------------------------------------------------------------
// Content validation + provisioning (the only network code path)
// ---------------------------------------------------------------------------------------------

/// Validate downloaded bytes: reject HTML / JSON guestbook or error pages (by Content-Type and
/// by body sniffing) and check the declared magic bytes.
pub fn validate_download_content(
    bytes: &[u8],
    content_validation: &str,
    content_type_header: Option<&str>,
) -> Result<(), String> {
    if let Some(header) = content_type_header {
        let media = header
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        if media == "text/html" || media == "application/xhtml+xml" || media.ends_with("/json") {
            return Err(format!(
                "server returned Content-Type {header:?} (an HTML/JSON guestbook or error page, not the pinned file)"
            ));
        }
    }
    if bytes.is_empty() {
        return Err("empty response body".to_string());
    }
    let start = bytes
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(bytes.len());
    let head: Vec<u8> = bytes[start..]
        .iter()
        .take(64)
        .map(u8::to_ascii_lowercase)
        .collect();
    let head = head
        .strip_prefix(b"\xef\xbb\xbf".as_slice())
        .unwrap_or(&head);
    if head.starts_with(b"<!doctype html") || head.starts_with(b"<html") {
        return Err("response body is an HTML page (guestbook or error page)".to_string());
    }
    if head.starts_with(b"{\"") || head.starts_with(b"[{\"") {
        return Err(
            "response body is a JSON document (Dataverse error or guestbook response)".to_string(),
        );
    }
    match content_validation {
        "dta_xml_header" => {
            if !bytes.starts_with(b"<stata_dta>") {
                return Err("missing `<stata_dta>` header".to_string());
            }
        }
        "zip_pk0304" => {
            if !bytes.starts_with(b"PK\x03\x04") {
                return Err("missing ZIP `PK\\x03\\x04` signature".to_string());
            }
        }
        "binary_or_text" | "text" => {}
        other => {
            let Some(version) = other
                .strip_prefix("dta_legacy_v")
                .and_then(|v| v.parse::<u8>().ok())
            else {
                return Err(format!("unknown content_validation {other:?}"));
            };
            if !(102..=115).contains(&version) {
                return Err(format!("unsupported legacy .dta version {version}"));
            }
            if bytes.len() < 4 || bytes[0] != version || !matches!(bytes[1], 1 | 2) || bytes[2] != 1
            {
                return Err(format!(
                    "missing legacy .dta header (format byte {version}, byteorder 1|2, filetype 1)"
                ));
            }
        }
    }
    Ok(())
}

/// Strictly serial request pacing (at least `interval` between consecutive requests).
#[derive(Debug)]
pub struct Pacer {
    interval: Duration,
    last: Option<Instant>,
}

impl Pacer {
    #[must_use]
    pub const fn new(interval: Duration) -> Self {
        Self {
            interval,
            last: None,
        }
    }

    /// Sleep until `interval` has elapsed since the previous request, then mark a new one.
    pub fn wait(&mut self) {
        if let Some(last) = self.last {
            let elapsed = last.elapsed();
            if elapsed < self.interval {
                thread::sleep(self.interval - elapsed);
            }
        }
        self.last = Some(Instant::now());
    }
}

/// Provisioning summary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProvisionReport {
    pub verified: usize,
    pub downloaded: usize,
    pub zip_members_verified: usize,
    pub zip_members_extracted: usize,
    pub workflows: Vec<String>,
}

/// Download one pinned file (anonymous GET, status 200, content + pin validation).
pub fn download_pinned_file(
    client: &reqwest::blocking::Client,
    spec: &CacheFileSpec,
) -> Result<Vec<u8>, DifferentialError> {
    let response = client
        .get(&spec.url)
        .send()
        .map_err(|err| corpus_err(format!("anonymous GET {} failed: {err}", spec.url)))?;
    let status = response.status().as_u16();
    if matches!(status, 403 | 429 | 503) {
        return Err(corpus_err(format!(
            "GET {} returned HTTP {status}: the repository is throttling or blocking requests; stop and back off for several minutes before re-provisioning (never retry in a tight loop)",
            spec.url
        )));
    }
    if status != 200 {
        return Err(corpus_err(format!(
            "GET {} returned HTTP {status} (expected 200 for an anonymous, guestbook-free download)",
            spec.url
        )));
    }
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let limit = spec.byte_length.map_or(MAX_DOWNLOAD_BYTES, |n| n + 1);
    let mut bytes = Vec::new();
    response
        .take(limit)
        .read_to_end(&mut bytes)
        .map_err(|err| corpus_err(format!("reading {} failed: {err}", spec.url)))?;
    validate_download_content(&bytes, &spec.content_validation, content_type.as_deref())
        .map_err(|reason| corpus_err(format!("GET {} rejected: {reason}", spec.url)))?;
    check_pinned_bytes(&bytes, &spec.sha256, spec.byte_length)
        .map_err(|reason| corpus_err(format!("GET {} rejected: {reason}", spec.url)))?;
    Ok(bytes)
}

/// Anonymous HTTP client used by [`provision_bundle_cache`].
pub fn provisioning_client() -> Result<reqwest::blocking::Client, DifferentialError> {
    reqwest::blocking::Client::builder()
        .user_agent(PROVISIONER_USER_AGENT)
        .redirect(reqwest::redirect::Policy::limited(10))
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|err| corpus_err(format!("cannot build HTTP client: {err}")))
}

/// Populate / verify the corpus cache for `workflow_ids` (idempotent).
///
/// Files already present with the pinned SHA-256 are verified and never re-downloaded; missing
/// or corrupt files are fetched one at a time with [`DATAVERSE_PACING`] between requests and
/// written atomically. Allowlisted ZIP members are then extracted (locally) and verified.
pub fn provision_bundle_cache(
    frozen: &CandidatesFrozen,
    workflow_ids: &[String],
    cache: &CorpusCache,
    mut progress: impl FnMut(&str),
) -> Result<ProvisionReport, DifferentialError> {
    fs::create_dir_all(cache.root())?;
    let mut report = ProvisionReport {
        workflows: workflow_ids.to_vec(),
        ..ProvisionReport::default()
    };
    let mut client: Option<reqwest::blocking::Client> = None;
    let mut pacer = Pacer::new(DATAVERSE_PACING);
    let mut seen = BTreeSet::new();
    for workflow_id in workflow_ids {
        let candidate = frozen.candidate(workflow_id).ok_or_else(|| {
            corpus_err(format!(
                "unknown workflow {workflow_id} (not in candidates_frozen.json)"
            ))
        })?;
        for spec in cache_file_specs(frozen, candidate)? {
            if !seen.insert(spec.cache_rel_path.clone()) {
                continue;
            }
            if cache.read_verified(&spec).is_ok() {
                report.verified += 1;
                continue;
            }
            if client.is_none() {
                client = Some(provisioning_client()?);
            }
            let http = client.as_ref().expect("client initialized above");
            pacer.wait();
            progress(&format!("GET {} -> {}", spec.url, spec.cache_rel_path));
            let bytes = download_pinned_file(http, &spec)?;
            write_atomic(&cache.path(&spec.cache_rel_path)?, &bytes)?;
            report.downloaded += 1;
        }
        let (verified, extracted) = ensure_zip_members(candidate, cache)?;
        report.zip_members_verified += verified;
        report.zip_members_extracted += extracted;
    }
    Ok(report)
}

// ---------------------------------------------------------------------------------------------
// Safe ZIP extraction
// ---------------------------------------------------------------------------------------------

/// Result of a safe allowlisted extraction.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ZipExtraction {
    /// Allowlisted members written (relative staging paths).
    pub extracted: Vec<String>,
    /// Archive members never written because they are not allowlisted (including any member
    /// with an absolute path, `..` component or symlink type).
    pub rejected_undeclared: Vec<String>,
}

const S_IFMT: u32 = 0o170_000;
const S_IFLNK: u32 = 0o120_000;

/// Extract ONLY the allowlisted members of a ZIP archive under `dest_root`.
///
/// Fails closed when an allowlist entry is unsafe (absolute path, drive letter, backslash, `.` /
/// `..` component), when an allowlisted member is a symlink, duplicated, missing, or does not
/// match its pinned byte length and SHA-256. Undeclared members are never written.
pub fn extract_allowlisted_zip_members(
    archive: &[u8],
    allowlist: &[ZipMember],
    dest_root: &Path,
) -> Result<ZipExtraction, DifferentialError> {
    fs::create_dir_all(dest_root)?;
    extract_zip_members_beneath(archive, allowlist, dest_root, "")
}

/// [`extract_allowlisted_zip_members`] writing each member as `<prefix>/<staging path>` beneath
/// the trusted directory `root` with `openat`/`O_NOFOLLOW`/`mkdirat`/`renameat`: a symlinked
/// directory (or file) anywhere below `root` aborts the extraction and nothing is written
/// through it.
fn extract_zip_members_beneath(
    archive: &[u8],
    allowlist: &[ZipMember],
    root: &Path,
    prefix: &str,
) -> Result<ZipExtraction, DifferentialError> {
    let mut wanted: BTreeMap<&str, &ZipMember> = BTreeMap::new();
    for member in allowlist {
        validate_safe_relative_path(&member.member)
            .map_err(|reason| corpus_err(format!("unsafe allowlisted ZIP member: {reason}")))?;
        validate_safe_relative_path(&member.relative_staging_path)
            .map_err(|reason| corpus_err(format!("unsafe ZIP member staging path: {reason}")))?;
        if !is_sha256_hex(&member.sha256) {
            return Err(corpus_err(format!(
                "allowlisted ZIP member {:?} has an invalid sha256 pin",
                member.member
            )));
        }
        if wanted.insert(member.member.as_str(), member).is_some() {
            return Err(corpus_err(format!(
                "ZIP member {:?} is allowlisted twice",
                member.member
            )));
        }
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(archive))
        .map_err(|err| corpus_err(format!("invalid ZIP archive: {err}")))?;
    let mut found: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut rejected = Vec::new();
    for index in 0..zip.len() {
        let mut entry = zip
            .by_index(index)
            .map_err(|err| corpus_err(format!("unreadable ZIP entry #{index}: {err}")))?;
        let name = entry
            .name()
            .map_err(|err| corpus_err(format!("undecodable ZIP entry name #{index}: {err}")))?
            .into_owned();
        let Some(member) = wanted.get(name.as_str()) else {
            if !entry.is_dir() {
                rejected.push(name);
            }
            continue;
        };
        let is_symlink = entry.is_symlink()
            || entry
                .unix_mode()
                .is_some_and(|mode| mode & S_IFMT == S_IFLNK);
        if is_symlink {
            return Err(corpus_err(format!(
                "allowlisted ZIP member {name:?} is a symlink; symlinks are never extracted"
            )));
        }
        if entry.is_dir() {
            return Err(corpus_err(format!(
                "allowlisted ZIP member {name:?} is a directory, not a file"
            )));
        }
        if found.contains_key(&name) {
            return Err(corpus_err(format!(
                "ZIP archive contains allowlisted member {name:?} more than once"
            )));
        }
        let mut bytes = Vec::new();
        (&mut entry)
            .take(member.byte_length + 1)
            .read_to_end(&mut bytes)
            .map_err(|err| corpus_err(format!("cannot inflate ZIP member {name:?}: {err}")))?;
        check_pinned_bytes(&bytes, &member.sha256, Some(member.byte_length))
            .map_err(|reason| corpus_err(format!("ZIP member {name:?}: {reason}")))?;
        found.insert(name, bytes);
    }
    let mut extraction = ZipExtraction {
        rejected_undeclared: rejected,
        ..ZipExtraction::default()
    };
    for (name, member) in &wanted {
        let bytes = found.get(*name).ok_or_else(|| {
            corpus_err(format!(
                "allowlisted ZIP member {name:?} is absent from the archive"
            ))
        })?;
        let rel = if prefix.is_empty() {
            member.relative_staging_path.clone()
        } else {
            format!("{prefix}/{}", member.relative_staging_path)
        };
        validate_safe_relative_path(&rel).map_err(corpus_err)?;
        safe_fs::write_beneath(root, &rel, bytes, 0o644).map_err(|err| {
            corpus_err(format!(
                "refusing to extract ZIP member {name:?} to {rel}: {err}"
            ))
        })?;
        extraction
            .extracted
            .push(member.relative_staging_path.clone());
    }
    extraction.rejected_undeclared.sort();
    Ok(extraction)
}

/// Verify (or locally re-extract from the verified archive) every allowlisted ZIP member.
/// Returns `(verified, extracted)` member counts. Never touches the network.
fn ensure_zip_members(
    candidate: &FrozenCandidate,
    cache: &CorpusCache,
) -> Result<(usize, usize), DifferentialError> {
    let mut verified = 0;
    let mut extracted = 0;
    for input in &candidate.input_files {
        let Some(archive) = &input.archive else {
            continue;
        };
        let all_present = archive.zip_members_allowlist.iter().all(|member| {
            zip_member_cache_rel(candidate, input.file_id, member)
                .and_then(|rel| Ok(cache.read_nofollow(&rel)?))
                .is_ok_and(|bytes| {
                    check_pinned_bytes(&bytes, &member.sha256, Some(member.byte_length)).is_ok()
                })
        });
        if all_present {
            verified += archive.zip_members_allowlist.len();
            continue;
        }
        let spec = CacheFileSpec {
            workflow_id: candidate.workflow_id.clone(),
            cache_rel_path: deposit_cache_rel(candidate, input.file_id, &input.original_filename)?,
            url: input.download_url.clone(),
            sha256: input.sha256.clone().unwrap_or_default(),
            byte_length: Some(input.byte_length),
            content_validation: "zip_pk0304".to_string(),
            tabular_ingested_original_format: false,
        };
        let archive_bytes = cache.read_verified(&spec)?;
        let prefix = format!(
            "zip_members/{}/v{}/{}",
            candidate.doi_suffix()?,
            candidate.dataset_version,
            input.file_id
        );
        validate_safe_relative_path(&prefix).map_err(corpus_err)?;
        let result = extract_zip_members_beneath(
            &archive_bytes,
            &archive.zip_members_allowlist,
            cache.root(),
            &prefix,
        )?;
        extracted += result.extracted.len();
    }
    Ok((verified, extracted))
}

// ---------------------------------------------------------------------------------------------
// Root normalization + Option 2 wrapper
// ---------------------------------------------------------------------------------------------

/// Render a frozen replacement template (`{STAGE}` -> [`STAGE_ROOT_REFERENCE`]).
pub fn render_stage_template(template: &str) -> Result<String, DifferentialError> {
    if !template.contains(STAGE_PLACEHOLDER) {
        return Err(corpus_err(format!(
            "replacement template {template:?} does not contain {STAGE_PLACEHOLDER}"
        )));
    }
    Ok(template.replace(STAGE_PLACEHOLDER, STAGE_ROOT_REFERENCE))
}

/// Split `bytes` into `(line content, terminator)` pairs (`\r\n`, `\n` or a lone `\r`).
fn split_lines_with_terminators(bytes: &[u8]) -> Vec<(&[u8], &[u8])> {
    let mut lines = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                lines.push((&bytes[start..i], &bytes[i..=i]));
                i += 1;
                start = i;
            }
            b'\r' => {
                let end = if bytes.get(i + 1) == Some(&b'\n') {
                    i + 2
                } else {
                    i + 1
                };
                lines.push((&bytes[start..i], &bytes[i..end]));
                i = end;
                start = i;
            }
            _ => i += 1,
        }
    }
    if start < bytes.len() {
        lines.push((&bytes[start..], &[][..]));
    }
    lines
}

/// Exact content of 1-based line `line_number` (without its terminator).
pub fn source_line(bytes: &[u8], line_number: usize) -> Option<&[u8]> {
    split_lines_with_terminators(bytes)
        .get(line_number.checked_sub(1)?)
        .map(|(content, _)| *content)
}

/// Replace exactly line `line_number` (which must equal `original_line`) with `rendered_line`,
/// preserving every other byte, including that line's terminator.
pub fn apply_root_normalization(
    bytes: &[u8],
    line_number: usize,
    original_line: &str,
    rendered_line: &str,
) -> Result<Vec<u8>, DifferentialError> {
    let lines = split_lines_with_terminators(bytes);
    let index = line_number
        .checked_sub(1)
        .filter(|idx| *idx < lines.len())
        .ok_or_else(|| {
            corpus_err(format!(
                "root normalization line {line_number} is outside the file ({} lines)",
                lines.len()
            ))
        })?;
    if lines[index].0 != original_line.as_bytes() {
        return Err(corpus_err(format!(
            "root normalization line {line_number} is {:?}, not the frozen original line {original_line:?}",
            String::from_utf8_lossy(lines[index].0)
        )));
    }
    let mut out = Vec::with_capacity(bytes.len() + rendered_line.len());
    for (idx, (content, terminator)) in lines.iter().enumerate() {
        if idx == index {
            out.extend_from_slice(rendered_line.as_bytes());
        } else {
            out.extend_from_slice(content);
        }
        out.extend_from_slice(terminator);
    }
    Ok(out)
}

/// Render and verify an Option 2 wrapper against the frozen template and the pinned master.
fn render_option2_wrapper(
    candidate: &FrozenCandidate,
    seq: &SubscriptSequence,
    master: &[u8],
) -> Result<(String, AppliedOption2Wrapper), DifferentialError> {
    let id = &candidate.workflow_id;
    let template_sha = sha256_hex(seq.wrapper_template.as_bytes());
    if template_sha != seq.wrapper_template_sha256 {
        return Err(corpus_err(format!(
            "{id}: Option 2 wrapper_template hashes to {template_sha}, not the frozen {}",
            seq.wrapper_template_sha256
        )));
    }
    let joined: String = seq
        .wrapper_lines
        .iter()
        .map(|line| format!("{}\n", line.text))
        .collect();
    if joined != seq.wrapper_template {
        return Err(corpus_err(format!(
            "{id}: Option 2 wrapper_lines do not reproduce wrapper_template"
        )));
    }
    let root = candidate.root_normalization.as_ref().ok_or_else(|| {
        corpus_err(format!(
            "{id}: Option 2 wrapper without a root normalization"
        ))
    })?;
    let mut verified = 0;
    let mut normalized_lines = 0;
    for line in &seq.wrapper_lines {
        let master_line = source_line(master, line.source_line).ok_or_else(|| {
            corpus_err(format!(
                "{id}: wrapper line cites master line {} beyond the master file",
                line.source_line
            ))
        })?;
        if line.normalized_root {
            normalized_lines += 1;
            if master_line != root.original_line.as_bytes()
                || line.text != root.replacement_template
                || line.source_line != root.line_number
            {
                return Err(corpus_err(format!(
                    "{id}: normalized wrapper line {} does not match the frozen root normalization",
                    line.source_line
                )));
            }
        } else {
            if line.text.contains(STAGE_PLACEHOLDER) || master_line != line.text.as_bytes() {
                return Err(corpus_err(format!(
                    "{id}: wrapper line {:?} is not verbatim master line {}",
                    line.text, line.source_line
                )));
            }
            verified += 1;
        }
    }
    if normalized_lines != 1 {
        return Err(corpus_err(format!(
            "{id}: an Option 2 wrapper must contain exactly one normalized root line (found {normalized_lines})"
        )));
    }
    let rendered = render_stage_template(&seq.wrapper_template)?;
    let applied = AppliedOption2Wrapper {
        wrapper_relative_staging_path: seq.wrapper_relative_staging_path.clone(),
        before_sha256: template_sha,
        after_sha256: sha256_hex(rendered.as_bytes()),
        prelude_source_relative_path: seq.prelude_source.relative_path.clone(),
        prelude_source_sha256: seq.prelude_source.sha256.clone(),
        verbatim_master_lines_verified: verified,
        sequence: seq.sequence.clone(),
    };
    Ok((rendered, applied))
}

// ---------------------------------------------------------------------------------------------
// Staging plan + harness script
// ---------------------------------------------------------------------------------------------

fn ancestors_of(path: &str) -> impl Iterator<Item = &str> {
    path.match_indices('/').map(move |(idx, _)| &path[..idx])
}

fn quote_stata_path(path: &str) -> Result<String, DifferentialError> {
    if path.contains(['"', '`', '$', '\n', '\r']) {
        return Err(corpus_err(format!(
            "path {path:?} cannot be quoted safely in the harness script"
        )));
    }
    Ok(format!("\"{path}\""))
}

/// First harness line: the stage-root global (cwd == staging root when it runs).
#[must_use]
pub fn harness_stage_root_line() -> String {
    format!("global {STAGE_ROOT_GLOBAL} \"`c(pwd)'\"")
}

/// Relative staging paths of every staged file (inputs, ZIP members, pinned dependency files,
/// Option 2 wrapper), derived from frozen metadata only.
pub fn planned_staging_paths(
    frozen: &CandidatesFrozen,
    candidate: &FrozenCandidate,
) -> Result<Vec<String>, DifferentialError> {
    let mut paths = Vec::new();
    for input in &candidate.input_files {
        if let Some(archive) = &input.archive {
            paths.extend(
                archive
                    .zip_members_allowlist
                    .iter()
                    .map(|m| m.relative_staging_path.clone()),
            );
        } else if let Some(path) = &input.relative_staging_path {
            paths.push(path.clone());
        } else {
            return Err(corpus_err(format!(
                "{}: input {} has no relative_staging_path",
                candidate.workflow_id, input.original_filename
            )));
        }
    }
    for pkg in pinned_dependency_packages(frozen, candidate)? {
        paths.extend(pkg.files.iter().map(|f| f.relative_staging_path.clone()));
    }
    if let Some(seq) = &candidate.subscript_sequence {
        paths.push(seq.wrapper_relative_staging_path.clone());
    }
    Ok(paths)
}

/// The harness `.do` script run by both engines for a staged workflow.
///
/// It sets the stage-root global, prepends the declared project-local adopath entries (first
/// listed = highest priority), creates the empty `staging_directories`, changes to the declared
/// working directory and runs the entrypoint, followed by one observation checkpoint that
/// captures every declared output file and the terminal estimation results.
pub fn harness_do_script(
    candidate: &FrozenCandidate,
    staged_paths: &[String],
) -> Result<String, DifferentialError> {
    let mut existing_dirs: BTreeSet<&str> = BTreeSet::new();
    for path in staged_paths {
        existing_dirs.extend(ancestors_of(path));
    }
    let mut s = String::new();
    s.push_str(&format!(
        "* Rustata replication-workflow harness (AIE-62): {}\n",
        candidate.workflow_id
    ));
    s.push_str(&harness_stage_root_line());
    s.push('\n');
    for dir in candidate.adopath_prepend.iter().rev() {
        validate_safe_relative_path(dir).map_err(corpus_err)?;
        if !existing_dirs.contains(dir.as_str()) {
            return Err(corpus_err(format!(
                "{}: adopath_prepend {dir:?} holds no staged file",
                candidate.workflow_id
            )));
        }
        s.push_str(&format!("adopath ++ \"`c(pwd)'/{dir}\"\n"));
    }
    let mut made: BTreeSet<String> = BTreeSet::new();
    for dir in &candidate.staging_directories {
        validate_safe_relative_path(dir).map_err(corpus_err)?;
        let full = format!("{dir}/");
        for prefix in ancestors_of(&full) {
            if existing_dirs.contains(prefix) || !made.insert(prefix.to_string()) {
                continue;
            }
            s.push_str(&format!("mkdir {}\n", quote_stata_path(prefix)?));
        }
    }
    let wd = candidate.working_directory.as_str();
    let entry = &candidate.entrypoint;
    validate_safe_relative_path(entry).map_err(corpus_err)?;
    if !staged_paths.iter().any(|p| p == entry) {
        return Err(corpus_err(format!(
            "{}: entrypoint {entry:?} is not staged",
            candidate.workflow_id
        )));
    }
    quote_stata_path(entry)?;
    let do_target = if wd.is_empty() {
        entry.clone()
    } else {
        validate_safe_relative_path(wd).map_err(corpus_err)?;
        if !existing_dirs.contains(wd) {
            return Err(corpus_err(format!(
                "{}: working_directory {wd:?} holds no staged file",
                candidate.workflow_id
            )));
        }
        s.push_str(&format!("cd {}\n", quote_stata_path(wd)?));
        entry
            .strip_prefix(&format!("{wd}/"))
            .map_or_else(|| format!("{STAGE_ROOT_REFERENCE}/{entry}"), str::to_string)
    };
    s.push_str(&format!("do \"{do_target}\"\n"));
    s.push_str(DEFAULT_OBSERVATION_MARKER);
    s.push('\n');
    Ok(s)
}

fn output_decoder(name: &str) -> Result<OutputDecoder, DifferentialError> {
    Ok(match name {
        "dta" => OutputDecoder::Dta,
        "xlsx" => OutputDecoder::Xlsx,
        "latex_table" => OutputDecoder::LatexTable,
        "text_table" => OutputDecoder::TextTable,
        "csv_table" => OutputDecoder::CsvTable,
        "bytes" => OutputDecoder::Bytes,
        other => return Err(corpus_err(format!("unknown output decoder {other:?}"))),
    })
}

/// A workflow staged as a bwrap-confined differential case.
#[derive(Debug, Clone, PartialEq)]
pub struct StagedWorkflow {
    pub case: DiffCase,
    pub harness_do_script: String,
    pub inputs: Vec<StagedInput>,
    pub root_normalization: Option<AppliedRootNormalization>,
    pub option2_wrapper: Option<AppliedOption2Wrapper>,
}

fn ado_pin_policy(
    candidate: &FrozenCandidate,
    staging_path: &str,
    sha256: &str,
) -> Result<PinPolicy, DifferentialError> {
    let mut flag: Option<bool> = None;
    for ado in &candidate.expected_disk_ados {
        if ado.relative_path == staging_path {
            if ado.sha256 != sha256 {
                return Err(corpus_err(format!(
                    "{}: expected_disk_ados pins {staging_path} at {} but the input is {sha256}",
                    candidate.workflow_id, ado.sha256
                )));
            }
            flag = Some(ado.community_ado);
        }
    }
    for dep in &candidate.stata_dependency_packages {
        for file in dep.files.iter().flatten() {
            if file.relative_path == staging_path {
                if file.sha256 != sha256 {
                    return Err(corpus_err(format!(
                        "{}: dependency {} pins {staging_path} at {} but the input is {sha256}",
                        candidate.workflow_id, dep.name, file.sha256
                    )));
                }
                let community = dep.community_ado.unwrap_or(false);
                if flag.is_some_and(|f| f != community) {
                    return Err(corpus_err(format!(
                        "{}: conflicting community_ado flags for {staging_path}",
                        candidate.workflow_id
                    )));
                }
                flag = Some(community);
            }
        }
    }
    match flag {
        Some(true) => Ok(PinPolicy::CommunityAdo),
        Some(false) => Ok(PinPolicy::Strict),
        None => Err(corpus_err(format!(
            "{}: executable input {staging_path} is not pinned by expected_disk_ados or stata_dependency_packages",
            candidate.workflow_id
        ))),
    }
}

fn is_executable_fixture(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    [".ado", ".mata", ".class"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

/// Stage a frozen workflow from the verified cache as a bwrap-confined differential case.
///
/// Fails closed (never downloads) when the cache is missing or any pinned input, Option 2
/// master, or dependency file is absent or corrupt. The staging tree holds ONLY the declared
/// inputs; a declared expected output or excluded pre-shipped output is never staged.
pub fn stage_workflow_case(
    frozen: &CandidatesFrozen,
    candidate: &FrozenCandidate,
    cache: &CorpusCache,
) -> Result<StagedWorkflow, DifferentialError> {
    let id = &candidate.workflow_id;
    cache.require_present()?;
    if !candidate.is_admissible() {
        return Err(corpus_err(format!(
            "{id} is not admissible (predicted {} / clean_room {}); it is never staged",
            candidate.pre_execution_assessment.predicted_outcome,
            candidate.static_screen.clean_room_result
        )));
    }
    let specs = cache_file_specs(frozen, candidate)?;
    let mut verified_bytes: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for spec in &specs {
        let bytes = cache.read_verified(spec)?;
        verified_bytes.insert(spec.cache_rel_path.clone(), bytes);
    }
    ensure_zip_members(candidate, cache)?;

    let mut case = DiffCase::workflow(id.clone(), String::new());
    let mut inputs: Vec<StagedInput> = Vec::new();
    let mut root_applied: Option<AppliedRootNormalization> = None;
    let mut wrapper_applied: Option<AppliedOption2Wrapper> = None;
    let deposit_root = candidate
        .root_normalization
        .as_ref()
        .filter(|_| candidate.entrypoint_kind == EntrypointKind::DepositFile);

    for input in &candidate.input_files {
        let source_sha = input.sha256.clone().unwrap_or_default();
        let cache_rel = deposit_cache_rel(candidate, input.file_id, &input.original_filename)?;
        if let Some(archive) = &input.archive {
            for member in &archive.zip_members_allowlist {
                let member_rel = zip_member_cache_rel(candidate, input.file_id, member)?;
                // Read + verify ONCE; exactly these bytes are scanned and staged (no
                // cache-to-stage re-read).
                let bytes = cache.read_verified_rel(
                    &member_rel,
                    &member.sha256,
                    Some(member.byte_length),
                    id,
                )?;
                let path = &member.relative_staging_path;
                let pin = if is_executable_fixture(path) {
                    Some(ado_pin_policy(candidate, path, &member.sha256)?)
                } else {
                    None
                };
                case = case.with_input_file(path.clone(), bytes);
                inputs.push(StagedInput {
                    relative_staging_path: path.clone(),
                    origin: InputOrigin::ZipMember,
                    source_url: Some(input.download_url.clone()),
                    file_id: Some(input.file_id),
                    cache_path: Some(member_rel),
                    byte_length: member.byte_length,
                    sha256: member.sha256.clone(),
                    staged_sha256: member.sha256.clone(),
                    normalized: false,
                    pin,
                });
            }
            continue;
        }
        let path = input.relative_staging_path.clone().ok_or_else(|| {
            corpus_err(format!(
                "{id}: input {} has no staging path",
                input.original_filename
            ))
        })?;
        if let Some(deposit_path) = &input.deposit_relative_path
            && !deposit_path.eq_ignore_ascii_case(&path)
        {
            return Err(corpus_err(format!(
                "{id}: staging rename {deposit_path} -> {path} is not a case-only rename"
            )));
        }
        let pin = if is_executable_fixture(&path) {
            Some(ado_pin_policy(candidate, &path, &source_sha)?)
        } else {
            None
        };
        let mut staged_sha = source_sha.clone();
        let mut normalized = false;
        if let Some(root) = deposit_root.filter(|root| root.relative_path == path) {
            let original = &verified_bytes[&cache_rel];
            let rendered_line = render_stage_template(&root.replacement_template)?;
            let after = apply_root_normalization(
                original,
                root.line_number,
                &root.original_line,
                &rendered_line,
            )?;
            staged_sha = sha256_hex(&after);
            normalized = true;
            root_applied = Some(AppliedRootNormalization {
                relative_path: root.relative_path.clone(),
                line_number: root.line_number,
                original_line: root.original_line.clone(),
                replacement_template: root.replacement_template.clone(),
                rendered_line: rendered_line.clone(),
                applied_in: "deposit_file".to_string(),
                before_sha256: source_sha.clone(),
                normalized_relative_staging_path: path.clone(),
                after_sha256: staged_sha.clone(),
                original_line_sha256: sha256_hex(root.original_line.as_bytes()),
                rendered_line_sha256: sha256_hex(rendered_line.as_bytes()),
            });
            case = case.with_input_file(path.clone(), after);
        } else {
            let bytes = verified_bytes.get(&cache_rel).cloned().ok_or_else(|| {
                corpus_err(format!("{id}: input {cache_rel} was not read and verified"))
            })?;
            case = case.with_input_file(path.clone(), bytes);
        }
        inputs.push(StagedInput {
            relative_staging_path: path,
            origin: InputOrigin::DepositFile,
            source_url: Some(input.download_url.clone()),
            file_id: Some(input.file_id),
            cache_path: Some(cache_rel),
            byte_length: input.byte_length,
            sha256: source_sha,
            staged_sha256: staged_sha,
            normalized,
            pin,
        });
    }
    if deposit_root.is_some() && root_applied.is_none() {
        return Err(corpus_err(format!(
            "{id}: root normalization targets a file that is not a staged deposit input"
        )));
    }

    for pkg in pinned_dependency_packages(frozen, candidate)? {
        for file in &pkg.files {
            let cache_rel = dependency_cache_rel(file)?;
            let pin = if file.community_ado {
                PinPolicy::CommunityAdo
            } else {
                PinPolicy::Strict
            };
            let bytes = verified_bytes.get(&cache_rel).cloned().ok_or_else(|| {
                corpus_err(format!(
                    "{id}: dependency {cache_rel} was not read and verified"
                ))
            })?;
            case = case.with_input_file(file.relative_staging_path.clone(), bytes);
            inputs.push(StagedInput {
                relative_staging_path: file.relative_staging_path.clone(),
                origin: InputOrigin::PinnedDependency,
                source_url: Some(file.url.clone()),
                file_id: None,
                cache_path: Some(cache_rel),
                byte_length: file.byte_length,
                sha256: file.sha256.clone(),
                staged_sha256: file.sha256.clone(),
                normalized: false,
                pin: Some(pin),
            });
        }
    }

    if let Some(seq) = &candidate.subscript_sequence {
        if candidate.entrypoint_kind != EntrypointKind::HarnessOption2Wrapper
            || candidate.entrypoint != seq.wrapper_relative_staging_path
        {
            return Err(corpus_err(format!(
                "{id}: subscript_sequence requires the harness_option2_wrapper entrypoint"
            )));
        }
        let master_rel = deposit_cache_rel(
            candidate,
            seq.prelude_source.file_id,
            basename(&seq.prelude_source.relative_path),
        )?;
        let (rendered, applied) =
            render_option2_wrapper(candidate, seq, &verified_bytes[&master_rel])?;
        for script in &seq.sequence {
            if !inputs.iter().any(|i| &i.relative_staging_path == script) {
                return Err(corpus_err(format!(
                    "{id}: Option 2 sequence script {script} is not a staged input"
                )));
            }
        }
        let root = candidate
            .root_normalization
            .as_ref()
            .expect("validated by render_option2_wrapper");
        let rendered_line = render_stage_template(&root.replacement_template)?;
        root_applied = Some(AppliedRootNormalization {
            relative_path: root.relative_path.clone(),
            line_number: root.line_number,
            original_line: root.original_line.clone(),
            replacement_template: root.replacement_template.clone(),
            rendered_line: rendered_line.clone(),
            applied_in: "option2_wrapper".to_string(),
            before_sha256: seq.prelude_source.sha256.clone(),
            normalized_relative_staging_path: seq.wrapper_relative_staging_path.clone(),
            after_sha256: applied.after_sha256.clone(),
            original_line_sha256: sha256_hex(root.original_line.as_bytes()),
            rendered_line_sha256: sha256_hex(rendered_line.as_bytes()),
        });
        inputs.push(StagedInput {
            relative_staging_path: seq.wrapper_relative_staging_path.clone(),
            origin: InputOrigin::HarnessWrapper,
            source_url: None,
            file_id: None,
            cache_path: None,
            byte_length: rendered.len() as u64,
            sha256: applied.before_sha256.clone(),
            staged_sha256: applied.after_sha256.clone(),
            normalized: true,
            pin: None,
        });
        case = case.with_input_file(
            seq.wrapper_relative_staging_path.clone(),
            rendered.into_bytes(),
        );
        wrapper_applied = Some(applied);
    }

    // Safety guards: unique paths, no pre-shipped / expected output staged.
    let mut staged_paths = BTreeSet::new();
    for input in &inputs {
        validate_safe_relative_path(&input.relative_staging_path).map_err(corpus_err)?;
        if !staged_paths.insert(input.relative_staging_path.as_str()) {
            return Err(corpus_err(format!(
                "{id}: staging path {} is declared twice",
                input.relative_staging_path
            )));
        }
    }
    for forbidden in candidate.excluded_preshipped_outputs.iter().chain(
        candidate
            .expected_outputs
            .iter()
            .map(|o| &o.relative_staging_path),
    ) {
        if staged_paths.contains(forbidden.as_str()) {
            return Err(corpus_err(format!(
                "{id}: pre-shipped / expected output {forbidden} would be staged as an input"
            )));
        }
    }
    let ordered_paths: Vec<String> = inputs
        .iter()
        .map(|i| i.relative_staging_path.clone())
        .collect();
    let planned: BTreeSet<String> = planned_staging_paths(frozen, candidate)?
        .into_iter()
        .collect();
    if planned != ordered_paths.iter().cloned().collect::<BTreeSet<_>>() {
        return Err(corpus_err(format!(
            "{id}: staged paths diverge from the frozen staging plan"
        )));
    }

    for input in &inputs {
        match input.pin {
            Some(PinPolicy::CommunityAdo) => {
                case = case.with_pinned_community_ado(
                    input.relative_staging_path.clone(),
                    input.staged_sha256.clone(),
                    pin_provenance(candidate, input),
                );
            }
            Some(PinPolicy::Strict) => {
                case = case.with_pinned_source(
                    input.relative_staging_path.clone(),
                    input.staged_sha256.clone(),
                    pin_provenance(candidate, input),
                );
            }
            None => {}
        }
    }

    let script = harness_do_script(candidate, &ordered_paths)?;
    case.do_script = script.clone();
    let outputs: Vec<String> = candidate
        .expected_outputs
        .iter()
        .map(|o| o.relative_staging_path.clone())
        .collect();
    // Terminal estimation observables are CAPTURED optionally here; a locked workflow turns
    // them into required-present / required-absent from its manifest evidence
    // (`apply_locked_presence`).
    case = case
        .capture_output_files(outputs)
        .optional_scalars(TERMINAL_ESTIMATION_SCALARS)
        .optional_matrices(TERMINAL_ESTIMATION_MATRICES)
        .timeout_secs(candidate.timeout_secs)
        .corpus_workflow(true)
        .with_reference_ssc_packages(reference_ssc_packages(candidate));
    for output in &candidate.expected_outputs {
        // Each output keeps its OWN tolerance (never a case-wide maximum).
        case = case
            .with_output_decoder(
                output.relative_staging_path.clone(),
                output_decoder(&output.decoder)?,
            )
            .with_output_tolerance(
                output.relative_staging_path.clone(),
                output.tolerance.abs,
                output.tolerance.rel,
            );
    }
    case.validate().map_err(corpus_err)?;
    validate_case(&case)?;
    Ok(StagedWorkflow {
        case,
        harness_do_script: script,
        inputs,
        root_normalization: root_applied,
        option2_wrapper: wrapper_applied,
    })
}

/// Reference SSC packages staged (read-only, from the reference `stata.trk`) for stata-se: the
/// dependency packages the candidate declares as installed in the reference environment.
#[must_use]
pub fn reference_ssc_packages(candidate: &FrozenCandidate) -> Vec<String> {
    let mut out: Vec<String> = candidate
        .stata_dependency_packages
        .iter()
        .filter(|pkg| pkg.reference_stata_install.is_some())
        .map(|pkg| pkg.name.to_ascii_lowercase())
        .filter(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Required-present vs required-absent terminal estimation observables of a locked workflow,
/// from its stata-se qualification evidence (a workflow without `e(b)` — or without any
/// terminal estimation — declares those observables ABSENT instead of failing as missing).
pub fn apply_locked_presence(case: &mut DiffCase, evidence: Option<&TerminalEstimation>) {
    let present = |key: &str| -> bool {
        evidence.is_some_and(|te| match key {
            "e(cmd)" => te.cmd.is_some(),
            "e(depvar)" => te.depvar.is_some(),
            "e(N)" => te.n.is_some(),
            "e(b)" => te.b_columns.is_some(),
            _ => false,
        })
    };
    for key in TERMINAL_ESTIMATION_SCALARS {
        case.optional_scalars.retain(|k| k != key);
        let target = if present(key) {
            &mut case.required_scalars
        } else {
            &mut case.absent_scalars
        };
        if !target.iter().any(|k| k == key) {
            target.push(key.to_string());
        }
    }
    for key in TERMINAL_ESTIMATION_MATRICES {
        case.optional_matrices.retain(|k| k != key);
        let target = if present(key) {
            &mut case.required_matrices
        } else {
            &mut case.absent_matrices
        };
        if !target.iter().any(|k| k == key) {
            target.push(key.to_string());
        }
    }
}

fn pin_provenance(candidate: &FrozenCandidate, input: &StagedInput) -> String {
    match input.origin {
        InputOrigin::PinnedDependency => format!(
            "hash-pinned Stata dependency package file {} ({}) for {}",
            input.relative_staging_path,
            input.source_url.as_deref().unwrap_or("?"),
            candidate.workflow_id
        ),
        _ => format!(
            "{} v{} file {} ({}), deposit-shipped in the replication bundle",
            candidate.doi,
            candidate.dataset_version,
            input
                .file_id
                .map_or_else(|| "?".to_string(), |id| id.to_string()),
            input.relative_staging_path
        ),
    }
}

/// Stage a locked workflow and verify that its staged bytes still match the manifest pins.
pub fn stage_locked_workflow(
    frozen: &CandidatesFrozen,
    locked: &LockedWorkflow,
    cache: &CorpusCache,
) -> Result<StagedWorkflow, DifferentialError> {
    let candidate = frozen.candidate(&locked.workflow_id).ok_or_else(|| {
        corpus_err(format!(
            "locked workflow {} is not a frozen candidate",
            locked.workflow_id
        ))
    })?;
    // Metadata first (before touching the cache): every locked output must carry its frozen
    // semantic reference, or the live reproduction would have nothing to be verified against.
    for output in &locked.expected_outputs {
        if output.semantic_reference.is_none() {
            return Err(corpus_err(format!(
                "{}: locked output {} has no frozen semantic reference; re-qualify the denominator",
                locked.workflow_id, output.relative_staging_path
            )));
        }
    }
    let mut staged = stage_workflow_case(frozen, candidate, cache)?;
    apply_locked_presence(
        &mut staged.case,
        locked.stata_se_qualification.terminal_estimation.as_ref(),
    );
    for output in locked
        .expected_outputs
        .iter()
        .filter(|o| o.row_order_invariant)
    {
        staged.case = staged
            .case
            .clone()
            .with_row_order_invariant_output(output.relative_staging_path.clone());
    }
    staged.case.validate().map_err(corpus_err)?;
    if staged.inputs != locked.input_files {
        return Err(corpus_err(format!(
            "{}: staged inputs differ from the locked manifest pins",
            locked.workflow_id
        )));
    }
    if staged.root_normalization != locked.root_normalization
        || staged.option2_wrapper != locked.option2_wrapper
    {
        return Err(corpus_err(format!(
            "{}: root normalization / Option 2 wrapper fingerprints differ from the manifest",
            locked.workflow_id
        )));
    }
    let script_sha = sha256_hex(staged.harness_do_script.as_bytes());
    if script_sha != locked.harness_do_script_sha256 {
        return Err(corpus_err(format!(
            "{}: harness script hashes to {script_sha}, manifest pins {}",
            locked.workflow_id, locked.harness_do_script_sha256
        )));
    }
    Ok(staged)
}

// ---------------------------------------------------------------------------------------------
// Observable verification
// ---------------------------------------------------------------------------------------------

/// Verification of one freshly produced output file.
#[derive(Debug, Clone, PartialEq)]
pub struct OutputCheck {
    pub relative_staging_path: String,
    pub decoder: String,
    pub sha256: String,
    pub byte_length: u64,
    pub summary: String,
    pub semantic: SemanticReference,
    /// Row-multiset digests, for an output the case declares row-order-invariant.
    pub multiset: Option<MultisetDigests>,
}

/// Outcome of [`verify_workflow_observables`].
#[derive(Debug, Clone, PartialEq)]
pub struct WorkflowVerification {
    pub eof_completed: bool,
    pub eof_rc: i32,
    pub eof_diagnostic: Option<String>,
    pub outputs: Vec<OutputCheck>,
    pub missing_outputs: Vec<String>,
    pub undecodable_outputs: Vec<(String, String)>,
    pub terminal_estimation: Option<TerminalEstimation>,
}

impl WorkflowVerification {
    /// Clean EOF and every declared output freshly produced and decodable.
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.eof_completed
            && self.eof_rc == 0
            && self.missing_outputs.is_empty()
            && self.undecodable_outputs.is_empty()
    }

    /// Human-readable failure summary (empty when [`Self::is_ok`]).
    #[must_use]
    pub fn failures(&self) -> Vec<String> {
        let mut out = Vec::new();
        if !self.eof_completed || self.eof_rc != 0 {
            out.push(format!(
                "eof_completed={} eof_rc={} diagnostic={:?}",
                self.eof_completed, self.eof_rc, self.eof_diagnostic
            ));
        }
        for path in &self.missing_outputs {
            out.push(format!("expected output {path} was not produced"));
        }
        for (path, reason) in &self.undecodable_outputs {
            out.push(format!("expected output {path} does not decode: {reason}"));
        }
        out
    }
}

/// Decode an output as the comparator will and summarize its content.
pub fn decode_output(
    case: &DiffCase,
    path: &str,
    decoder: OutputDecoder,
    bytes: &[u8],
) -> Result<String, String> {
    if bytes.is_empty() {
        return Err("empty file".to_string());
    }
    let mut mismatches: Vec<ParityMismatch> = Vec::new();
    let summary = match decoder {
        OutputDecoder::Dta => {
            compare_dta_bytes(case, path, bytes, bytes, &mut mismatches)?;
            let tmp = tempfile::Builder::new()
                .prefix("rustata-bundle-output-")
                .suffix(".dta")
                .tempfile()
                .map_err(|err| err.to_string())?;
            fs::write(tmp.path(), bytes).map_err(|err| err.to_string())?;
            let snap = crate::dta_snapshot::read_dta_snapshot(tmp.path())
                .map_err(|err| err.to_string())?;
            if snap.variables.is_empty() {
                return Err("dataset has no variables".to_string());
            }
            format!("dta: {} obs x {} vars", snap.n_obs, snap.variables.len())
        }
        OutputDecoder::Xlsx => {
            compare_xlsx_bytes(case, path, bytes, bytes, &mut mismatches)?;
            "xlsx: decoded".to_string()
        }
        OutputDecoder::CsvTable => {
            compare_csv_bytes(case, path, bytes, bytes, &mut mismatches)?;
            table_summary("csv", bytes)?
        }
        OutputDecoder::TextTable | OutputDecoder::LatexTable => {
            compare_text_table_bytes(case, path, bytes, bytes, decoder, &mut mismatches)?;
            table_summary(
                if decoder == OutputDecoder::LatexTable {
                    "latex"
                } else {
                    "text"
                },
                bytes,
            )?
        }
        OutputDecoder::Bytes => format!("bytes: {}", bytes.len()),
    };
    if !mismatches.is_empty() {
        return Err(format!(
            "self-comparison reported {} mismatches",
            mismatches.len()
        ));
    }
    Ok(summary)
}

fn table_summary(kind: &str, bytes: &[u8]) -> Result<String, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "not UTF-8".to_string())?;
    let lines = text.lines().filter(|l| !l.trim().is_empty()).count();
    let decoder = match kind {
        "latex" => OutputDecoder::LatexTable,
        "csv" => OutputDecoder::CsvTable,
        _ => OutputDecoder::TextTable,
    };
    let data = table_data_numeric_count(decoder, bytes)?;
    if data < MIN_TABLE_DATA_NUMBERS {
        return Err(format!(
            "degenerate table: {data} data value(s) outside captions / column numbering (need >= {MIN_TABLE_DATA_NUMBERS})"
        ));
    }
    Ok(format!(
        "{kind}: {lines} non-empty lines, {data} data values"
    ))
}

/// Minimum count of DATA numbers (not caption `Table 1` / `Panel 2`, column indices `(1)`, or
/// LaTeX layout arguments) a table output must carry.
pub const MIN_TABLE_DATA_NUMBERS: usize = 2;

const CAPTION_WORDS: [&str; 9] = [
    "table", "figure", "panel", "appendix", "column", "columns", "model", "exhibit", "part",
];

/// Lines of a table output as `(text, numeric)` cells: text/LaTeX tables are tokenized per line;
/// CSV rows per field (a field is numeric only when it is exactly one numeric literal).
fn table_cells(decoder: OutputDecoder, bytes: &[u8]) -> Result<Vec<Vec<TableCell>>, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "not UTF-8".to_string())?;
    if decoder == OutputDecoder::CsvTable {
        return Ok(crate::compare::csv_rows_for_reference(text)?
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|field| match crate::compare::csv_field_number(&field) {
                        Some(v) => TableCell::Num(v, exact_value_token(v, Some(field.trim()))),
                        None => TableCell::Text(field),
                    })
                    .collect()
            })
            .collect());
    }
    Ok(crate::compare::table_line_tokens(text, decoder)
        .into_iter()
        .map(|line| {
            line.into_iter()
                .map(|(value, text)| match value {
                    Some(v) => TableCell::Num(v, exact_value_token(v, Some(&text))),
                    None => TableCell::Text(text),
                })
                .collect()
        })
        .collect())
}

/// A table cell: a number (`f64` value plus its EXACT identity token, see
/// [`exact_value_token`]) or text.
#[derive(Debug, Clone, PartialEq)]
enum TableCell {
    Num(f64, String),
    Text(String),
}

/// Exact identity token of a numeric value, hashed into the exact digest: the CANONICAL EXACT
/// DECIMAL ([`ExactDecimal::canonical`]: every zero spelling is `0`, any other value
/// `[-]d0[.d1...dk]e<exp>` with an arbitrary-length exponent) of
/// - the written decimal literal, when there is one (table cells: `1.50` -> `1.5e0`,
///   `-0.00` -> `0`, `9007199254740993` -> `9.007199254740993e15`,
///   `1e-99999999999999999999` -> `1e-99999999999999999999`, never rounded through an `f64`);
/// - otherwise the `f64`'s shortest round-trip text (`.dta` / `.xlsx` doubles), which
///   identifies the `f64` uniquely (`-0.0` and `0.0` are both `0`).
///
/// Non-finite values without a decimal literal keep their text (`inf`, `-inf`, `NaN`). Two
/// values share a token exactly when they are the same number, so `9007199254740993` and
/// `9007199254740992.0` (the same `f64`) always produce DIFFERENT exact digests while `-0.00`
/// and `0` produce the same one.
#[must_use]
pub fn exact_value_token(value: f64, literal: Option<&str>) -> String {
    use crate::compare::ExactDecimal;
    let shortest = format!("{value:?}");
    literal
        .and_then(ExactDecimal::parse)
        .or_else(|| ExactDecimal::parse(&shortest))
        .map_or(shortest, |exact| exact.canonical())
}

/// The kept value `(v, token)` is INSIDE the `f64` range: `v` is finite AND the exact decimal
/// its token spells does not exceed `f64::MAX` in magnitude, compared EXACTLY
/// ([`crate::compare::ExactDecimal::exceeds_f64_range`]). `1.7976931348623158e308` and
/// `-1.7976931348623158e308` parse to the finite `±f64::MAX` (round to nearest) but are out of
/// range. Correct rounding maps a decimal above `f64::MAX` to `±f64::MAX` or `±inf` only, so
/// only a value of magnitude `f64::MAX` needs the exact comparison.
fn within_f64_range(v: f64, token: &str) -> bool {
    if !v.is_finite() {
        return false;
    }
    if v.abs() < f64::MAX {
        return true;
    }
    crate::compare::ExactDecimal::parse(token).is_some_and(|exact| !exact.exceeds_f64_range())
}

/// The token is a canonical exact decimal (`0`, or a digit after an optional `-`), not the text
/// of a non-finite `f64` (`inf`, `-inf`, `NaN`).
fn is_exact_decimal_token(token: &str) -> bool {
    token
        .strip_prefix('-')
        .unwrap_or(token)
        .bytes()
        .next()
        .is_some_and(|b| b.is_ascii_digit())
}

/// Count of numbers in a table that are DATA (see [`MIN_TABLE_DATA_NUMBERS`]).
pub fn table_data_numeric_count(decoder: OutputDecoder, bytes: &[u8]) -> Result<usize, String> {
    let mut count = 0usize;
    for line in table_cells(decoder, bytes)? {
        for (idx, cell) in line.iter().enumerate() {
            let TableCell::Num(value, _) = cell else {
                continue;
            };
            let before = idx
                .checked_sub(1)
                .and_then(|i| line.get(i))
                .and_then(|c| match c {
                    TableCell::Text(t) => Some(t.to_ascii_lowercase()),
                    TableCell::Num(..) => None,
                })
                .unwrap_or_default();
            let after = line
                .get(idx + 1)
                .and_then(|c| match c {
                    TableCell::Text(t) => Some(t.as_str()),
                    TableCell::Num(..) => None,
                })
                .unwrap_or("");
            let last_word = before
                .rsplit(|c: char| !c.is_ascii_alphanumeric())
                .find(|w| !w.is_empty())
                .unwrap_or("");
            let caption =
                CAPTION_WORDS.contains(&last_word) && before.trim_end().ends_with(last_word);
            let column_index = before.ends_with('(')
                && after.starts_with(')')
                && value.fract() == 0.0
                && *value >= 0.0
                && *value < 1000.0;
            let latex_layout = before.ends_with("\\multicolumn{")
                || before.ends_with("\\multirow{")
                || before.ends_with("\\cline{")
                || before.ends_with("\\cmidrule(lr){")
                || before.ends_with("\\cmidrule{")
                || before.ends_with("\\setcounter{table}{")
                || before.ends_with("\\\\[");
            if !(caption || column_index || latex_layout) {
                count += 1;
            }
        }
    }
    Ok(count)
}

/// Frozen semantic reference of one locked expected output. It records only shape, digests and
/// numeric aggregates (never payload content: every string is hashed into `schema_digest`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SemanticReference {
    /// Decoder used (`latex_table`, `text_table`, `csv_table`, `dta`, `xlsx`, `bytes`).
    pub decoder: String,
    /// Shape: tables `[lines, max cells per line]`; `.dta` `[observations, variables]`; xlsx
    /// `[sheets, rows, columns]`; bytes `[length]`.
    pub dims: Vec<u64>,
    /// SHA-256 over the ORDERED, TYPED cell positions: one record per cell with its row / column
    /// and kind (`N` finite number, `M<tag>` missing value, `T`/`S` text with the SHA-256 of the
    /// string, xlsx cell kinds), plus `.dta` variable metadata (hashed names / labels / formats /
    /// value-label names, storage types) and xlsx sheet names (hashed). Moving a missing value
    /// or a string between rows / columns changes it; strings are only ever hashed.
    pub schema_digest: String,
    /// Numeric values: every finite value plus every written literal beyond the `f64` range
    /// (`1e400`), which is pinned by its exact decimal in the digests.
    pub numeric_count: u64,
    /// Missing numeric values (`.dta`).
    pub missing_count: u64,
    /// `f64` sum of the numeric values; `None` when it is not a finite `f64` (two `1e308`
    /// overflow) or when a value is itself beyond the `f64` range. A finite sum serializes as
    /// the same JSON number the former plain `f64` field did, so frozen manifests stay
    /// byte-identical; the digests still pin every cell when it is `None`.
    #[serde(default)]
    pub numeric_sum: Option<f64>,
    /// `f64` sum of absolute values; `None` exactly like [`Self::numeric_sum`].
    #[serde(default)]
    pub numeric_abs_sum: Option<f64>,
    /// `f64` minimum; `None` without numeric values or when a value is beyond the `f64` range.
    pub numeric_min: Option<f64>,
    /// `f64` maximum; `None` like [`Self::numeric_min`].
    pub numeric_max: Option<f64>,
    /// Data numbers of a table (excluding captions / column numbering); `0` for non-tables.
    pub data_numeric_count: u64,
    /// SHA-256 of every numeric value in order, as its EXACT identity token ([`exact_value_token`]:
    /// the canonical exact decimal of the written literal, or of the `f64`'s shortest round-trip
    /// text): exact digest.
    pub exact_digest: String,
    /// SHA-256 of every numeric value quantized at the RECORDED tolerance
    /// (`quantization_abs_tol`, `quantization_rel_tol`; see [`quantize_value`]): equal quantized
    /// tokens imply the values agree within that tolerance. At zero tolerance it equals the
    /// exact digest (exact matching only). An integer-storage `.dta` cell (`byte` / `int` /
    /// `long`) is always quantized at ZERO tolerance ([`quantize_cell`]), exactly as parity
    /// compares integer storage, so a quantized match never hides a changed integer (a frozen
    /// `.dta` reference quantized before that rule can then only match on its exact digest).
    pub quantized_digest: String,
    /// Absolute tolerance the quantized digest was computed at.
    pub quantization_abs_tol: f64,
    /// Relative tolerance the quantized digest was computed at.
    pub quantization_rel_tol: f64,
    /// `.dta` only: SHA-256 of [`dta_metadata_records`], i.e. EVERY piece of dataset metadata
    /// parity compares exactly (variable names / storage types / labels / formats / value-label
    /// attachments in order, the dataset label, every value-label set with its full
    /// `(code, text)` mapping, every characteristic and the sort keys). It does not depend on
    /// the row order, so it is verified in the ordered AND the order-invariant mode whenever the
    /// frozen reference carries it. `None` for other decoders, and for a `.dta` reference frozen
    /// before it existed (`refresh_manifest_semantic_references` pins it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dta_metadata_digest: Option<String>,
}

/// Streaming SHA-256 over newline-terminated schema records.
struct SchemaHasher(Sha256);

impl SchemaHasher {
    fn new() -> Self {
        Self(Sha256::new())
    }

    fn record(&mut self, line: &str) {
        self.0.update(line.as_bytes());
        self.0.update(b"\n");
    }

    fn finish(self) -> String {
        let digest = self.0.finalize();
        let mut out = String::with_capacity(64);
        for byte in digest {
            out.push_str(&format!("{byte:02x}"));
        }
        out
    }
}

/// SHA-256 of a string cell / label (strings are hashed into the schema, never stored).
fn hashed(text: &str) -> String {
    sha256_hex(text.as_bytes())
}

/// Unbiased binary exponent `floor(log2 |v|)` of a finite non-zero `v`, read from its bits
/// (exact, unlike `log2().floor()` near powers of two); subnormals report the minimum normal
/// exponent (their step is then bounded by the absolute tolerance or is finer than needed).
fn binary_exponent(v: f64) -> i32 {
    let biased = i32::try_from((v.to_bits() >> 52) & 0x7ff).unwrap_or(0);
    if biased == 0 { -1022 } else { biased - 1023 }
}

/// 2^52: beyond this many quantization steps an `f64` bucket index no longer has integer
/// precision (and eventually overflows to infinity), so equal buckets would not be sound.
const MAX_SOUND_QUANTIZATION_STEPS: f64 = 4_503_599_627_370_496.0;

/// Quantization token of the `f64` value `v` at `(abs_tol, rel_tol)` (see [`quantize_exact`]).
#[must_use]
pub fn quantize_value(v: f64, abs_tol: f64, rel_tol: f64) -> String {
    quantize_exact(v, &exact_value_token(v, None), abs_tol, rel_tol)
}

/// Quantization token of a value (`f64` `v`, exact identity token `exact` from
/// [`exact_value_token`]) at `(abs_tol, rel_tol)`:
/// `step = 0.5 * max(abs_tol, rel_tol * 2^floor(log2|v|))`, token = `round(v / step)` tagged
/// with the step regime (`A` absolute; `R<e>` relative within binade `e`). Two values with the
/// SAME token differ by less than `step <= max(abs_tol, rel_tol * |v|)`, so a quantized-digest
/// match is sound at the recorded tolerance. Zero tolerance is exact-only (`X` + the exact
/// token).
///
/// Where no sound bucket exists the token falls back to the exact value (`exact:<token>`): a
/// zero / non-finite step, `v / step` non-finite or beyond 2^52 steps (`abs_tol = 1e-310` on
/// `1.0` vs `2.0` would otherwise saturate both to the same infinite bucket), a relative step
/// on a subnormal, or a literal whose `f64` overflowed, underflowed to zero or rounded to a
/// subnormal (its exact token differs from the `f64`'s own), so e.g. `1e-400` and `2e-400`
/// never share the `A0` bucket of the `f64` `0.0` they both round to.
#[must_use]
pub fn quantize_exact(v: f64, exact: &str, abs_tol: f64, rel_tol: f64) -> String {
    if abs_tol <= 0.0 && rel_tol <= 0.0 {
        return format!("X{exact}");
    }
    let exact_only = || format!("exact:{exact}");
    if !v.is_finite() || ((v == 0.0 || v.is_subnormal()) && exact != exact_value_token(v, None)) {
        return exact_only();
    }
    let round = |x: f64| -> String {
        let r = x.round();
        if r == 0.0 {
            "0".to_string()
        } else {
            format!("{r:.0}")
        }
    };
    if v == 0.0 {
        return if abs_tol > 0.0 {
            "A0".to_string()
        } else {
            "Z".to_string()
        };
    }
    let e = binary_exponent(v);
    let rel_step = rel_tol * 2f64.powi(e);
    let (tag, step) = if abs_tol >= rel_step {
        ("A".to_string(), 0.5 * abs_tol)
    } else if v.is_subnormal() {
        return exact_only();
    } else {
        (format!("R{e}:"), 0.5 * rel_step)
    };
    let steps = v / step;
    if step == 0.0
        || !step.is_finite()
        || !steps.is_finite()
        || steps.abs() > MAX_SOUND_QUANTIZATION_STEPS
    {
        return exact_only();
    }
    format!("{tag}{}", round(steps))
}

/// Quantization token of one numeric cell (`exact`: its [`exact_value_token`]). An
/// integer-storage `.dta` cell (`byte` / `int` / `long`, `integer_storage`) is quantized at ZERO
/// tolerance, i.e. pinned to its exact value, because parity (`compare.rs`) compares integer
/// storage exactly: at a relative tolerance of `1e-6` the `long` IDs `100000001` and
/// `100000002` would otherwise share a bucket. Every other value is quantized at
/// `(abs_tol, rel_tol)` ([`quantize_exact`]).
#[must_use]
pub fn quantize_cell(
    v: f64,
    exact: &str,
    integer_storage: bool,
    abs_tol: f64,
    rel_tol: f64,
) -> String {
    if integer_storage {
        quantize_exact(v, exact, 0.0, 0.0)
    } else {
        quantize_exact(v, exact, abs_tol, rel_tol)
    }
}

fn digest_lines(lines: &[String]) -> String {
    sha256_hex(lines.join("\n").as_bytes())
}

/// The hashed record of `.dta` variable `col`: name, storage type, label, display format and
/// value-label attachment. Its text is part of every frozen `.dta` `schema_digest`, so it must
/// never change.
fn dta_variable_record(col: usize, var: &crate::schema::VariableSnapshot) -> String {
    let optional = |text: Option<&str>| text.map_or_else(|| "-".to_string(), hashed);
    format!(
        "var {col} {} {:?} {} {} {}",
        hashed(&var.name),
        var.storage_type,
        optional(var.label.as_deref()),
        hashed(&var.display_format),
        optional(var.value_label_name.as_deref()),
    )
}

/// Every piece of `.dta` dataset metadata parity (`compare.rs`) compares EXACTLY, as hashed
/// records (strings are only ever hashed): the variable count and, per variable in order, its
/// name, storage type, label, display format and value-label attachment; the dataset label;
/// every value-label set (sorted by name) with its full `(code, text)` mapping; every
/// characteristic (sorted by `(target, name)`) with its value; and the sort keys in order. A
/// changed label text, characteristic, sort key or attachment changes the records even when
/// every width and name stays the same.
fn dta_metadata_records(snap: &crate::schema::DatasetSnapshot) -> Vec<String> {
    let optional = |text: Option<&str>| text.map_or_else(|| "-".to_string(), hashed);
    let mut records = vec![format!("vars {}", snap.variables.len())];
    for (col, var) in snap.variables.iter().enumerate() {
        records.push(dta_variable_record(col, var));
    }
    records.push(format!(
        "dataset_label {}",
        optional(snap.dataset_label.as_deref())
    ));
    records.push(format!("value_label_sets {}", snap.value_labels.len()));
    for (name, mapping) in &snap.value_labels {
        let name = hashed(name);
        records.push(format!("value_label_set {name} {}", mapping.len()));
        for (code, text) in mapping {
            records.push(format!("value_label_entry {name} {code} {}", hashed(text)));
        }
    }
    records.push(format!("characteristics {}", snap.characteristics.len()));
    for ((target, name), value) in &snap.characteristics {
        records.push(format!(
            "characteristic {} {} {}",
            hashed(target),
            hashed(name),
            hashed(value)
        ));
    }
    records.push(format!("sort_keys {}", snap.sort_keys.len()));
    for (position, key) in snap.sort_keys.iter().enumerate() {
        records.push(format!("sort_key {position} {}", hashed(key)));
    }
    records
}

/// One numeric value of an output: its `f64`, its exact identity token ([`exact_value_token`])
/// and whether it is an integer-storage `.dta` cell (quantized at zero tolerance, see
/// [`quantize_cell`]).
struct NumericValue {
    value: f64,
    token: String,
    integer_storage: bool,
}

impl NumericValue {
    fn new(value: f64, token: String) -> Self {
        Self {
            value,
            token,
            integer_storage: false,
        }
    }
}

struct NumericAcc {
    /// Every numeric value with its exact identity token and storage class.
    values: Vec<NumericValue>,
    missing: u64,
}

impl NumericAcc {
    const fn new() -> Self {
        Self {
            values: Vec::new(),
            missing: 0,
        }
    }

    fn finish(
        self,
        decoder: &str,
        dims: Vec<u64>,
        schema: SchemaHasher,
        data_numeric_count: u64,
        (abs_tol, rel_tol): (f64, f64),
    ) -> SemanticReference {
        // Every finite value, plus any written literal beyond f64 range (an exact-decimal token
        // whose f64 overflowed), enters the counts and digests.
        let kept: Vec<&NumericValue> = self
            .values
            .iter()
            .filter(|n| n.value.is_finite() || is_exact_decimal_token(&n.token))
            .collect();
        // The f64 aggregates describe EVERY kept value or nothing: with a value beyond the f64
        // range they are `None` (the exact and quantized digests pin every cell), and a sum
        // that overflows the f64 range is `None` rather than an unserializable infinity. "Beyond
        // the range" is decided on the EXACT decimal, not on the rounded `f64`
        // (`1.7976931348623158e308` rounds down to the finite `f64::MAX` but exceeds it).
        let representable = kept.iter().all(|n| within_f64_range(n.value, &n.token));
        let finite: Vec<f64> = if representable {
            kept.iter().map(|n| n.value).collect()
        } else {
            Vec::new()
        };
        let finite_sum = |sum: f64| (representable && sum.is_finite()).then_some(sum);
        let exact: Vec<String> = kept.iter().map(|n| n.token.clone()).collect();
        let quantized: Vec<String> = kept
            .iter()
            .map(|n| quantize_cell(n.value, &n.token, n.integer_storage, abs_tol, rel_tol))
            .collect();
        SemanticReference {
            decoder: decoder.to_string(),
            dims,
            schema_digest: schema.finish(),
            numeric_count: kept.len() as u64,
            missing_count: self.missing,
            numeric_sum: finite_sum(finite.iter().sum()),
            numeric_abs_sum: finite_sum(finite.iter().map(|v| v.abs()).sum()),
            numeric_min: finite.iter().copied().reduce(f64::min),
            numeric_max: finite.iter().copied().reduce(f64::max),
            data_numeric_count,
            exact_digest: digest_lines(&exact),
            quantized_digest: digest_lines(&quantized),
            quantization_abs_tol: abs_tol,
            quantization_rel_tol: rel_tol,
            dta_metadata_digest: None,
        }
    }
}

fn decoder_label(decoder: OutputDecoder) -> &'static str {
    match decoder {
        OutputDecoder::Bytes => "bytes",
        OutputDecoder::Dta => "dta",
        OutputDecoder::Xlsx => "xlsx",
        OutputDecoder::TextTable => "text_table",
        OutputDecoder::LatexTable => "latex_table",
        OutputDecoder::CsvTable => "csv_table",
    }
}

/// Compute the semantic reference of an output's bytes under `decoder`, quantizing numeric
/// values at the output's declared `(abs_tol, rel_tol)` (recorded in the reference).
pub fn semantic_reference(
    decoder: OutputDecoder,
    bytes: &[u8],
    abs_tol: f64,
    rel_tol: f64,
) -> Result<SemanticReference, String> {
    if !(abs_tol.is_finite() && rel_tol.is_finite() && abs_tol >= 0.0 && rel_tol >= 0.0) {
        return Err(format!(
            "invalid quantization tolerance (abs {abs_tol}, rel {rel_tol})"
        ));
    }
    let tolerance = (abs_tol, rel_tol);
    let label = decoder_label(decoder);
    let mut acc = NumericAcc::new();
    let mut schema = SchemaHasher::new();
    match decoder {
        OutputDecoder::TextTable | OutputDecoder::LatexTable | OutputDecoder::CsvTable => {
            let lines = table_cells(decoder, bytes)?;
            let mut width = 0usize;
            for (row, line) in lines.iter().enumerate() {
                width = width.max(line.len());
                schema.record(&format!("row {row} {}", line.len()));
                for (col, cell) in line.iter().enumerate() {
                    match cell {
                        TableCell::Num(v, token) => {
                            acc.values.push(NumericValue::new(*v, token.clone()));
                            schema.record(&format!("cell {row} {col} N"));
                        }
                        TableCell::Text(t) => {
                            schema.record(&format!("cell {row} {col} T {}", hashed(t)));
                        }
                    }
                }
            }
            let data = table_data_numeric_count(decoder, bytes)? as u64;
            Ok(acc.finish(
                label,
                vec![lines.len() as u64, width as u64],
                schema,
                data,
                tolerance,
            ))
        }
        OutputDecoder::Dta => {
            let tmp = tempfile::Builder::new()
                .prefix("rustata-semantic-")
                .suffix(".dta")
                .tempfile()
                .map_err(|err| err.to_string())?;
            fs::write(tmp.path(), bytes).map_err(|err| err.to_string())?;
            let snap = crate::dta_snapshot::read_dta_snapshot(tmp.path())
                .map_err(|err| err.to_string())?;
            for (col, var) in snap.variables.iter().enumerate() {
                schema.record(&dta_variable_record(col, var));
            }
            for (col, var) in snap.variables.iter().enumerate() {
                let integer_storage = var.storage_type.is_integer();
                for (row, cell) in var.values.iter().enumerate() {
                    use crate::schema::{CellValue, NumericCell};
                    match cell {
                        CellValue::Numeric(NumericCell::Finite(v)) => {
                            acc.values.push(NumericValue {
                                value: *v,
                                token: exact_value_token(*v, None),
                                integer_storage,
                            });
                            schema.record(&format!("cell {row} {col} N"));
                        }
                        CellValue::Numeric(NumericCell::Missing(tag)) => {
                            acc.missing += 1;
                            schema.record(&format!("cell {row} {col} M {tag:?}"));
                        }
                        CellValue::Str(text) => {
                            schema.record(&format!("cell {row} {col} S {}", hashed(text)));
                        }
                        CellValue::StrLText(text) => {
                            schema.record(&format!("cell {row} {col} L {}", hashed(text)));
                        }
                        CellValue::StrBytes(raw) => {
                            schema.record(&format!("cell {row} {col} B {}", sha256_hex(raw)));
                        }
                        CellValue::StrLBinary(raw) => {
                            schema.record(&format!("cell {row} {col} LB {}", sha256_hex(raw)));
                        }
                    }
                }
            }
            let mut reference = acc.finish(
                label,
                vec![snap.n_obs as u64, snap.variables.len() as u64],
                schema,
                0,
                tolerance,
            );
            reference.dta_metadata_digest = Some(digest_lines(&dta_metadata_records(&snap)));
            Ok(reference)
        }
        OutputDecoder::Xlsx => {
            let sheets = crate::compare::xlsx_cells_for_reference(bytes)?;
            let (mut rows, mut cols) = (0usize, 0usize);
            for (sheet, (name, grid)) in sheets.iter().enumerate() {
                schema.record(&format!("sheet {sheet} {}", hashed(name)));
                rows = rows.max(grid.len());
                for (row, cells) in grid.iter().enumerate() {
                    cols = cols.max(cells.len());
                    schema.record(&format!("row {sheet} {row} {}", cells.len()));
                    for (col, (kind, value, text)) in cells.iter().enumerate() {
                        if let Some(v) = value {
                            acc.values
                                .push(NumericValue::new(*v, exact_value_token(*v, None)));
                            schema.record(&format!("cell {sheet} {row} {col} {kind} N"));
                        } else {
                            schema.record(&format!(
                                "cell {sheet} {row} {col} {kind} T {}",
                                hashed(text)
                            ));
                        }
                    }
                }
            }
            Ok(acc.finish(
                label,
                vec![sheets.len() as u64, rows as u64, cols as u64],
                schema,
                0,
                tolerance,
            ))
        }
        OutputDecoder::Bytes => {
            schema.record(&sha256_hex(bytes));
            Ok(acc.finish(label, vec![bytes.len() as u64], schema, 0, tolerance))
        }
    }
}

/// Verify `actual` against a frozen `reference` within `(abs, rel)`: decoder, shape, schema
/// digest and value counts must match exactly, numeric aggregates must agree within the
/// output's tolerance, and the exact or quantized numeric digest must match. The requested
/// tolerance may never be TIGHTER than the frozen quantization tolerance (a quantized match only
/// proves agreement within the recorded tolerance), and `actual` must be quantized at the
/// recorded tolerance.
pub fn verify_semantic_reference(
    reference: &SemanticReference,
    actual: &SemanticReference,
    abs_tol: f64,
    rel_tol: f64,
) -> Result<(), String> {
    verify_semantic_reference_with(reference, actual, abs_tol, rel_tol, true)
}

/// [`verify_semantic_reference`] restricted to the checks that do not depend on ROW ORDER, for a
/// row-order-invariant output: decoder, dims, numeric / missing / data counts, the
/// numeric sum, |sum|, min and max within tolerance, and the `.dta` metadata digest when the
/// reference pins it. The ordered schema / exact / quantized digests are skipped; the rows
/// themselves are pinned by [`MultisetDigests`] and the 1-to-1 row multiset match against the
/// live reference engine.
pub fn verify_semantic_reference_order_invariant(
    reference: &SemanticReference,
    actual: &SemanticReference,
    abs_tol: f64,
    rel_tol: f64,
) -> Result<(), String> {
    verify_semantic_reference_with(reference, actual, abs_tol, rel_tol, false)
}

fn verify_semantic_reference_with(
    reference: &SemanticReference,
    actual: &SemanticReference,
    abs_tol: f64,
    rel_tol: f64,
    ordered: bool,
) -> Result<(), String> {
    let mut problems = Vec::new();
    if abs_tol < reference.quantization_abs_tol || rel_tol < reference.quantization_rel_tol {
        problems.push(format!(
            "requested tolerance (abs {abs_tol}, rel {rel_tol}) is tighter than the frozen quantization tolerance (abs {}, rel {})",
            reference.quantization_abs_tol, reference.quantization_rel_tol
        ));
    }
    if actual.quantization_abs_tol.to_bits() != reference.quantization_abs_tol.to_bits()
        || actual.quantization_rel_tol.to_bits() != reference.quantization_rel_tol.to_bits()
    {
        problems.push(format!(
            "candidate quantized at (abs {}, rel {}) but the frozen reference at (abs {}, rel {})",
            actual.quantization_abs_tol,
            actual.quantization_rel_tol,
            reference.quantization_abs_tol,
            reference.quantization_rel_tol
        ));
    }
    if reference.decoder != actual.decoder {
        problems.push(format!(
            "decoder {} != frozen {}",
            actual.decoder, reference.decoder
        ));
    }
    if reference.dims != actual.dims {
        problems.push(format!(
            "dims {:?} != frozen {:?}",
            actual.dims, reference.dims
        ));
    }
    if ordered && reference.schema_digest != actual.schema_digest {
        problems.push("schema digest differs from the frozen reference".to_string());
    }
    // Row-order independent, so checked in both modes whenever the reference pins it.
    if let Some(frozen) = &reference.dta_metadata_digest
        && actual.dta_metadata_digest.as_ref() != Some(frozen)
    {
        problems.push(
            ".dta metadata (variables, dataset label, value-label mappings, characteristics, sort keys) differs from the frozen reference"
                .to_string(),
        );
    }
    if reference.numeric_count != actual.numeric_count
        || reference.missing_count != actual.missing_count
        || reference.data_numeric_count != actual.data_numeric_count
    {
        problems.push(format!(
            "value counts (numeric {}, missing {}, data {}) != frozen ({}, {}, {})",
            actual.numeric_count,
            actual.missing_count,
            actual.data_numeric_count,
            reference.numeric_count,
            reference.missing_count,
            reference.data_numeric_count
        ));
    }
    // Aggregates are finite `f64`s here (`None` when not representable), so the bound is never
    // `NaN`; a bound that overflows to infinity only admits (the digests still decide).
    let within = |a: f64, b: f64, scale: f64, n: f64| -> bool {
        let bound = abs_tol * n.max(1.0) + if rel_tol > 0.0 { rel_tol * scale } else { 0.0 };
        (a - b).abs() <= bound
    };
    let n = reference.numeric_count as f64;
    // Relative scale of the sums: the larger frozen / actual |sum| where representable, else the
    // magnitudes of the sums themselves.
    let sum_scale = |a: f64, r: f64| -> f64 {
        [reference.numeric_abs_sum, actual.numeric_abs_sum]
            .into_iter()
            .flatten()
            .fold(a.abs().max(r.abs()), f64::max)
    };
    for (label, a, r) in [
        ("sum", actual.numeric_sum, reference.numeric_sum),
        ("|sum|", actual.numeric_abs_sum, reference.numeric_abs_sum),
    ] {
        match (a, r) {
            (Some(a), Some(r)) if within(a, r, sum_scale(a, r), n) => {}
            (Some(a), Some(r)) => problems.push(format!(
                "numeric {label} {a} drifts from frozen {r} beyond the output tolerance"
            )),
            // Both overflowed / beyond the f64 range: the digests below pin every cell.
            (None, None) => {}
            _ => problems.push(format!(
                "numeric {label} {a:?} != frozen {r:?} (exactly one is not a finite f64)"
            )),
        }
    }
    for (label, a, r) in [
        ("min", actual.numeric_min, reference.numeric_min),
        ("max", actual.numeric_max, reference.numeric_max),
    ] {
        match (a, r) {
            (Some(a), Some(r)) if within(a, r, a.abs().max(r.abs()), 1.0) => {}
            (None, None) => {}
            _ => problems.push(format!("numeric {label} {a:?} != frozen {r:?}")),
        }
    }
    if ordered
        && reference.exact_digest != actual.exact_digest
        && reference.quantized_digest != actual.quantized_digest
    {
        problems.push("neither the exact nor the quantized numeric digest matches".to_string());
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

/// Row-order-invariant digests of a `.dta` / CSV output. The header (CSV first line)
/// or the FULL `.dta` metadata ([`dta_metadata_records`]: variables, dataset label, value-label
/// mappings, characteristics, sort keys) is recorded IN PLACE; every data row becomes one
/// whole-row record and the records are hashed as a SORTED MULTISET. Any permutation of the rows
/// keeps all three digests; a changed, duplicated, dropped or column-reordered row, or any
/// metadata parity compares exactly, changes them. Integer-storage `.dta` cells are pinned
/// exactly even in the quantized digest ([`quantize_cell`]), as parity compares them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MultisetDigests {
    pub decoder: String,
    /// Data rows (CSV lines after the header; `.dta` observations).
    pub rows: u64,
    /// Header / metadata records plus the sorted per-row SHAPE records (per column: `N` number,
    /// `M<tag>` missing, `T`/`S`/... with the SHA-256 of the string).
    pub multiset_schema_digest: String,
    /// Header / metadata plus the sorted per-row records carrying every number as its exact
    /// identity token ([`exact_value_token`]).
    pub multiset_exact_digest: String,
    /// Header / metadata plus the sorted per-row records carrying every number quantized at the
    /// recorded tolerance, integer-storage `.dta` cells at zero tolerance ([`quantize_cell`]).
    pub multiset_quantized_digest: String,
    pub quantization_abs_tol: f64,
    pub quantization_rel_tol: f64,
}

/// One cell of a multiset row record: its shape, or a number (exact identity token and storage
/// class).
enum MultisetCell {
    Shape(String),
    Number(NumericValue),
}

/// Header records and data rows of a `.dta` / CSV output for [`multiset_digests`].
fn multiset_rows(
    decoder: OutputDecoder,
    bytes: &[u8],
) -> Result<(Vec<String>, Vec<Vec<MultisetCell>>), String> {
    use crate::schema::{CellValue, NumericCell};
    let mut header: Vec<String> = Vec::new();
    let mut rows: Vec<Vec<MultisetCell>> = Vec::new();
    match decoder {
        OutputDecoder::CsvTable => {
            let mut lines = table_cells(decoder, bytes)?.into_iter();
            if let Some(first) = lines.next() {
                header.push(format!("header {}", first.len()));
                for (col, cell) in first.iter().enumerate() {
                    header.push(match cell {
                        TableCell::Num(_, token) => format!("header {col} N {token}"),
                        TableCell::Text(t) => format!("header {col} T {}", hashed(t)),
                    });
                }
            }
            for line in lines {
                rows.push(
                    line.into_iter()
                        .map(|cell| match cell {
                            TableCell::Num(v, token) => {
                                MultisetCell::Number(NumericValue::new(v, token))
                            }
                            TableCell::Text(t) => MultisetCell::Shape(format!("T {}", hashed(&t))),
                        })
                        .collect(),
                );
            }
        }
        OutputDecoder::Dta => {
            let tmp = tempfile::Builder::new()
                .prefix("rustata-multiset-")
                .suffix(".dta")
                .tempfile()
                .map_err(|err| err.to_string())?;
            fs::write(tmp.path(), bytes).map_err(|err| err.to_string())?;
            let snap = crate::dta_snapshot::read_dta_snapshot(tmp.path())
                .map_err(|err| err.to_string())?;
            header = dta_metadata_records(&snap);
            for row in 0..snap.n_obs {
                rows.push(
                    snap.variables
                        .iter()
                        .map(|var| match &var.values[row] {
                            CellValue::Numeric(NumericCell::Finite(v)) => {
                                MultisetCell::Number(NumericValue {
                                    value: *v,
                                    token: exact_value_token(*v, None),
                                    integer_storage: var.storage_type.is_integer(),
                                })
                            }
                            CellValue::Numeric(NumericCell::Missing(tag)) => {
                                MultisetCell::Shape(format!("M {tag:?}"))
                            }
                            CellValue::Str(text) => {
                                MultisetCell::Shape(format!("S {}", hashed(text)))
                            }
                            CellValue::StrLText(text) => {
                                MultisetCell::Shape(format!("L {}", hashed(text)))
                            }
                            CellValue::StrBytes(raw) => {
                                MultisetCell::Shape(format!("B {}", sha256_hex(raw)))
                            }
                            CellValue::StrLBinary(raw) => {
                                MultisetCell::Shape(format!("LB {}", sha256_hex(raw)))
                            }
                        })
                        .collect(),
                );
            }
        }
        other => {
            return Err(format!(
                "row-order-invariant digests are defined for dta and csv_table outputs only, not {}",
                decoder_label(other)
            ));
        }
    }
    Ok((header, rows))
}

/// Compute the [`MultisetDigests`] of an output's bytes (`dta` / `csv_table` only).
pub fn multiset_digests(
    decoder: OutputDecoder,
    bytes: &[u8],
    abs_tol: f64,
    rel_tol: f64,
) -> Result<MultisetDigests, String> {
    if !(abs_tol.is_finite() && rel_tol.is_finite() && abs_tol >= 0.0 && rel_tol >= 0.0) {
        return Err(format!(
            "invalid quantization tolerance (abs {abs_tol}, rel {rel_tol})"
        ));
    }
    let (header, rows) = multiset_rows(decoder, bytes)?;
    let digest = |number: &dyn Fn(&NumericValue) -> String| -> String {
        let mut records: Vec<String> = rows
            .iter()
            .map(|row| {
                let cells: Vec<String> = row
                    .iter()
                    .map(|cell| match cell {
                        MultisetCell::Shape(shape) => shape.clone(),
                        MultisetCell::Number(n) => number(n),
                    })
                    .collect();
                format!("row {} | {}", cells.len(), cells.join(" | "))
            })
            .collect();
        records.sort_unstable();
        let mut lines = header.clone();
        lines.push(format!("rows {}", records.len()));
        lines.extend(records);
        digest_lines(&lines)
    };
    Ok(MultisetDigests {
        decoder: decoder_label(decoder).to_string(),
        rows: rows.len() as u64,
        multiset_schema_digest: digest(&|_| "N".to_string()),
        multiset_exact_digest: digest(&|n| format!("N {}", n.token)),
        multiset_quantized_digest: digest(&|n| {
            format!(
                "N {}",
                quantize_cell(n.value, &n.token, n.integer_storage, abs_tol, rel_tol)
            )
        }),
        quantization_abs_tol: abs_tol,
        quantization_rel_tol: rel_tol,
    })
}

/// Verify `actual` multiset digests against `expected` (the live reference engine's): same
/// decoder, row count and quantization tolerance, the SAME schema multiset, and the exact or the
/// quantized multiset digest.
pub fn verify_multiset_digests(
    expected: &MultisetDigests,
    actual: &MultisetDigests,
) -> Result<(), String> {
    let mut problems = Vec::new();
    if expected.decoder != actual.decoder || expected.rows != actual.rows {
        problems.push(format!(
            "{} with {} rows != expected {} with {} rows",
            actual.decoder, actual.rows, expected.decoder, expected.rows
        ));
    }
    if expected.quantization_abs_tol.to_bits() != actual.quantization_abs_tol.to_bits()
        || expected.quantization_rel_tol.to_bits() != actual.quantization_rel_tol.to_bits()
    {
        problems.push("multiset digests quantized at a different tolerance".to_string());
    }
    if expected.multiset_schema_digest != actual.multiset_schema_digest {
        problems.push("row-multiset schema digest differs".to_string());
    }
    if expected.multiset_exact_digest != actual.multiset_exact_digest
        && expected.multiset_quantized_digest != actual.multiset_quantized_digest
    {
        problems
            .push("neither the exact nor the quantized row-multiset digest matches".to_string());
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

fn scalar_string(run: &CapturedRun, key: &str) -> Option<String> {
    match run.checkpoints.first()?.scalars.get(key)? {
        ScalarValue::String(s) => Some(s.clone()),
        _ => None,
    }
}

/// Verify a completed run: clean EOF (`eof_completed`, `eof_rc == 0`) and every declared output
/// freshly produced in the clean staging tree (never staged as an input) and decodable.
pub fn verify_workflow_observables(
    candidate: &FrozenCandidate,
    case: &DiffCase,
    run: &CapturedRun,
) -> WorkflowVerification {
    let checkpoint = run.checkpoints.first();
    let mut verification = WorkflowVerification {
        eof_completed: run.eof_completed,
        eof_rc: run.eof_rc,
        eof_diagnostic: run.eof_diagnostic.clone(),
        outputs: Vec::new(),
        missing_outputs: Vec::new(),
        undecodable_outputs: Vec::new(),
        terminal_estimation: None,
    };
    for output in &candidate.expected_outputs {
        let path = &output.relative_staging_path;
        let staged_as_input =
            case.input_files.contains_key(path) || case.host_input_files.contains_key(path);
        let bytes = checkpoint
            .filter(|c| c.completed)
            .and_then(|c| c.output_files.get(path));
        let Some(bytes) = bytes.filter(|_| !staged_as_input) else {
            verification.missing_outputs.push(path.clone());
            continue;
        };
        let decoder = case.output_decoder(path);
        let (abs_tol, rel_tol) = case.output_tolerance(path);
        let decoded = decode_output(case, path, decoder, bytes).and_then(|summary| {
            let semantic = semantic_reference(decoder, bytes, abs_tol, rel_tol)?;
            let multiset = case
                .output_row_order_invariant(path)
                .then(|| multiset_digests(decoder, bytes, abs_tol, rel_tol))
                .transpose()?;
            Ok((summary, semantic, multiset))
        });
        match decoded {
            Ok((summary, semantic, multiset)) => verification.outputs.push(OutputCheck {
                relative_staging_path: path.clone(),
                decoder: output.decoder.clone(),
                sha256: sha256_hex(bytes),
                byte_length: bytes.len() as u64,
                summary,
                semantic,
                multiset,
            }),
            Err(reason) => verification
                .undecodable_outputs
                .push((path.clone(), reason)),
        }
    }
    if let Some(cp) = checkpoint.filter(|c| c.completed) {
        let n = match cp.scalars.get("e(N)") {
            Some(ScalarValue::Float(v)) => Some(*v),
            _ => None,
        };
        let b_columns = cp.matrices.get("e(b)").map(|m| m.cols);
        let cmd = scalar_string(run, "e(cmd)");
        let depvar = scalar_string(run, "e(depvar)");
        if cmd.is_some() || depvar.is_some() || n.is_some() || b_columns.is_some() {
            verification.terminal_estimation = Some(TerminalEstimation {
                cmd,
                depvar,
                n,
                b_columns,
            });
        }
    }
    verification
}

/// Resolve each frozen `source_line` (`<file>:<line>[-<line>] ...`) to a staged script.
pub fn resolve_estimate_sources(
    candidate: &FrozenCandidate,
    staged: &StagedWorkflow,
) -> Result<Vec<LockedExpectedEstimate>, DifferentialError> {
    let mut out = Vec::new();
    for estimate in &candidate.expected_estimates {
        // `<file>:<line>[-<line>][ (note)]`; file names may contain spaces.
        let source = &estimate.source_line;
        let colon = source
            .match_indices(':')
            .map(|(idx, _)| idx)
            .find(|idx| {
                source[idx + 1..]
                    .bytes()
                    .next()
                    .is_some_and(|b| b.is_ascii_digit())
            })
            .ok_or_else(|| {
                corpus_err(format!(
                    "{}: estimate {} source_line {source:?} is not <file>:<line>",
                    candidate.workflow_id, estimate.name
                ))
            })?;
        let file = &source[..colon];
        let digits: String = source[colon + 1..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        let start: usize = digits.parse().ok().filter(|n| *n > 0).ok_or_else(|| {
            corpus_err(format!(
                "{}: estimate {} has no line number in {:?}",
                candidate.workflow_id, estimate.name, estimate.source_line
            ))
        })?;
        let matches: Vec<&StagedInput> = staged
            .inputs
            .iter()
            .filter(|i| {
                i.relative_staging_path == file
                    || i.relative_staging_path.ends_with(&format!("/{file}"))
            })
            .collect();
        let [input] = matches.as_slice() else {
            return Err(corpus_err(format!(
                "{}: estimate {} source file {file:?} resolves to {} staged files",
                candidate.workflow_id,
                estimate.name,
                matches.len()
            )));
        };
        let bytes = staged
            .case
            .input_files
            .get(&input.relative_staging_path)
            .cloned()
            .map_or_else(
                || {
                    staged
                        .case
                        .host_input_files
                        .get(&input.relative_staging_path)
                        .map(fs::read)
                        .transpose()
                },
                |b| Ok(Some(b)),
            )?
            .unwrap_or_default();
        if source_line(&bytes, start).is_none() {
            return Err(corpus_err(format!(
                "{}: estimate {} cites line {start} beyond {}",
                candidate.workflow_id, estimate.name, input.relative_staging_path
            )));
        }
        out.push(LockedExpectedEstimate {
            estimate: estimate.clone(),
            source_relative_staging_path: input.relative_staging_path.clone(),
            source_line_start: start,
            row_order_invariant: false,
        });
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Manifest amendments
// ---------------------------------------------------------------------------------------------

/// Frozen-candidate fields a [`ManifestAmendment`] may replace wholesale (`before` = frozen
/// value, `after` = locked value). Staging never reads them, so the staged inputs, harness
/// script and their pins are unchanged by such an amendment.
pub const AMENDABLE_CANDIDATE_FIELDS: [&str; 2] = ["expected_disk_ados", "expected_estimates"];

/// Amendment field of an output's row-order flag.
#[must_use]
pub fn output_row_order_field(relative_staging_path: &str) -> String {
    format!("expected_outputs[{relative_staging_path}].row_order_invariant")
}

/// Amendment field of a declared estimate's row-order flag.
#[must_use]
pub fn estimate_row_order_field(name: &str) -> String {
    format!("expected_estimates[{name}].row_order_invariant")
}

/// `candidate` with every candidate-field amendment for its workflow applied. Each amendment's
/// `before` must equal the frozen value EXACTLY (an amendment never silently rebases), and the
/// amended candidate must still deserialize as typed frozen metadata.
pub fn amended_candidate(
    candidate: &FrozenCandidate,
    amendments: &[ManifestAmendment],
) -> Result<FrozenCandidate, DifferentialError> {
    let id = &candidate.workflow_id;
    let mut value = serde_json::to_value(candidate)
        .map_err(|err| corpus_err(format!("{id}: frozen candidate does not serialize: {err}")))?;
    let mut changed = false;
    for amendment in amendments.iter().filter(|a| &a.workflow_id == id) {
        let field = amendment.field.as_str();
        if !AMENDABLE_CANDIDATE_FIELDS.contains(&field) {
            continue;
        }
        let slot = value
            .get_mut(field)
            .ok_or_else(|| corpus_err(format!("{id}: frozen candidate has no field {field}")))?;
        if *slot != amendment.before {
            return Err(corpus_err(format!(
                "{id}: amendment of {field} ({}) records a `before` that is not the frozen value",
                amendment.ticket
            )));
        }
        slot.clone_from(&amendment.after);
        changed = true;
    }
    if !changed {
        return Ok(candidate.clone());
    }
    serde_json::from_value(value).map_err(|err| {
        corpus_err(format!(
            "{id}: amended candidate is not typed metadata: {err}"
        ))
    })
}

/// The locked declared estimates of `candidate` under `amendments`: the amended candidate's
/// estimates resolved against the staged scripts, with every recorded row-order flag applied.
pub fn expected_locked_estimates(
    candidate: &FrozenCandidate,
    amendments: &[ManifestAmendment],
    staged: &StagedWorkflow,
) -> Result<Vec<LockedExpectedEstimate>, DifferentialError> {
    let amended = amended_candidate(candidate, amendments)?;
    let mut resolved = resolve_estimate_sources(&amended, staged)?;
    for estimate in &mut resolved {
        let field = estimate_row_order_field(&estimate.estimate.name);
        estimate.row_order_invariant = amendments.iter().any(|a| {
            a.workflow_id == candidate.workflow_id
                && a.field == field
                && a.after == Value::Bool(true)
        });
    }
    Ok(resolved)
}

fn is_iso_date(date: &str) -> bool {
    let bytes = date.as_bytes();
    bytes.len() == 10
        && bytes.iter().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                *b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}

/// Verify every recorded amendment of `manifest` against the frozen queue, and that the locked
/// workflows carry NO unrecorded deviation of an amendable field or row-order flag:
/// - every amendment is complete (ticket, ISO date, reason), names a locked workflow and a
///   known field once, and changes something (`before != after`);
/// - a candidate-field amendment's `before` is the frozen value and its `after` the locked one;
/// - a row-order flag amendment goes `false` -> `true` for an existing output / estimate whose
///   locked flag is set;
/// - every locked flag that is set is recorded, and every amendable locked field equals its
///   frozen value unless an amendment records the change;
/// - every declared output carries every frozen provenance field verbatim
///   ([`locked_output_drift`]: path, kind, comparator, tolerance, `produced_by`, decoder, pin).
pub fn verify_manifest_amendments(
    manifest: &BundleManifest,
    frozen: &CandidatesFrozen,
) -> Result<(), String> {
    let mut problems = Vec::new();
    let mut seen: BTreeSet<(&str, &str)> = BTreeSet::new();
    for a in &manifest.manifest_amendments {
        let label = format!("amendment {} {} {}", a.ticket, a.workflow_id, a.field);
        if a.ticket.trim().is_empty() || a.reason.trim().is_empty() || !is_iso_date(&a.date) {
            problems.push(format!("{label}: ticket, ISO date and reason are required"));
        }
        if a.before == a.after {
            problems.push(format!("{label}: before == after (nothing amended)"));
        }
        if !seen.insert((a.workflow_id.as_str(), a.field.as_str())) {
            problems.push(format!("{label}: recorded twice"));
        }
        let Some(locked) = manifest
            .workflows
            .iter()
            .find(|w| w.workflow_id == a.workflow_id)
        else {
            problems.push(format!("{label}: not a locked workflow"));
            continue;
        };
        let flag = |locked_flag: Option<bool>| -> Option<String> {
            match locked_flag {
                None => Some(format!("{label}: names no locked entry")),
                Some(_) if a.before != Value::Bool(false) || a.after != Value::Bool(true) => Some(
                    format!("{label}: a row-order flag amendment goes false -> true"),
                ),
                Some(false) => Some(format!("{label}: the locked flag is not set")),
                Some(true) => None,
            }
        };
        let issue = if AMENDABLE_CANDIDATE_FIELDS.contains(&a.field.as_str()) {
            None
        } else if let Some(entry) = locked
            .expected_outputs
            .iter()
            .find(|o| output_row_order_field(&o.relative_staging_path) == a.field)
        {
            flag(Some(entry.row_order_invariant))
        } else if let Some(entry) = locked
            .expected_estimates
            .iter()
            .find(|e| estimate_row_order_field(&e.estimate.name) == a.field)
        {
            flag(Some(entry.row_order_invariant))
        } else if a.field.ends_with("].row_order_invariant") {
            flag(None)
        } else {
            Some(format!("{label}: not an amendable field"))
        };
        problems.extend(issue);
    }
    for locked in &manifest.workflows {
        let id = locked.workflow_id.as_str();
        let recorded = |field: &str| seen.contains(&(id, field));
        for o in locked
            .expected_outputs
            .iter()
            .filter(|o| o.row_order_invariant)
        {
            if !recorded(&output_row_order_field(&o.relative_staging_path)) {
                problems.push(format!(
                    "{id}: output {} is row-order-invariant without a recorded amendment",
                    o.relative_staging_path
                ));
            }
        }
        for e in locked
            .expected_estimates
            .iter()
            .filter(|e| e.row_order_invariant)
        {
            if !recorded(&estimate_row_order_field(&e.estimate.name)) {
                problems.push(format!(
                    "{id}: estimate {} is row-order-invariant without a recorded amendment",
                    e.estimate.name
                ));
            }
        }
        let Some(candidate) = frozen.candidate(id) else {
            problems.push(format!("{id}: not a frozen candidate"));
            continue;
        };
        let amended = match amended_candidate(candidate, &manifest.manifest_amendments) {
            Ok(amended) => amended,
            Err(err) => {
                problems.push(err.to_string());
                continue;
            }
        };
        if locked.expected_disk_ados != amended.expected_disk_ados {
            problems.push(format!(
                "{id}: expected_disk_ados deviate from the frozen candidate without a matching amendment"
            ));
        }
        let estimates: Vec<&ExpectedEstimate> = locked
            .expected_estimates
            .iter()
            .map(|e| &e.estimate)
            .collect();
        if estimates != amended.expected_estimates.iter().collect::<Vec<_>>() {
            problems.push(format!(
                "{id}: expected_estimates deviate from the frozen candidate without a matching amendment"
            ));
        }
        problems.extend(
            locked_output_drift(locked, &amended)
                .into_iter()
                .map(|drift| format!("{id}: {drift}")),
        );
    }
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems.join("; "))
    }
}

/// Every deviation of `locked`'s declared outputs from the frozen candidate's: the same outputs
/// in the same order, each carrying EVERY frozen provenance field verbatim (staging path, kind,
/// comparator, tolerance, `produced_by`, decoder, and the frozen `sha256` pin when there is
/// one). No amendment can change an output's declaration (only its row-order flag), so any
/// deviation is unrecorded drift. The frozen output is destructured exhaustively: a new
/// [`ExpectedOutput`] field does not compile until it is compared here.
#[must_use]
pub fn locked_output_drift(locked: &LockedWorkflow, candidate: &FrozenCandidate) -> Vec<String> {
    let mut drift = Vec::new();
    if locked.expected_outputs.len() != candidate.expected_outputs.len() {
        drift.push(format!(
            "declares {} expected outputs, the frozen candidate {}",
            locked.expected_outputs.len(),
            candidate.expected_outputs.len()
        ));
    }
    for (index, (output, declared)) in locked
        .expected_outputs
        .iter()
        .zip(&candidate.expected_outputs)
        .enumerate()
    {
        let ExpectedOutput {
            relative_staging_path,
            kind,
            comparator,
            tolerance,
            produced_by,
            decoder,
            sha256,
        } = declared;
        let mut field = |name: &str, locked_value: String, frozen_value: String| {
            if locked_value != frozen_value {
                drift.push(format!(
                    "expected_outputs[{index}] ({relative_staging_path}).{name} is {locked_value} but the frozen candidate declares {frozen_value} (an output declaration is never amendable)"
                ));
            }
        };
        field(
            "relative_staging_path",
            format!("{:?}", output.relative_staging_path),
            format!("{relative_staging_path:?}"),
        );
        field("kind", format!("{:?}", output.kind), format!("{kind:?}"));
        field(
            "comparator",
            format!("{:?}", output.comparator),
            format!("{comparator:?}"),
        );
        // `{:?}` of an `f64` is its shortest round-trip text: equal texts are the same `f64`.
        field(
            "tolerance",
            format!("{:?}", output.tolerance),
            format!("{tolerance:?}"),
        );
        field(
            "produced_by",
            format!("{:?}", output.produced_by),
            format!("{produced_by:?}"),
        );
        field(
            "decoder",
            format!("{:?}", output.decoder),
            format!("{decoder:?}"),
        );
        if let Some(pin) = sha256 {
            field("sha256", format!("{:?}", output.sha256), format!("{pin:?}"));
        }
    }
    drift
}

// ---------------------------------------------------------------------------------------------
// Deterministic selection (5 W2 + 5 W3, >= 2 W3 Mata)
// ---------------------------------------------------------------------------------------------

/// Filled-slot counters for the frozen selection procedure.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SlotState {
    pub w2: usize,
    pub w3: usize,
    pub w3_mata: usize,
}

impl SlotState {
    /// Maximum W3 slots an ado-only workflow may fill while Mata slots stay reserved.
    #[must_use]
    pub const fn w3_ado_limit(&self) -> usize {
        W3_SLOTS - W3_MATA_RESERVED_MIN.saturating_sub(self.w3_mata)
    }

    /// `None` when a qualifying workflow of this kind would fill a slot now; otherwise the
    /// outcome label explaining why it is not executed.
    #[must_use]
    pub const fn blocked_reason(
        &self,
        stratum: Stratum,
        mata_eligible: bool,
    ) -> Option<&'static str> {
        match stratum {
            Stratum::W2 if self.w2 >= W2_SLOTS => Some(outcome::NOT_EXECUTED_STRATUM_FILLED),
            Stratum::W2 => None,
            Stratum::W3 if self.w3 >= W3_SLOTS => Some(outcome::NOT_EXECUTED_STRATUM_FILLED),
            Stratum::W3 if !mata_eligible && self.w3 >= self.w3_ado_limit() => {
                Some(outcome::NOT_EXECUTED_W3_RESERVED_FOR_MATA)
            }
            Stratum::W3 => None,
        }
    }

    /// Fill a slot; returns the slot label (`W2-1` .. `W3-5`).
    pub fn fill(&mut self, stratum: Stratum, mata_eligible: bool) -> String {
        match stratum {
            Stratum::W2 => {
                self.w2 += 1;
                format!("W2-{}", self.w2)
            }
            Stratum::W3 => {
                self.w3 += 1;
                if mata_eligible {
                    self.w3_mata += 1;
                }
                format!("W3-{}", self.w3)
            }
        }
    }

    #[must_use]
    pub const fn is_complete(&self) -> bool {
        self.w2 == W2_SLOTS && self.w3 == W3_SLOTS && self.w3_mata >= W3_MATA_RESERVED_MIN
    }
}

/// One candidate's selection-relevant facts, in frozen order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectionCandidate {
    pub order: u32,
    pub workflow_id: String,
    pub stratum: Stratum,
    pub mata_eligible: bool,
    pub admissible: bool,
    /// `Some(true)` = executed and qualified, `Some(false)` = executed and blocked,
    /// `None` = not executed.
    pub qualified: Option<bool>,
}

/// Selection decision for one candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionDecision {
    /// Not admissible (predicted blocked by the frozen pre-execution screen).
    PredictedBlocked,
    /// Admissible but never executed (`reason` is an outcome label).
    NotExecuted { reason: &'static str },
    /// Executed (and therefore eligible for a slot at that moment).
    Execute,
}

/// Replay the frozen selection procedure. `qualified` decides each executed candidate; the
/// returned decisions say which candidates must be executed and the slots filled.
pub fn select_workflow_denominator(
    candidates: &[SelectionCandidate],
) -> Result<Vec<(SelectionDecision, Option<String>)>, DifferentialError> {
    let mut state = SlotState::default();
    let mut out = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        if !candidate.admissible {
            if candidate.qualified.is_some() {
                return Err(corpus_err(format!(
                    "{} is not admissible but was executed",
                    candidate.workflow_id
                )));
            }
            out.push((SelectionDecision::PredictedBlocked, None));
            continue;
        }
        if let Some(reason) = state.blocked_reason(candidate.stratum, candidate.mata_eligible) {
            if candidate.qualified.is_some() {
                return Err(corpus_err(format!(
                    "{} was executed although no slot was open ({reason})",
                    candidate.workflow_id
                )));
            }
            out.push((SelectionDecision::NotExecuted { reason }, None));
            continue;
        }
        match candidate.qualified {
            Some(true) => {
                let slot = state.fill(candidate.stratum, candidate.mata_eligible);
                out.push((SelectionDecision::Execute, Some(slot)));
            }
            Some(false) => out.push((SelectionDecision::Execute, None)),
            None => {
                return Err(corpus_err(format!(
                    "{} had an open slot but was not executed",
                    candidate.workflow_id
                )));
            }
        }
    }
    if !state.is_complete() {
        return Err(corpus_err(format!(
            "workflow denominator shortfall: W2 {}/{W2_SLOTS}, W3 {}/{W3_SLOTS} (Mata {}/{W3_MATA_RESERVED_MIN}+)",
            state.w2, state.w3, state.w3_mata
        )));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Qualification (stata-se, bwrap-confined)
// ---------------------------------------------------------------------------------------------

/// Qualification result: the locked manifest and the full denominator log.
#[derive(Debug, Clone, PartialEq)]
pub struct QualificationOutcome {
    pub manifest: Option<BundleManifest>,
    pub log: DenominatorLog,
    /// `None` when exactly 5 W2 + 5 W3 (>= 2 Mata) were filled; otherwise the shortfall.
    pub shortfall: Option<String>,
}

/// UTC timestamp (`YYYY-MM-DDTHH:MM:SSZ`).
#[must_use]
pub fn utc_timestamp_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let rem = secs % 86_400;
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

fn round_secs(d: Duration) -> f64 {
    (d.as_secs_f64() * 10.0).round() / 10.0
}

fn timeout_label(timeout_secs: u64) -> &'static str {
    if timeout_secs <= 120 {
        outcome::STATA_RUNTIME_EXCEEDED_120S
    } else {
        outcome::STATA_RUNTIME_EXCEEDED_300S
    }
}

/// Execute the admissible frozen candidates strictly in `order` on `engine` (bwrap-confined
/// stata-se), fill 5 W2 + 5 W3 (>= 2 Mata) slots, and build the manifest + denominator log.
///
/// A shortfall is reported in [`QualificationOutcome::shortfall`] with the full log preserved.
pub fn qualify_frozen_candidates(
    frozen: &CandidatesFrozen,
    engine: &dyn DifferentialEngine,
    reference: &ReferenceEngineInfo,
    cache: &CorpusCache,
    mut progress: impl FnMut(&str),
) -> Result<QualificationOutcome, DifferentialError> {
    cache.require_present()?;
    let mut state = SlotState::default();
    let mut entries = Vec::new();
    let mut workflows = Vec::new();
    for candidate in &frozen.candidates {
        let mut entry = DenominatorEntry {
            order: candidate.order,
            workflow_id: candidate.workflow_id.clone(),
            doi: candidate.doi.clone(),
            stratum: candidate.stratum,
            queue: candidate.queue.clone(),
            fallback_group: candidate.fallback_group.clone(),
            mata_eligible: candidate.is_mata_eligible(),
            timeout_secs: candidate.timeout_secs,
            predicted_outcome: candidate.pre_execution_assessment.predicted_outcome.clone(),
            predicted_blockers: candidate
                .pre_execution_assessment
                .predicted_blockers
                .clone(),
            admissible: candidate.is_admissible(),
            executed: false,
            outcome_basis: String::new(),
            outcome: String::new(),
            blockers: Vec::new(),
            selected: false,
            slot: None,
            note: String::new(),
            stata_se: None,
        };
        if !entry.admissible {
            entry.outcome_basis = "frozen_pre_execution_screen".to_string();
            entry.blockers = candidate
                .pre_execution_assessment
                .predicted_blockers
                .clone();
            entry.outcome = entry
                .blockers
                .first()
                .cloned()
                .unwrap_or_else(|| outcome::CLEAN_ROOM_STATIC_REJECTION.to_string());
            entry.note = format!(
                "Not executed: the frozen pre-execution screen predicts it blocked (static clean_room {}; blockers {:?}). The harness never stages a non-admissible bundle.",
                candidate.static_screen.clean_room_result, entry.blockers
            );
            progress(&format!(
                "#{} {} predicted blocked: {}",
                candidate.order, candidate.workflow_id, entry.outcome
            ));
            entries.push(entry);
            continue;
        }
        if let Some(reason) = state.blocked_reason(candidate.stratum, candidate.is_mata_eligible())
        {
            entry.outcome_basis = "selection_quota".to_string();
            entry.outcome = reason.to_string();
            entry.note = format!(
                "Admissible but not executed: {reason} (W2 {}/{W2_SLOTS}, W3 {}/{W3_SLOTS}, W3 Mata {}) when its frozen order came up.",
                state.w2, state.w3, state.w3_mata
            );
            progress(&format!(
                "#{} {} not executed: {reason}",
                candidate.order, candidate.workflow_id
            ));
            entries.push(entry);
            continue;
        }

        entry.executed = true;
        entry.outcome_basis = "stata_se_execution".to_string();
        progress(&format!(
            "#{} {} ({} {}): staging + stata-se (timeout {}s)",
            candidate.order,
            candidate.workflow_id,
            candidate.stratum.as_str(),
            if candidate.is_mata_eligible() {
                "Mata"
            } else {
                "ado/plain"
            },
            candidate.timeout_secs
        ));
        let staged = match stage_workflow_case(frozen, candidate, cache) {
            Ok(staged) => staged,
            Err(err @ DifferentialError::CleanRoomViolation { .. }) => {
                entry.outcome = outcome::CLEAN_ROOM_STATIC_REJECTION.to_string();
                entry.blockers = vec![entry.outcome.clone()];
                entry.note = format!("Staging refused by clean_room.rs: {err}");
                entries.push(entry);
                continue;
            }
            Err(err) => return Err(err),
        };
        let started = Instant::now();
        let result = engine.execute_run(&staged.case);
        let runtime = round_secs(started.elapsed());
        let mut record = StataRunRecord {
            engine: engine.name().to_string(),
            sandbox: reference.sandbox.clone(),
            timeout_secs: candidate.timeout_secs,
            runtime_secs: runtime,
            eof_completed: false,
            eof_rc: None,
            outputs_produced: Vec::new(),
            outputs_missing: Vec::new(),
            outputs_undecodable: Vec::new(),
            diagnostic: None,
        };
        match result {
            Err(DifferentialError::EngineFailure { message, .. })
                if message.contains("timed out after") =>
            {
                entry.outcome = timeout_label(candidate.timeout_secs).to_string();
                record.diagnostic = Some(message);
            }
            Err(err @ DifferentialError::CleanRoomViolation { .. }) => {
                entry.outcome = outcome::CLEAN_ROOM_STATIC_REJECTION.to_string();
                record.diagnostic = Some(err.to_string());
            }
            Err(err) => {
                entry.outcome = outcome::STATA_REFERENCE_ERROR.to_string();
                record.diagnostic = Some(err.to_string());
            }
            Ok(run) => {
                let sandbox_ok = run
                    .confinement
                    .as_ref()
                    .is_some_and(|c| c.sandbox == "bwrap");
                let verification = verify_workflow_observables(candidate, &staged.case, &run);
                record.eof_completed = verification.eof_completed;
                record.eof_rc = Some(verification.eof_rc);
                record.outputs_produced = verification
                    .outputs
                    .iter()
                    .map(|o| o.relative_staging_path.clone())
                    .collect();
                record
                    .outputs_missing
                    .clone_from(&verification.missing_outputs);
                record.outputs_undecodable = verification
                    .undecodable_outputs
                    .iter()
                    .map(|(p, _)| p.clone())
                    .collect();
                if !sandbox_ok {
                    entry.outcome = outcome::STATA_REFERENCE_ERROR.to_string();
                    record.diagnostic = Some("run was not bwrap-confined".to_string());
                } else if !verification.eof_completed || verification.eof_rc != 0 {
                    entry.outcome = outcome::STATA_REFERENCE_ERROR.to_string();
                    // The driver's bounded abort-window tail (<= 12 non-empty lines).
                    record.diagnostic.clone_from(&verification.eof_diagnostic);
                } else if !verification.missing_outputs.is_empty() {
                    entry.outcome = outcome::EXPECTED_OUTPUT_NOT_PRODUCED.to_string();
                } else if !verification.undecodable_outputs.is_empty() {
                    entry.outcome = outcome::EXPECTED_OUTPUT_UNDECODABLE.to_string();
                    record.diagnostic = Some(
                        verification
                            .undecodable_outputs
                            .iter()
                            .map(|(p, r)| format!("{p}: {r}"))
                            .collect::<Vec<_>>()
                            .join("; "),
                    );
                } else {
                    entry.outcome = candidate.qualified_label().to_string();
                    let slot = state.fill(candidate.stratum, candidate.is_mata_eligible());
                    entry.selected = true;
                    entry.slot = Some(slot.clone());
                    workflows.push(lock_workflow(
                        candidate,
                        &staged,
                        &verification,
                        &slot,
                        reference,
                        runtime,
                    )?);
                }
            }
        }
        if entry.selected {
            entry.note = format!(
                "Executed in bwrap-confined stata-se ({runtime:.1}s of {}s); clean EOF and {} freshly produced outputs; fills slot {}.",
                candidate.timeout_secs,
                record.outputs_produced.len(),
                entry.slot.as_deref().unwrap_or("?")
            );
        } else {
            entry.blockers = vec![entry.outcome.clone()];
            entry.note = format!(
                "Executed in bwrap-confined stata-se ({runtime:.1}s of {}s) and blocked: {}.",
                candidate.timeout_secs, entry.outcome
            );
        }
        progress(&format!(
            "#{} {} -> {} ({runtime:.1}s){}",
            candidate.order,
            candidate.workflow_id,
            entry.outcome,
            record
                .diagnostic
                .as_deref()
                .map(|d| format!(": {d}"))
                .unwrap_or_default()
        ));
        entry.stata_se = Some(record);
        entries.push(entry);
    }

    let shortfall = (!state.is_complete()).then(|| {
        format!(
            "workflow denominator shortfall: W2 {}/{W2_SLOTS}, W3 {}/{W3_SLOTS} (Mata {}, need >= {W3_MATA_RESERVED_MIN})",
            state.w2, state.w3, state.w3_mata
        )
    });
    let now = utc_timestamp_now();
    let log = build_denominator_log(frozen, reference, &entries, &now);
    let manifest = shortfall.is_none().then(|| BundleManifest {
        schema: MANIFEST_SCHEMA.to_string(),
        schema_version: PHASE2_SCHEMA_VERSION,
        ticket: "AIE-62 (W2-T01) Phase 2: stata-se qualification and locked workflow denominator".to_string(),
        description: "Locked replication-workflow denominator: exactly 5 W2 + 5 W3 (>= 2 Mata-exercising W3) distinct persistent DOIs, selected in frozen order from candidates_frozen.json by bwrap-confined stata-se qualification. Each entry pins the staged inputs (SHA-256), the single applied root normalization or Option 2 wrapper (before/after SHA-256), the harness script, and the stata-se reference observables. Payload bytes live only in the untracked .rustata-corpus-cache/ (provision with the ignored provision_bundle_cache test).".to_string(),
        candidates_frozen_path: format!("{BUNDLES_DIR}/{CANDIDATES_FROZEN_FILE}"),
        candidates_frozen_commit: CANDIDATES_FROZEN_COMMIT.to_string(),
        candidates_frozen_sha256: CANDIDATES_FROZEN_SHA256.to_string(),
        initial_freeze_commit: INITIAL_FREEZE_COMMIT.to_string(),
        initial_freeze_sha256: INITIAL_FREEZE_SHA256.to_string(),
        qualified_at: now.clone(),
        reference_engine: reference.clone(),
        stage_root_convention: StageRootConvention::current(),
        cache_layout: cache_layout_doc(),
        quota: frozen.selection_protocol.quota.clone(),
        workflows,
        manifest_amendments: Vec::new(),
    });
    Ok(QualificationOutcome {
        manifest,
        log,
        shortfall,
    })
}

/// Cache layout documentation recorded in the manifest.
#[must_use]
pub fn cache_layout_doc() -> BTreeMap<String, String> {
    BTreeMap::from([
        (
            "deposit_files".to_string(),
            "downloads/<DOI suffix>/v<dataset_version>/<file_id>/<original_filename>".to_string(),
        ),
        (
            "zip_members".to_string(),
            "zip_members/<DOI suffix>/v<dataset_version>/<file_id>/<relative_staging_path>"
                .to_string(),
        ),
        (
            "pinned_dependencies".to_string(),
            "dependencies/ssc/<file name>".to_string(),
        ),
    ])
}

fn lock_workflow(
    candidate: &FrozenCandidate,
    staged: &StagedWorkflow,
    verification: &WorkflowVerification,
    slot: &str,
    reference: &ReferenceEngineInfo,
    runtime: f64,
) -> Result<LockedWorkflow, DifferentialError> {
    let mut expected_outputs = Vec::new();
    for output in &candidate.expected_outputs {
        let check = verification
            .outputs
            .iter()
            .find(|c| c.relative_staging_path == output.relative_staging_path)
            .ok_or_else(|| {
                corpus_err(format!(
                    "{}: verified output {} missing",
                    candidate.workflow_id, output.relative_staging_path
                ))
            })?;
        expected_outputs.push(LockedExpectedOutput {
            relative_staging_path: output.relative_staging_path.clone(),
            kind: output.kind.clone(),
            decoder: output.decoder.clone(),
            comparator: output.comparator.clone(),
            tolerance: output.tolerance,
            produced_by: output.produced_by.clone(),
            sha256: check.sha256.clone(),
            byte_length: check.byte_length,
            decoded_summary: check.summary.clone(),
            semantic_reference: Some(check.semantic.clone()),
            row_order_invariant: false,
        });
    }
    Ok(LockedWorkflow {
        slot: slot.to_string(),
        stratum: candidate.stratum,
        mata_slot: candidate.is_mata_eligible(),
        qualification_outcome: candidate.qualified_label().to_string(),
        order: candidate.order,
        workflow_id: candidate.workflow_id.clone(),
        doi: candidate.doi.clone(),
        dataset_version: candidate.dataset_version.clone(),
        title: candidate.title.clone(),
        bundle_license: candidate.bundle_license.clone(),
        source_access_terms: candidate.source_access_terms.clone(),
        data_input_terms: candidate.data_input_terms.clone(),
        timeout_secs: candidate.timeout_secs,
        entrypoint: candidate.entrypoint.clone(),
        entrypoint_kind: candidate.entrypoint_kind,
        working_directory: candidate.working_directory.clone(),
        adopath_prepend: candidate.adopath_prepend.clone(),
        staging_directories: candidate.staging_directories.clone(),
        root_normalization: staged.root_normalization.clone(),
        option2_wrapper: staged.option2_wrapper.clone(),
        input_files: staged.inputs.clone(),
        stata_dependency_packages: candidate.stata_dependency_packages.clone(),
        expected_disk_ados: candidate.expected_disk_ados.clone(),
        expected_mata_functions: candidate.expected_mata_functions.clone(),
        excluded_preshipped_outputs: candidate.excluded_preshipped_outputs.clone(),
        expected_outputs,
        expected_estimates: resolve_estimate_sources(candidate, staged)?,
        harness_do_script_sha256: sha256_hex(staged.harness_do_script.as_bytes()),
        stata_se_qualification: QualificationEvidence {
            engine: reference.engine.clone(),
            sandbox: reference.sandbox.clone(),
            timeout_secs: candidate.timeout_secs,
            runtime_secs: runtime,
            eof_completed: verification.eof_completed,
            eof_rc: verification.eof_rc,
            fresh_outputs_verified: verification.outputs.len(),
            terminal_estimation: verification.terminal_estimation.clone(),
        },
    })
}

fn build_denominator_log(
    frozen: &CandidatesFrozen,
    reference: &ReferenceEngineInfo,
    entries: &[DenominatorEntry],
    now: &str,
) -> DenominatorLog {
    let mut totals: BTreeMap<String, usize> = BTreeMap::new();
    for entry in entries {
        *totals
            .entry(format!("outcome:{}", entry.outcome))
            .or_default() += 1;
        *totals.entry("candidates".to_string()).or_default() += 1;
        if entry.executed {
            *totals.entry("executed".to_string()).or_default() += 1;
        }
        if entry.admissible {
            *totals.entry("admissible".to_string()).or_default() += 1;
        }
        if entry.selected {
            *totals
                .entry(format!("selected_{}", entry.stratum.as_str()))
                .or_default() += 1;
            if entry.mata_eligible {
                *totals.entry("selected_W3_mata".to_string()).or_default() += 1;
            }
        }
    }
    let mut taxonomy = frozen.selection_protocol.blocker_taxonomy.clone();
    for label in outcome::PHASE2_LABELS {
        if !taxonomy.iter().any(|t| t == label) {
            taxonomy.push(label.to_string());
        }
    }
    DenominatorLog {
        schema: DENOMINATOR_LOG_SCHEMA.to_string(),
        schema_version: PHASE2_SCHEMA_VERSION,
        ticket: "AIE-62 (W2-T01) Phase 2: stata-se qualification and workflow denominator log".to_string(),
        description: "Outcome of every frozen candidate in frozen order: predicted-blocked candidates (never staged), admissible candidates executed in bwrap-confined stata-se with their observed outcome, and admissible candidates not executed because their stratum's slots were filled or the remaining W3 slots were reserved for Mata workflows. stata_runtime_exceeded_120s / stata_runtime_exceeded_300s are the Phase 2 forms of the frozen stata_runtime_exceeded_declared_timeout observation.".to_string(),
        candidates_frozen_path: format!("{BUNDLES_DIR}/{CANDIDATES_FROZEN_FILE}"),
        candidates_frozen_commit: CANDIDATES_FROZEN_COMMIT.to_string(),
        candidates_frozen_sha256: CANDIDATES_FROZEN_SHA256.to_string(),
        initial_freeze_commit: INITIAL_FREEZE_COMMIT.to_string(),
        initial_freeze_sha256: INITIAL_FREEZE_SHA256.to_string(),
        recorded_at: now.to_string(),
        reference_engine: reference.clone(),
        selection_rule: frozen.selection_protocol.procedure.clone(),
        outcome_taxonomy: taxonomy,
        quota: frozen.selection_protocol.quota.clone(),
        excluded_probed_dois_not_queued: frozen.excluded_probed_dois.len(),
        totals,
        entries: entries.to_vec(),
    }
}

/// Selection facts recorded in a denominator log (for an offline replay).
#[must_use]
pub fn selection_candidates_from_log(log: &DenominatorLog) -> Vec<SelectionCandidate> {
    log.entries
        .iter()
        .map(|e| SelectionCandidate {
            order: e.order,
            workflow_id: e.workflow_id.clone(),
            stratum: e.stratum,
            mata_eligible: e.mata_eligible,
            admissible: e.admissible,
            qualified: e.executed.then_some(e.selected),
        })
        .collect()
}
