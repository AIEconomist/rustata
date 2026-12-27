//! Fail-closed local cache of black-box stata-se reference captures.
//!
//! Replication parity compares every locked workflow (full run + one probe per declared
//! estimate) against a LIVE stata-se reference. The reference side is by far the slowest part of
//! a parity run and only changes when the reference itself changes, so its captures are cached
//! outside git under `$RUSTATA_STATA_REF_CACHE` (default `$HOME/.cache/rustata-stata-ref-cache`).
//!
//! What is cached: the observables of each CLEAN reference capture (scalars, matrices,
//! `e(sample)`, dataset snapshots, EOF contract) as a [`CachedRun`], with every declared output
//! file moved into a content-addressed blob verified by its SHA-256 on load. The persisted schema
//! has no field for console-derived text at all: neither a checkpoint's `stdout` (only ever
//! compared when a case declares `compare_stdout`, and such a capture is never cached) nor the
//! run's `eof_diagnostic` (the printed abort window of a failed run). Raw Stata `.log` / `.smcl`
//! files are never captured or persisted: a capture carrying one is refused as uncacheable.
//!
//! Only a capture that ran cleanly is ever cached ([`uncacheable_reason`]): the whole script ran
//! to end-of-file with `_rc 0` and no abort diagnostic, and every checkpoint was reached with
//! `_rc 0` or with the case's declared harness sentinel `_rc` (a declared-estimate probe). An
//! aborted, incomplete or failed stata-se run always runs live and is never persisted; the same
//! policy is enforced again when an entry is written and when it is read back (an entry holding
//! anything else is corrupt), and a cached capture is re-checked against its exact case before it
//! is served.
//!
//! The cache is FAIL CLOSED. Each workflow entry is keyed by the SHA-256 of
//! [`ReferenceCacheKeyComponents`]: the capture schema (version constant plus the digest of the
//! capture-driver sources compiled into this harness), the workflow ID, the locked manifest entry
//! (canonical JSON), the manifest amendments recorded for the workflow, the staged harness script,
//! every staged input's SHA-256, the pinned Stata dependency packages, the reference ado overlay
//! staged for stata-se (filtered `stata.trk` plus every listed file's SHA-256), and the stata-se
//! identity (version string, executable path, size, modification time and SHA-256). Within an
//! entry every capture is further keyed by the SHA-256 of its exact [`DiffCase`] (inputs folded in
//! by content), so a probe the harness instruments differently is never served a stale capture.
//! A missing, unreadable, corrupt or mismatching entry (or blob) is a miss: stata-se runs live and
//! the entry is rewritten atomically (temp file + rename, so a concurrent reader never sees a
//! half-written entry). `RUSTATA_REFRESH_STATA_CACHE=1` forces a live re-capture of every
//! reference even on a matching entry.

use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::bundles::{self, LockedWorkflow, ManifestAmendment, StagedWorkflow};
use crate::driver::{
    LocalStataEngine, VerifiedInputSnapshot, effective_reference_plus_dir, filter_stata_trk,
    parse_stata_trk, safe_fs,
};
use crate::schema::{
    CapturedObservation, CapturedRun, ConfinementEvidence, DatasetSnapshot, DiffCase, ScalarValue,
    StripedMatrix, scalar_key,
};
use crate::{DifferentialEngine, DifferentialError, ExecutionTraceEntry, sha256_hex};

/// Cache root override (`off` / `0` / `disabled` disables the cache).
pub const ENV_STATA_REF_CACHE: &str = "RUSTATA_STATA_REF_CACHE";
/// `1` forces a live stata-se re-capture even when a matching entry exists.
pub const ENV_REFRESH_STATA_CACHE: &str = "RUSTATA_REFRESH_STATA_CACHE";
/// Default cache directory name under `$HOME/.cache`.
pub const STATA_REF_CACHE_DIR: &str = "rustata-stata-ref-cache";
/// Schema tag of a cache entry.
pub const REFERENCE_CAPTURE_SCHEMA: &str = "rustata.stata_reference_capture";
/// Bump whenever the cached capture format or its semantics change (part of every key, and the
/// `v<N>/` directory of every entry and blob).
///
/// - v1: the first cache format.
/// - v2: only clean captures are cached, and the persisted run
///   ([`CachedRun`]) has no `eof_diagnostic` / `stdout` field. A v1 entry may hold an aborted
///   capture together with its printed abort window, so no v1 entry is ever read again.
/// - v3: canonical filtered `stata.trk` overlay key and single-pass batched
///   estimate probes.
pub const REFERENCE_CAPTURE_SCHEMA_VERSION: u32 = 3;
/// Hex characters of the key recorded as provenance in the report.
pub const CACHE_KEY_PREFIX_LEN: usize = 16;

/// The capture-driver sources compiled into this harness: how stata-se is staged, run and its
/// observables exported (`driver.rs`), the case / capture schema (`schema.rs`), and the `.dta`
/// decoder the driver delegates every dataset snapshot to (`dta_snapshot.rs`). Any change to
/// them invalidates every cached capture.
const CAPTURE_DRIVER_SOURCES: [(&str, &[u8]); 3] = [
    ("driver.rs", include_bytes!("../driver.rs")),
    ("schema.rs", include_bytes!("../schema.rs")),
    ("dta_snapshot.rs", include_bytes!("../dta_snapshot.rs")),
];

/// The capture-driver sources (file name under `src/`, compiled-in bytes) whose digest
/// [`capture_driver_sha256`] keys every cached capture.
#[must_use]
pub fn capture_driver_sources() -> &'static [(&'static str, &'static [u8])] {
    &CAPTURE_DRIVER_SOURCES
}

/// SHA-256 over `sources` (`<sha256>  <name>` lines, in order).
#[must_use]
pub fn capture_driver_sha256_of(sources: &[(&str, &[u8])]) -> String {
    let mut manifest = String::new();
    for (name, bytes) in sources {
        manifest.push_str(&sha256_hex(bytes));
        manifest.push_str("  ");
        manifest.push_str(name);
        manifest.push('\n');
    }
    sha256_hex(manifest.as_bytes())
}

/// SHA-256 over the capture-driver sources compiled into this harness.
#[must_use]
pub fn capture_driver_sha256() -> String {
    capture_driver_sha256_of(&CAPTURE_DRIVER_SOURCES)
}

fn cache_err(message: impl Into<String>) -> DifferentialError {
    DifferentialError::InvalidCase(message.into())
}

// ---------------------------------------------------------------------------------------------
// Canonical JSON digests
// ---------------------------------------------------------------------------------------------

fn sorted_value(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut entries: Vec<(String, serde_json::Value)> =
                map.into_iter().map(|(k, v)| (k, sorted_value(v))).collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            serde_json::Value::Object(entries.into_iter().collect())
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(sorted_value).collect())
        }
        other => other,
    }
}

/// Deterministic JSON of `value`: object keys sorted recursively, no whitespace.
pub fn canonical_json<T: Serialize + ?Sized>(value: &T) -> Result<String, DifferentialError> {
    Ok(serde_json::to_string(&sorted_value(serde_json::to_value(
        value,
    )?))?)
}

/// SHA-256 of [`canonical_json`].
pub fn canonical_sha256<T: Serialize + ?Sized>(value: &T) -> Result<String, DifferentialError> {
    Ok(sha256_hex(canonical_json(value)?.as_bytes()))
}

/// Streaming SHA-256 of a host file.
pub fn file_sha256(path: &Path) -> Result<String, DifferentialError> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

// ---------------------------------------------------------------------------------------------
// stata-se identity
// ---------------------------------------------------------------------------------------------

/// Identity of the stata-se binary the reference captures come from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StataSeIdentity {
    /// The configured binary path.
    pub path: String,
    /// The canonical (symlink-resolved) executable path.
    pub canonical_path: String,
    pub byte_length: u64,
    pub modified_unix_secs: u64,
    pub modified_subsec_nanos: u32,
    /// SHA-256 of the executable bytes.
    pub sha256: String,
    /// `stata_version=<c(stata_version)>; born_date=<c(born_date)>; edition=<c(edition_real)>`.
    pub version: String,
}

impl StataSeIdentity {
    /// Identity of `binary` (path, canonical path, size, mtime, SHA-256) with `version`.
    pub fn of_binary(binary: &Path, version: impl Into<String>) -> Result<Self, DifferentialError> {
        let canonical = fs::canonicalize(binary)?;
        let meta = fs::metadata(&canonical)?;
        let modified = meta.modified()?.duration_since(UNIX_EPOCH).map_err(|err| {
            cache_err(format!(
                "{}: mtime before the epoch: {err}",
                binary.display()
            ))
        })?;
        Ok(Self {
            path: binary.display().to_string(),
            canonical_path: canonical.display().to_string(),
            byte_length: meta.len(),
            modified_unix_secs: modified.as_secs(),
            modified_subsec_nanos: modified.subsec_nanos(),
            sha256: file_sha256(&canonical)?,
            version: version.into(),
        })
    }

    /// Probe `stata` for its version string (one black-box confined batch run) and identify its
    /// executable.
    pub fn probe(stata: &LocalStataEngine) -> Result<Self, DifferentialError> {
        let version = probe_stata_version(stata)?;
        Self::of_binary(stata.binary(), version)
    }
}

/// The black-box case whose scalars identify the running Stata (`c(stata_version)`,
/// `c(born_date)`, `c(edition_real)`).
#[must_use]
pub fn stata_identity_case() -> DiffCase {
    DiffCase::new(
        "rustata.stata_se_identity",
        "scalar __rsi_ver = c(stata_version)\n\
         scalar __rsi_born = \"`c(born_date)'\"\n\
         scalar __rsi_ed = \"`c(edition_real)'\"\n",
    )
    .require_scalars([
        scalar_key::scalar("__rsi_ver"),
        scalar_key::scalar("__rsi_born"),
        scalar_key::scalar("__rsi_ed"),
    ])
}

/// The version string of [`stata_identity_case`]'s observation (fails closed on a missing or
/// mistyped scalar).
pub fn stata_version_string(obs: &CapturedObservation) -> Result<String, DifferentialError> {
    if !obs.completed || obs.observed_rc != 0 {
        return Err(cache_err(format!(
            "stata-se identity probe did not complete (rc {})",
            obs.observed_rc
        )));
    }
    let get = |name: &str| obs.scalars.get(&scalar_key::scalar(name));
    let version = match get("__rsi_ver") {
        Some(ScalarValue::Float(v)) if v.is_finite() => format!("{v}"),
        other => {
            return Err(cache_err(format!(
                "stata-se identity probe: c(stata_version) is {other:?}"
            )));
        }
    };
    let text = |name: &str| match get(name) {
        Some(ScalarValue::String(s)) => Ok(s.trim().to_string()),
        other => Err(cache_err(format!(
            "stata-se identity probe: {name} is {other:?}"
        ))),
    };
    let born = text("__rsi_born")?;
    if born.is_empty() {
        return Err(cache_err("stata-se identity probe: empty c(born_date)"));
    }
    Ok(format!(
        "stata_version={version}; born_date={born}; edition={}",
        text("__rsi_ed")?
    ))
}

fn probe_stata_version(stata: &LocalStataEngine) -> Result<String, DifferentialError> {
    stata_version_string(&stata.execute(&stata_identity_case())?)
}

// ---------------------------------------------------------------------------------------------
// Reference ado overlay (host reference PLUS staged for stata-se)
// ---------------------------------------------------------------------------------------------

/// The reference SSC packages stata-se is given (the staged subset of the host reference `PLUS`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceOverlay {
    /// Effective reference SSC packages the case requests.
    pub packages: Vec<String>,
    /// Host reference `PLUS` directory (`None`: nothing can be staged).
    pub host_plus: Option<String>,
    /// Requested packages the host `stata.trk` lists (exactly what is staged).
    pub staged_packages: Vec<String>,
    /// SHA-256 of the filtered `stata.trk` staged for stata-se.
    pub stata_trk_sha256: Option<String>,
    /// Every staged package file (relative to `PLUS`) -> SHA-256.
    pub files: BTreeMap<String, String>,
}

impl ReferenceOverlay {
    /// The overlay stata-se would be given for `case` on this host.
    pub fn for_case(case: &DiffCase) -> Result<Self, DifferentialError> {
        Self::from_host_plus(
            &case.effective_reference_ssc_packages(),
            effective_reference_plus_dir(case).as_deref(),
        )
    }

    /// The overlay for `packages` staged from `host_plus` (mirrors `Stage::stage_reference_ssc`).
    pub fn from_host_plus(
        packages: &[String],
        host_plus: Option<&Path>,
    ) -> Result<Self, DifferentialError> {
        let mut overlay = Self {
            packages: packages.to_vec(),
            host_plus: host_plus.map(|p| p.display().to_string()),
            ..Self::default()
        };
        let Some(host_plus) = host_plus.filter(|_| !packages.is_empty()) else {
            return Ok(overlay);
        };
        let trk_bytes = safe_fs::read_beneath(host_plus, "stata.trk")
            .map_err(|err| cache_err(format!("cannot read reference stata.trk: {err}")))?;
        let trk_text = String::from_utf8_lossy(&trk_bytes);
        let listed = parse_stata_trk(&trk_text);
        let staged: std::collections::BTreeSet<String> = packages
            .iter()
            .map(|p| p.to_ascii_lowercase())
            .filter(|p| listed.contains_key(p))
            .collect();
        for pkg in &staged {
            for rel in &listed[pkg] {
                let bytes = safe_fs::read_beneath(host_plus, rel).map_err(|err| {
                    cache_err(format!(
                        "cannot read reference SSC file {rel} of {pkg}: {err}"
                    ))
                })?;
                overlay.files.insert(rel.clone(), sha256_hex(&bytes));
            }
        }
        overlay.stata_trk_sha256 =
            Some(sha256_hex(filter_stata_trk(&trk_text, &staged).as_bytes()));
        overlay.staged_packages = staged.into_iter().collect();
        Ok(overlay)
    }
}

// ---------------------------------------------------------------------------------------------
// Cache key
// ---------------------------------------------------------------------------------------------

/// Everything a cached reference capture of one workflow depends on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceCacheKeyComponents {
    pub capture_schema: String,
    pub capture_schema_version: u32,
    /// [`capture_driver_sha256`] of the harness that captured.
    pub capture_driver_sha256: String,
    pub workflow_id: String,
    /// SHA-256 of the canonical JSON of the locked manifest entry.
    pub manifest_entry_sha256: String,
    /// SHA-256 of the canonical JSON of the manifest amendments recorded for the workflow.
    pub manifest_amendments_sha256: String,
    /// SHA-256 of the staged harness `.do` script.
    pub harness_do_script_sha256: String,
    /// Every staged input (inline and host) by relative staging path -> SHA-256 of its bytes.
    pub staged_inputs: BTreeMap<String, String>,
    /// SHA-256 of the canonical JSON of the pinned Stata dependency packages, disk-ado pins and
    /// adopath of the workflow.
    pub dependency_packages_sha256: String,
    /// The reference ado overlay staged for stata-se.
    pub reference_overlay: ReferenceOverlay,
    pub stata_se: StataSeIdentity,
}

/// The pinned Stata dependency packages of `locked` (what the dependency mirror must serve).
#[derive(Serialize)]
struct DependencyPins<'a> {
    stata_dependency_packages: &'a [bundles::StataDependencyPackage],
    expected_disk_ados: &'a [bundles::ExpectedDiskAdo],
    adopath_prepend: &'a [String],
}

impl ReferenceCacheKeyComponents {
    /// Key components of the staged locked workflow `staged`.
    pub fn for_workflow(
        locked: &LockedWorkflow,
        amendments: &[ManifestAmendment],
        staged: &StagedWorkflow,
        reference_overlay: ReferenceOverlay,
        stata_se: StataSeIdentity,
    ) -> Result<Self, DifferentialError> {
        let recorded: Vec<&ManifestAmendment> = amendments
            .iter()
            .filter(|a| a.workflow_id == locked.workflow_id)
            .collect();
        let snapshot = VerifiedInputSnapshot::materialize(&staged.case)?;
        Ok(Self {
            capture_schema: REFERENCE_CAPTURE_SCHEMA.to_string(),
            capture_schema_version: REFERENCE_CAPTURE_SCHEMA_VERSION,
            capture_driver_sha256: capture_driver_sha256(),
            workflow_id: locked.workflow_id.clone(),
            manifest_entry_sha256: canonical_sha256(locked)?,
            manifest_amendments_sha256: canonical_sha256(&recorded)?,
            harness_do_script_sha256: sha256_hex(staged.harness_do_script.as_bytes()),
            staged_inputs: snapshot.digests().clone(),
            dependency_packages_sha256: canonical_sha256(&DependencyPins {
                stata_dependency_packages: &locked.stata_dependency_packages,
                expected_disk_ados: &locked.expected_disk_ados,
                adopath_prepend: &locked.adopath_prepend,
            })?,
            reference_overlay,
            stata_se,
        })
    }

    /// Names of the components that differ from `other` (empty when equal).
    #[must_use]
    pub fn changed_components(&self, other: &Self) -> Vec<String> {
        let (Ok(serde_json::Value::Object(a)), Ok(serde_json::Value::Object(b))) =
            (serde_json::to_value(self), serde_json::to_value(other))
        else {
            return vec!["<unserializable>".to_string()];
        };
        let mut names: Vec<String> = a
            .iter()
            .filter(|(k, v)| b.get(*k) != Some(*v))
            .map(|(k, _)| k.clone())
            .collect();
        names.extend(b.keys().filter(|k| !a.contains_key(*k)).cloned());
        names.sort();
        names
    }
}

/// A workflow cache key: its components and their digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceCacheKey {
    pub components: ReferenceCacheKeyComponents,
    /// SHA-256 of the canonical JSON of [`Self::components`].
    pub digest: String,
}

impl ReferenceCacheKey {
    pub fn new(components: ReferenceCacheKeyComponents) -> Result<Self, DifferentialError> {
        Ok(Self {
            digest: canonical_sha256(&components)?,
            components,
        })
    }

    /// Key of the staged locked workflow on this host (reference overlay from the host
    /// reference `PLUS`).
    pub fn for_workflow(
        locked: &LockedWorkflow,
        amendments: &[ManifestAmendment],
        staged: &StagedWorkflow,
        stata_se: &StataSeIdentity,
    ) -> Result<Self, DifferentialError> {
        Self::new(ReferenceCacheKeyComponents::for_workflow(
            locked,
            amendments,
            staged,
            ReferenceOverlay::for_case(&staged.case)?,
            stata_se.clone(),
        )?)
    }

    #[must_use]
    pub fn prefix(&self) -> String {
        self.digest.chars().take(CACHE_KEY_PREFIX_LEN).collect()
    }
}

/// Content fingerprint of one reference capture's exact case: the case with every input folded
/// in by SHA-256 (so neither host paths nor byte arrays enter the digest).
pub fn case_fingerprint(snapshot: &VerifiedInputSnapshot) -> Result<String, DifferentialError> {
    #[derive(Serialize)]
    struct Fingerprint<'a> {
        schema_version: u32,
        case: &'a DiffCase,
        inputs: &'a BTreeMap<String, String>,
    }
    let mut case = snapshot.case().clone();
    case.input_files.clear();
    case.host_input_files.clear();
    canonical_sha256(&Fingerprint {
        schema_version: REFERENCE_CAPTURE_SCHEMA_VERSION,
        case: &case,
        inputs: snapshot.digests(),
    })
}

// ---------------------------------------------------------------------------------------------
// Cache entries
// ---------------------------------------------------------------------------------------------

/// One declared output of a cached capture (its bytes live in a content-addressed blob).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CachedOutput {
    pub checkpoint: usize,
    pub relative_path: String,
    pub sha256: String,
    pub byte_length: u64,
}

/// One checkpoint of a cached capture: its observables only. There is deliberately no `stdout`
/// field (console-derived text is never persisted), and its declared output files live in
/// content-addressed blobs ([`CachedOutput`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CachedObservation {
    pub observed_rc: i32,
    pub scalars: BTreeMap<String, ScalarValue>,
    pub matrices: BTreeMap<String, StripedMatrix>,
    pub sample: Option<Vec<bool>>,
    pub dataset: Option<DatasetSnapshot>,
    pub completed: bool,
}

/// The persisted form of one CLEAN reference capture. There is deliberately no `eof_diagnostic`
/// field: only a run that reached end-of-file with `_rc 0` is ever cached, and the printed abort
/// window of a failed run is console-derived text that never enters the cache.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CachedRun {
    pub checkpoints: Vec<CachedObservation>,
    pub eof_rc: i32,
    pub eof_completed: bool,
    pub execution_trace: Vec<ExecutionTraceEntry>,
    pub confinement: Option<ConfinementEvidence>,
}

/// One declared output file of a run (checkpoint, relative path, bytes).
type RunOutput = (usize, String, Vec<u8>);

impl CachedRun {
    /// Split `run` into its persisted form and its declared output files. Fails closed on
    /// anything that may never be persisted: an aborted / incomplete run
    /// ([`unclean_run_reason`]) or console-derived text (`stdout`, `eof_diagnostic`).
    fn persistable(run: &CapturedRun) -> Result<(Self, Vec<RunOutput>), String> {
        if let Some(reason) = unclean_run_reason(run) {
            return Err(reason);
        }
        // Exhaustive destructuring: a new `CapturedRun` / `CapturedObservation` field must be
        // classified here (persisted observable or dropped console text) before this compiles.
        let CapturedRun {
            checkpoints,
            eof_rc,
            eof_completed,
            eof_diagnostic,
            execution_trace,
            confinement,
        } = run.clone();
        if eof_diagnostic.is_some() {
            return Err("the run carries an abort diagnostic".to_string());
        }
        let mut outputs = Vec::new();
        let mut cached = Vec::with_capacity(checkpoints.len());
        for (k, obs) in checkpoints.into_iter().enumerate() {
            let CapturedObservation {
                observed_rc,
                scalars,
                matrices,
                sample,
                dataset,
                stdout,
                output_files,
                completed,
            } = obs;
            if !stdout.is_empty() {
                return Err(format!(
                    "checkpoint {k} carries console-derived stdout (never persisted)"
                ));
            }
            outputs.extend(
                output_files
                    .into_iter()
                    .map(|(relative_path, bytes)| (k, relative_path, bytes)),
            );
            cached.push(CachedObservation {
                observed_rc,
                scalars,
                matrices,
                sample,
                dataset,
                completed,
            });
        }
        Ok((
            Self {
                checkpoints: cached,
                eof_rc,
                eof_completed,
                execution_trace,
                confinement,
            },
            outputs,
        ))
    }

    /// The capture this entry stands for (`stdout` empty, no abort diagnostic, output files
    /// still to be restored from their blobs).
    fn into_captured(self) -> CapturedRun {
        CapturedRun {
            checkpoints: self
                .checkpoints
                .into_iter()
                .map(|obs| CapturedObservation {
                    observed_rc: obs.observed_rc,
                    scalars: obs.scalars,
                    matrices: obs.matrices,
                    sample: obs.sample,
                    dataset: obs.dataset,
                    stdout: String::new(),
                    output_files: BTreeMap::new(),
                    completed: obs.completed,
                })
                .collect(),
            eof_rc: self.eof_rc,
            eof_completed: self.eof_completed,
            eof_diagnostic: None,
            execution_trace: self.execution_trace,
            confinement: self.confinement,
        }
    }

    /// Why this persisted run is not a clean capture (`None`: clean).
    fn unclean_reason(&self) -> Option<String> {
        unclean_eof_reason(self.eof_completed, self.eof_rc, false).or_else(|| {
            self.checkpoints
                .iter()
                .position(|obs| !obs.completed)
                .map(|k| format!("checkpoint {k} was never reached"))
        })
    }
}

/// One cached reference capture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CachedCapture {
    pub case_id: String,
    /// The clean captured run (output files moved to blobs, no console-derived text).
    pub run: CachedRun,
    pub outputs: Vec<CachedOutput>,
}

/// One workflow's cache entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceCacheEntry {
    pub schema: String,
    pub schema_version: u32,
    pub workflow_id: String,
    /// [`ReferenceCacheKey::digest`].
    pub key: String,
    pub components: ReferenceCacheKeyComponents,
    pub written_at_utc: String,
    /// SHA-256 of the canonical JSON of [`Self::captures`] (integrity).
    pub captures_sha256: String,
    /// Case fingerprint -> capture.
    pub captures: BTreeMap<String, CachedCapture>,
}

/// Why a capture may not be persisted (`None`: cacheable). Clean-room: never a raw Stata log,
/// never log-derived `stdout` a case compares. Fail closed: never an aborted, incomplete or
/// failed run (a run that did not reach end-of-file with `_rc 0`, carries an abort diagnostic,
/// reports any number of checkpoints other than the case declares, or left a checkpoint
/// unreached or at any `_rc` other than `0` / the case's declared harness sentinel). A cached
/// capture is re-checked against its exact case before it is served.
#[must_use]
pub fn uncacheable_reason(case: &DiffCase, run: &CapturedRun) -> Option<String> {
    if case.compare_stdout {
        return Some("the case compares stdout (log-derived text is never cached)".to_string());
    }
    match case.expected_checkpoint_count() {
        Ok(declared) if declared == run.checkpoints.len() => {}
        Ok(declared) => {
            return Some(format!(
                "the run reports {} of the case's {declared} declared checkpoint(s) (an \
                 incomplete capture is never cached)",
                run.checkpoints.len()
            ));
        }
        Err(err) => {
            return Some(format!(
                "the case's checkpoint plan is invalid ({err}); its capture is never cached"
            ));
        }
    }
    for obs in &run.checkpoints {
        for path in obs.output_files.keys() {
            let lower = path.to_ascii_lowercase();
            if lower.ends_with(".log") || lower.ends_with(".smcl") {
                return Some(format!(
                    "output {path} is a Stata log (raw .log/.smcl files are never cached)"
                ));
            }
        }
    }
    if let Some(reason) = unclean_run_reason(run) {
        return Some(format!("{reason} (an aborted capture is never cached)"));
    }
    for (k, obs) in run.checkpoints.iter().enumerate() {
        let expected = case.expected_rc_for_checkpoint(k);
        if expected != 0 && case.observation_sentinel_rc != Some(expected) {
            return Some(format!(
                "checkpoint {k} expects command error _rc {expected} (only a _rc 0 or declared \
                 harness sentinel capture is cached)"
            ));
        }
        if obs.observed_rc != expected {
            return Some(format!(
                "checkpoint {k} ended with _rc {} instead of its expected _rc {expected} (a \
                 failed capture is never cached)",
                obs.observed_rc
            ));
        }
    }
    None
}

/// Why `run` is not a clean capture regardless of its case (`None`: clean): it did not reach
/// end-of-file with `_rc 0`, carries an abort diagnostic, or left a checkpoint unreached. The
/// diagnostic text itself is never quoted (it is console-derived).
fn unclean_run_reason(run: &CapturedRun) -> Option<String> {
    unclean_eof_reason(run.eof_completed, run.eof_rc, run.eof_diagnostic.is_some()).or_else(|| {
        run.checkpoints
            .iter()
            .position(|obs| !obs.completed)
            .map(|k| format!("checkpoint {k} was never reached"))
    })
}

fn unclean_eof_reason(eof_completed: bool, eof_rc: i32, diagnostic: bool) -> Option<String> {
    if !eof_completed || eof_rc != 0 {
        Some(format!(
            "the run did not reach a clean end-of-file (eof_completed={eof_completed}, \
             eof_rc={eof_rc})"
        ))
    } else if diagnostic {
        Some("the run carries an abort diagnostic".to_string())
    } else {
        None
    }
}

/// `run` as every parity comparison sees it (cached or live): `stdout` dropped unless the case
/// compares it, so a cache hit and a live capture evaluate identically.
#[must_use]
pub fn normalize_reference_run(case: &DiffCase, mut run: CapturedRun) -> CapturedRun {
    if !case.compare_stdout {
        for obs in &mut run.checkpoints {
            obs.stdout.clear();
        }
    }
    run
}

fn blob_rel(sha256: &str) -> Result<String, DifferentialError> {
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(cache_err(format!("malformed blob digest {sha256:?}")));
    }
    Ok(format!("blobs/{}/{sha256}", &sha256[..2]))
}

/// Status of one workflow's reference captures in a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheStatus {
    /// Every reference capture was served from a matching entry.
    Hit,
    /// At least one reference capture ran live stata-se (no / stale / corrupt entry).
    Miss,
    /// `RUSTATA_REFRESH_STATA_CACHE=1`: every reference capture ran live and was re-cached.
    Refreshed,
    /// The cache was not used (disabled, or the key could not be computed: fail closed).
    Disabled,
}

impl CacheStatus {
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Hit => "hit",
            Self::Miss => "miss",
            Self::Refreshed => "refreshed",
            Self::Disabled => "disabled",
        }
    }
}

/// Per-workflow cache provenance recorded in the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorkflowCacheProvenance {
    pub status: CacheStatus,
    /// First [`CACHE_KEY_PREFIX_LEN`] hex characters of the workflow key.
    pub key_prefix: Option<String>,
    pub captures_cached: usize,
    pub captures_live: usize,
    /// Live captures that may never be cached (see [`uncacheable_reason`]).
    pub captures_uncacheable: usize,
    /// Live captures that failed (never cached).
    pub captures_failed: usize,
    pub detail: String,
}

/// Cache configuration recorded in the report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReferenceCacheEvidence {
    pub enabled: bool,
    pub root: Option<String>,
    pub refresh: bool,
    pub schema: String,
    pub schema_version: u32,
    pub capture_driver_sha256: String,
    pub disabled_reason: Option<String>,
    pub stata_se: Option<StataSeIdentity>,
    pub stata_se_identity_error: Option<String>,
}

/// The reference capture cache (configuration only; [`ReferenceCache::session`] does the work).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReferenceCache {
    root: Option<PathBuf>,
    refresh: bool,
    disabled_reason: Option<String>,
}

enum EntryLoad {
    Loaded(BTreeMap<String, CapturedRun>),
    Missing,
    Mismatch(String),
    Corrupt(String),
}

impl ReferenceCache {
    /// A cache rooted at `root`.
    #[must_use]
    pub fn at(root: impl Into<PathBuf>, refresh: bool) -> Self {
        Self {
            root: Some(root.into()),
            refresh,
            disabled_reason: None,
        }
    }

    /// A disabled cache (every reference capture runs live).
    #[must_use]
    pub fn disabled(reason: impl Into<String>) -> Self {
        Self {
            root: None,
            refresh: false,
            disabled_reason: Some(reason.into()),
        }
    }

    /// Configuration from the process environment.
    pub fn from_env() -> Result<Self, DifferentialError> {
        Self::from_vars(|name| std::env::var(name).ok())
    }

    /// Configuration from `get` (`RUSTATA_STATA_REF_CACHE`, `RUSTATA_REFRESH_STATA_CACHE`,
    /// `HOME`). Fails closed on an invalid value or a root inside the git
    /// workspace (cached captures embed third-party replication payloads and never enter git).
    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Result<Self, DifferentialError> {
        let invalid = |var: &str, value: &str, expected: &str| DifferentialError::InvalidEnv {
            var: var.to_string(),
            value: value.to_string(),
            expected: expected.to_string(),
        };
        let refresh = match get(ENV_REFRESH_STATA_CACHE).as_deref().map(str::trim) {
            None | Some("" | "0") => false,
            Some("1") => true,
            Some(other) => return Err(invalid(ENV_REFRESH_STATA_CACHE, other, "1 or 0")),
        };
        let root = match get(ENV_STATA_REF_CACHE).as_deref().map(str::trim) {
            Some(off) if ["off", "0", "disabled"].contains(&off.to_ascii_lowercase().as_str()) => {
                return Ok(Self::disabled(format!("{ENV_STATA_REF_CACHE}={off}")));
            }
            Some(path) if !path.is_empty() => {
                let path = PathBuf::from(path);
                if !path.is_absolute() {
                    return Err(invalid(
                        ENV_STATA_REF_CACHE,
                        &path.display().to_string(),
                        "an absolute directory outside the git workspace (or `off`)",
                    ));
                }
                path
            }
            _ => match get("HOME")
                .map(|home| PathBuf::from(home.trim()))
                .filter(|home| home.is_absolute())
            {
                Some(home) => home.join(".cache").join(STATA_REF_CACHE_DIR),
                None => {
                    return Ok(Self::disabled(format!(
                        "no cache root: {ENV_STATA_REF_CACHE} is unset and HOME is not an absolute path"
                    )));
                }
            },
        };
        if inside_workspace(&root) {
            return Err(invalid(
                ENV_STATA_REF_CACHE,
                &root.display().to_string(),
                "a directory OUTSIDE the git workspace (cached reference captures never enter git)",
            ));
        }
        Ok(Self::at(root, refresh))
    }

    #[must_use]
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    #[must_use]
    pub const fn refresh(&self) -> bool {
        self.refresh
    }

    #[must_use]
    pub const fn enabled(&self) -> bool {
        self.root.is_some()
    }

    /// Report evidence of this configuration and the stata-se identity keying it.
    #[must_use]
    pub fn evidence(&self, stata_se: &Result<StataSeIdentity, String>) -> ReferenceCacheEvidence {
        ReferenceCacheEvidence {
            enabled: self.enabled(),
            root: self.root.as_ref().map(|r| r.display().to_string()),
            refresh: self.refresh,
            schema: REFERENCE_CAPTURE_SCHEMA.to_string(),
            schema_version: REFERENCE_CAPTURE_SCHEMA_VERSION,
            capture_driver_sha256: capture_driver_sha256(),
            disabled_reason: self.disabled_reason.clone(),
            stata_se: stata_se.as_ref().ok().cloned(),
            stata_se_identity_error: stata_se.as_ref().err().cloned(),
        }
    }

    /// `<root>/v<schema version>/workflows/<sanitized id>-<digest>.json`.
    #[must_use]
    pub fn entry_path(&self, workflow_id: &str) -> Option<PathBuf> {
        let sanitized: String = workflow_id
            .chars()
            .take(80)
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let digest: String = sha256_hex(workflow_id.as_bytes())
            .chars()
            .take(12)
            .collect();
        self.version_dir().map(|dir| {
            dir.join("workflows")
                .join(format!("{sanitized}-{digest}.json"))
        })
    }

    fn version_dir(&self) -> Option<PathBuf> {
        self.root
            .as_ref()
            .map(|root| root.join(format!("v{REFERENCE_CAPTURE_SCHEMA_VERSION}")))
    }

    fn blob_path(&self, sha256: &str) -> Result<PathBuf, DifferentialError> {
        let dir = self
            .version_dir()
            .ok_or_else(|| cache_err("the reference cache is disabled"))?;
        Ok(dir.join(blob_rel(sha256)?))
    }

    fn read_blob(&self, output: &CachedOutput) -> Result<Vec<u8>, String> {
        let path = self.blob_path(&output.sha256).map_err(|e| e.to_string())?;
        let bytes = fs::read(&path).map_err(|err| format!("blob {}: {err}", path.display()))?;
        if bytes.len() as u64 != output.byte_length || sha256_hex(&bytes) != output.sha256 {
            return Err(format!(
                "blob {} does not hash to its recorded digest",
                path.display()
            ));
        }
        Ok(bytes)
    }

    fn write_blob(&self, sha256: &str, bytes: &[u8]) -> Result<(), DifferentialError> {
        let path = self.blob_path(sha256)?;
        if let Ok(existing) = fs::read(&path)
            && sha256_hex(&existing) == sha256
        {
            return Ok(());
        }
        bundles::write_atomic(&path, bytes)
    }

    fn load_entry(&self, workflow_id: &str, key: &ReferenceCacheKey) -> EntryLoad {
        let Some(path) = self.entry_path(workflow_id) else {
            return EntryLoad::Missing;
        };
        let raw = match fs::read(&path) {
            Ok(raw) => raw,
            Err(err) if err.kind() == ErrorKind::NotFound => return EntryLoad::Missing,
            Err(err) => return EntryLoad::Corrupt(format!("unreadable entry: {err}")),
        };
        let entry: ReferenceCacheEntry = match serde_json::from_slice(&raw) {
            Ok(entry) => entry,
            Err(err) => return EntryLoad::Corrupt(format!("malformed entry: {err}")),
        };
        if entry.schema != REFERENCE_CAPTURE_SCHEMA
            || entry.schema_version != REFERENCE_CAPTURE_SCHEMA_VERSION
        {
            return EntryLoad::Mismatch(format!(
                "entry schema {} v{} (this harness captures {REFERENCE_CAPTURE_SCHEMA} v{REFERENCE_CAPTURE_SCHEMA_VERSION})",
                entry.schema, entry.schema_version
            ));
        }
        if entry.workflow_id != workflow_id {
            return EntryLoad::Corrupt(format!("entry belongs to workflow {}", entry.workflow_id));
        }
        match canonical_sha256(&entry.components) {
            Ok(digest) if digest == entry.key => {}
            _ => return EntryLoad::Corrupt("entry key does not hash its components".to_string()),
        }
        if entry.key != key.digest {
            return EntryLoad::Mismatch(format!(
                "key changed in {}",
                key.components
                    .changed_components(&entry.components)
                    .join(", ")
            ));
        }
        match canonical_sha256(&entry.captures) {
            Ok(digest) if digest == entry.captures_sha256 => {}
            _ => return EntryLoad::Corrupt("captures do not hash to their digest".to_string()),
        }
        let mut loaded = BTreeMap::new();
        for (fingerprint, capture) in entry.captures {
            // Belt and braces: an entry is only ever written with clean captures, so one holding
            // an aborted / incomplete capture is corrupt and never served.
            if let Some(reason) = capture.run.unclean_reason() {
                return EntryLoad::Corrupt(format!(
                    "capture {} is not a clean capture: {reason}",
                    capture.case_id
                ));
            }
            let mut run = capture.run.into_captured();
            for output in &capture.outputs {
                let Some(obs) = run.checkpoints.get_mut(output.checkpoint) else {
                    return EntryLoad::Corrupt(format!(
                        "output {} names checkpoint {} of {}",
                        output.relative_path,
                        output.checkpoint,
                        run.checkpoints.len()
                    ));
                };
                match self.read_blob(output) {
                    Ok(bytes) => {
                        obs.output_files.insert(output.relative_path.clone(), bytes);
                    }
                    Err(reason) => return EntryLoad::Corrupt(reason),
                }
            }
            loaded.insert(fingerprint, run);
        }
        EntryLoad::Loaded(loaded)
    }

    /// Persist `captures` (fingerprint -> (case id, run)) as the entry of `key`: blobs first,
    /// then the entry, each written atomically. Fails closed, before anything is written, when
    /// any capture is not a clean capture or carries console-derived text.
    fn persist(
        &self,
        workflow_id: &str,
        key: &ReferenceCacheKey,
        captures: &BTreeMap<String, (String, CapturedRun)>,
    ) -> Result<(), DifferentialError> {
        let path = self
            .entry_path(workflow_id)
            .ok_or_else(|| cache_err("the reference cache is disabled"))?;
        let mut persistable = Vec::with_capacity(captures.len());
        for (fingerprint, (case_id, run)) in captures {
            let (stored, files) = CachedRun::persistable(run).map_err(|reason| {
                cache_err(format!(
                    "refusing to cache the capture of {case_id}: {reason}"
                ))
            })?;
            persistable.push((fingerprint, case_id, stored, files));
        }
        let mut cached = BTreeMap::new();
        for (fingerprint, case_id, stored, files) in persistable {
            let mut outputs = Vec::new();
            for (k, relative_path, bytes) in files {
                let sha256 = sha256_hex(&bytes);
                self.write_blob(&sha256, &bytes)?;
                outputs.push(CachedOutput {
                    checkpoint: k,
                    relative_path,
                    sha256,
                    byte_length: bytes.len() as u64,
                });
            }
            cached.insert(
                fingerprint.clone(),
                CachedCapture {
                    case_id: case_id.clone(),
                    run: stored,
                    outputs,
                },
            );
        }
        let entry = ReferenceCacheEntry {
            schema: REFERENCE_CAPTURE_SCHEMA.to_string(),
            schema_version: REFERENCE_CAPTURE_SCHEMA_VERSION,
            workflow_id: workflow_id.to_string(),
            key: key.digest.clone(),
            components: key.components.clone(),
            written_at_utc: bundles::utc_timestamp_now(),
            captures_sha256: canonical_sha256(&cached)?,
            captures: cached,
        };
        let mut json = serde_json::to_vec(&entry)?;
        json.push(b'\n');
        bundles::write_atomic(&path, &json)
    }

    /// A per-workflow reference session over `live`: a [`DifferentialEngine`] that serves cached
    /// captures for `key` and captures (then caches) everything else live. `key` is `Err` when
    /// it could not be computed: the session then runs live without the cache (fail closed).
    #[must_use]
    pub fn session<'a>(
        &'a self,
        workflow_id: &str,
        key: Result<ReferenceCacheKey, String>,
        live: &'a (dyn DifferentialEngine + Sync),
    ) -> ReferenceSession<'a> {
        let mut session = ReferenceSession {
            cache: self,
            live,
            workflow_id: workflow_id.to_string(),
            key: None,
            disabled_reason: None,
            lookup: String::new(),
            loaded: BTreeMap::new(),
            state: Mutex::new(SessionState::default()),
        };
        if !self.enabled() {
            session.disabled_reason = Some(
                self.disabled_reason
                    .clone()
                    .unwrap_or_else(|| "the reference cache is disabled".to_string()),
            );
            return session;
        }
        let key = match key {
            Ok(key) => key,
            Err(reason) => {
                session.disabled_reason =
                    Some(format!("cache key unavailable (fail closed): {reason}"));
                return session;
            }
        };
        session.lookup = if self.refresh {
            format!("{ENV_REFRESH_STATA_CACHE}=1 forces a live re-capture")
        } else {
            match self.load_entry(workflow_id, &key) {
                EntryLoad::Loaded(loaded) => {
                    let lookup = format!("entry with {} capture(s)", loaded.len());
                    session.loaded = loaded;
                    lookup
                }
                EntryLoad::Missing => "no cache entry".to_string(),
                EntryLoad::Mismatch(reason) => format!("stale entry: {reason}"),
                EntryLoad::Corrupt(reason) => format!("corrupt entry: {reason}"),
            }
        };
        session.key = Some(key);
        session
    }
}

/// Whether `path` lies inside the git workspace (lexically, and after resolving the existing
/// part of `path`).
fn inside_workspace(path: &Path) -> bool {
    let workspace = bundles::workspace_root();
    let workspace_canonical = fs::canonicalize(&workspace).unwrap_or(workspace.clone());
    let mut existing = path.to_path_buf();
    let mut rest = Vec::new();
    while !existing.exists() {
        match (
            existing.file_name().map(ToOwned::to_owned),
            existing.parent(),
        ) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                existing = parent.to_path_buf();
            }
            _ => break,
        }
    }
    let mut resolved = fs::canonicalize(&existing).unwrap_or(existing);
    for name in rest.into_iter().rev() {
        resolved.push(name);
    }
    path.starts_with(&workspace)
        || path.starts_with(&workspace_canonical)
        || resolved.starts_with(&workspace)
        || resolved.starts_with(&workspace_canonical)
}

#[derive(Debug, Default)]
struct SessionState {
    /// Captures this run used (fingerprint -> (case id, run)); persisted as the new entry.
    used: BTreeMap<String, (String, CapturedRun)>,
    hits: usize,
    live: usize,
    uncacheable: usize,
    failed: usize,
    notes: std::collections::BTreeSet<String>,
}

/// One workflow's reference engine: cached captures first, live stata-se otherwise.
pub struct ReferenceSession<'a> {
    cache: &'a ReferenceCache,
    live: &'a (dyn DifferentialEngine + Sync),
    workflow_id: String,
    key: Option<ReferenceCacheKey>,
    disabled_reason: Option<String>,
    lookup: String,
    loaded: BTreeMap<String, CapturedRun>,
    state: Mutex<SessionState>,
}

impl ReferenceSession<'_> {
    fn state(&self) -> std::sync::MutexGuard<'_, SessionState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn capture(&self, case: &DiffCase) -> Result<CapturedRun, DifferentialError> {
        if self.key.is_none() {
            return match self.live.execute_run(case) {
                Ok(run) => {
                    self.state().live += 1;
                    Ok(normalize_reference_run(case, run))
                }
                Err(err) => {
                    self.state().failed += 1;
                    Err(err)
                }
            };
        }
        let snapshot = VerifiedInputSnapshot::materialize(case)?;
        let fingerprint = case_fingerprint(&snapshot)?;
        if !self.cache.refresh
            && let Some(run) = self.loaded.get(&fingerprint)
        {
            // A cached capture is served only if it is still cacheable for this exact case.
            if let Some(reason) = uncacheable_reason(case, run) {
                self.state().notes.insert(format!(
                    "cached capture of {} rejected (re-captured live): {reason}",
                    case.case_id
                ));
            } else {
                let mut state = self.state();
                state.hits += 1;
                state
                    .used
                    .insert(fingerprint, (case.case_id.clone(), run.clone()));
                return Ok(run.clone());
            }
        }
        let run = match self.live.execute_run(snapshot.case()) {
            Ok(run) => normalize_reference_run(case, run),
            Err(err) => {
                self.state().failed += 1;
                return Err(err);
            }
        };
        let mut state = self.state();
        state.live += 1;
        let overlay_drift = self.key.as_ref().is_some_and(|key| {
            key.components.reference_overlay.packages != case.effective_reference_ssc_packages()
        });
        match uncacheable_reason(case, &run) {
            None if !overlay_drift => {
                state
                    .used
                    .insert(fingerprint, (case.case_id.clone(), run.clone()));
            }
            reason => {
                state.uncacheable += 1;
                state.notes.insert(format!(
                    "{} not cached: {}",
                    case.case_id,
                    reason.unwrap_or_else(|| {
                        "its reference SSC packages differ from the keyed overlay".to_string()
                    })
                ));
            }
        }
        Ok(run)
    }

    /// Persist the captures this run used (atomically) and return the workflow's provenance.
    #[must_use]
    pub fn finish(self) -> WorkflowCacheProvenance {
        let state = self
            .state
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(key) = self.key else {
            return WorkflowCacheProvenance {
                status: CacheStatus::Disabled,
                key_prefix: None,
                captures_cached: 0,
                captures_live: state.live,
                captures_uncacheable: state.uncacheable,
                captures_failed: state.failed,
                detail: self
                    .disabled_reason
                    .unwrap_or_else(|| "the reference cache is disabled".to_string()),
            };
        };
        let mut detail = vec![self.lookup.clone()];
        let unchanged = state.live == 0
            && state.used.len() == self.loaded.len()
            && state.used.keys().eq(self.loaded.keys());
        if !unchanged && !state.used.is_empty() {
            match self.cache.persist(&self.workflow_id, &key, &state.used) {
                Ok(()) => detail.push(format!(
                    "wrote {} capture(s) to the entry",
                    state.used.len()
                )),
                Err(err) => detail.push(format!("could not write the entry: {err}")),
            }
        }
        detail.extend(state.notes.iter().cloned());
        let status = if self.cache.refresh {
            CacheStatus::Refreshed
        } else if state.live == 0 && state.failed == 0 && state.hits > 0 {
            CacheStatus::Hit
        } else {
            CacheStatus::Miss
        };
        WorkflowCacheProvenance {
            status,
            key_prefix: Some(key.prefix()),
            captures_cached: state.hits,
            captures_live: state.live,
            captures_uncacheable: state.uncacheable,
            captures_failed: state.failed,
            detail: detail.join("; "),
        }
    }
}

impl DifferentialEngine for ReferenceSession<'_> {
    fn name(&self) -> &str {
        self.live.name()
    }

    /// Legacy single-observation runs are never cached.
    fn execute(&self, case: &DiffCase) -> Result<CapturedObservation, DifferentialError> {
        self.live.execute(case)
    }

    fn execute_run(&self, case: &DiffCase) -> Result<CapturedRun, DifferentialError> {
        self.capture(case)
    }
}
