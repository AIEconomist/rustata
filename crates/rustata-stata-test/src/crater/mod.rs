//! Two-tier Rust `crater`-style empirical economics corpus harness.
//!
//! - **Tier A ([`census`]):** `.do`/`.ado`/`.mata`-only ingestion & static parser/footgun/command
//!   census across Harvard Dataverse & Zenodo deposits (skipping data blobs).
//! - **Tier B ([`runner`]):** Full-bundle `stata-se` qualification, failure taxonomy, fail-closed
//!   reference caching under `$RUSTATA_STATA_REF_CACHE/crater-v1/`, deterministic locked 75/25
//!   `SHA256(doi + fixed_salt)` Dev / Sealed Hold-Out partition, Dev failure-clustered hardening,
//!   and Blind Sealed Hold-Out checkpoint evaluation with strict firewall redaction.
//!
//! **Clean-room & data hygiene:** All third-party deposits, scripts, datasets, and raw logs live
//! strictly outside git under `RUSTATA_CRATER_CACHE` (default `~/.cache/rustata-crater/`).

pub mod census;
pub mod ingest;
pub mod runner;
pub mod ssc_stage;

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::report::bench::speedup;
use crate::report::clock::{
    MatchedTiming, PaperClocks, PaperLengthBucket, TimingBasis, render_paper_length_table,
    speedup_by_paper_length,
};

/// Environment variable holding the secret split salt (second in [`resolve_split_salt`]'s order).
pub const ENV_CRATER_SPLIT_SALT: &str = "RUSTATA_CRATER_SPLIT_SALT";

/// Location of the untracked split-salt file beneath the user's config home.
const SPLIT_SALT_CONFIG_FILE: &str = "rustata/crater-split-salt";

/// Target percentage assigned to the sealed Hold-Out split (`25` => ~25% hold-out, ~75% dev).
pub const HOLDOUT_PERCENT: u64 = 25;

/// Environment override for the crater cache root outside git (default `~/.cache/rustata-crater`).
pub const ENV_CRATER_CACHE: &str = "RUSTATA_CRATER_CACHE";

/// Resolve the out-of-git crater cache root.
#[must_use]
pub fn default_crater_root() -> PathBuf {
    if let Some(dir) = std::env::var_os(ENV_CRATER_CACHE).filter(|v| !v.is_empty()) {
        return PathBuf::from(dir);
    }
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".cache/rustata-crater")
}

/// Resolve the secret salt of the deterministic 75/25 Dev / Hold-Out split, failing closed.
///
/// The salt decides which DOIs are sealed Hold-Out, so it is never compiled in or committed. The
/// first configured source wins, and a source that is set but blank or unreadable is an error
/// rather than a reason to try the next one:
/// 1. `explicit` (the `--salt` flag), used verbatim;
/// 2. [`ENV_CRATER_SPLIT_SALT`], used verbatim;
/// 3. `$XDG_CONFIG_HOME/rustata/crater-split-salt` when `XDG_CONFIG_HOME` is non-empty, else
///    `$HOME/.config/rustata/crater-split-salt`, with surrounding whitespace trimmed.
///
/// Error messages name the source at fault and never contain a salt value.
pub fn resolve_split_salt(explicit: Option<&str>) -> Result<String, String> {
    resolve_split_salt_from(
        explicit,
        std::env::var_os(ENV_CRATER_SPLIT_SALT).as_deref(),
        std::env::var_os("XDG_CONFIG_HOME").as_deref(),
        std::env::var_os("HOME").as_deref(),
    )
}

/// [`resolve_split_salt`] over explicit environment values, so tests never read the host's.
fn resolve_split_salt_from(
    explicit: Option<&str>,
    env_salt: Option<&OsStr>,
    xdg_config_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Result<String, String> {
    if let Some(salt) = explicit {
        if salt.trim().is_empty() {
            return Err("crater split salt given by --salt is empty".into());
        }
        return Ok(salt.to_string());
    }
    if let Some(raw) = env_salt {
        let salt = raw.to_str().ok_or_else(|| {
            format!("crater split salt in {ENV_CRATER_SPLIT_SALT} is not valid UTF-8")
        })?;
        if salt.trim().is_empty() {
            return Err(format!(
                "crater split salt in {ENV_CRATER_SPLIT_SALT} is set but empty"
            ));
        }
        return Ok(salt.to_string());
    }
    let not_configured = |looked_at: &str| {
        format!(
            "no crater split salt is configured ({looked_at}); set {ENV_CRATER_SPLIT_SALT} or \
             write the salt to $HOME/.config/{SPLIT_SALT_CONFIG_FILE} \
             ($XDG_CONFIG_HOME/{SPLIT_SALT_CONFIG_FILE} when XDG_CONFIG_HOME is set). There is \
             no built-in default: a wrong salt would move sealed Hold-Out DOIs into Dev"
        )
    };
    let config_home = xdg_config_home
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            home.filter(|v| !v.is_empty())
                .map(|h| Path::new(h).join(".config"))
        });
    let Some(path) = config_home.map(|dir| dir.join(SPLIT_SALT_CONFIG_FILE)) else {
        return Err(not_configured("neither XDG_CONFIG_HOME nor HOME is set"));
    };
    let raw = match std::fs::read_to_string(&path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(not_configured(&format!("{} not found", path.display())));
        }
        Err(e) => {
            return Err(format!(
                "failed to read crater split salt file {}: {e}",
                path.display()
            ));
        }
    };
    let salt = raw.trim();
    if salt.is_empty() {
        return Err(format!(
            "crater split salt file {} is empty",
            path.display()
        ));
    }
    if salt.contains(['\n', '\r']) {
        return Err(format!(
            "crater split salt file {} must hold exactly one line",
            path.display()
        ));
    }
    Ok(salt.to_string())
}

/// Default staged SSC `PLUS` cache directory beneath `root` (`<root>/ssc-plus`).
#[must_use]
pub fn default_ssc_plus_dir(root: &Path) -> PathBuf {
    root.join("ssc-plus")
}

/// Default isolated Stata-only native-companion `PLUS` directory beneath `root`
/// (`<root>/stata-native-plus`). Mounted ONLY on `stata-se`, NEVER on `rustata-cli`.
#[must_use]
pub fn default_stata_native_plus_dir(root: &Path) -> PathBuf {
    root.join("stata-native-plus")
}

/// Resolve the active SSC `PLUS` directory: explicit `--ssc-plus` if given, else `<root>/ssc-plus`
/// whenever it already exists with a `stata.trk` ledger (unless explicitly disabled).
#[must_use]
pub fn resolve_default_ssc_plus_dir(
    root: &Path,
    explicit: Option<&Path>,
    disabled: bool,
) -> Option<PathBuf> {
    if disabled {
        return None;
    }
    if let Some(p) = explicit {
        return Some(std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()));
    }
    let candidate = default_ssc_plus_dir(root);
    if candidate.join("stata.trk").is_file() {
        Some(std::fs::canonicalize(&candidate).unwrap_or(candidate))
    } else {
        None
    }
}

/// Resolve the active Stata-only native-companion `PLUS` directory: explicit `--stata-native-plus`
/// if given, else `<root>/stata-native-plus` whenever it already exists with a `stata.trk` ledger
/// (unless explicitly disabled).
#[must_use]
pub fn resolve_default_stata_native_plus_dir(
    root: &Path,
    explicit: Option<&Path>,
    disabled: bool,
) -> Option<PathBuf> {
    if disabled {
        return None;
    }
    if let Some(p) = explicit {
        return Some(std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()));
    }
    let candidate = default_stata_native_plus_dir(root);
    if candidate.join("stata.trk").is_file() {
        Some(std::fs::canonicalize(&candidate).unwrap_or(candidate))
    } else {
        None
    }
}

/// Source repository archive of a deposit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveSource {
    HarvardDataverse,
    DataverseFederation,
    Zenodo,
    Osf,
    Dryad,
    WorldBank,
    LocalSeed,
}

/// Normalized license category recorded for clean-room / data hygiene governance.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum LicenseKind {
    Cc0,
    CcBy,
    CcByNc,
    CcBySa,
    Mit,
    Bsd,
    Gpl,
    Custom(String),
    Unknown,
}

impl LicenseKind {
    /// Normalize a raw license or terms-of-use string from Dataverse/Zenodo metadata.
    #[must_use]
    pub fn normalize(raw: Option<&str>) -> Self {
        let Some(text) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return Self::Unknown;
        };
        let lower = text.to_ascii_lowercase();
        if lower.contains("cc0") || lower.contains("public domain") || lower.contains("waiver") {
            Self::Cc0
        } else if lower.contains("cc-by-nc") || lower.contains("by-nc") {
            Self::CcByNc
        } else if lower.contains("cc-by-sa") || lower.contains("by-sa") {
            Self::CcBySa
        } else if lower.contains("cc-by")
            || lower.contains("cc by")
            || lower.contains("creative commons attribution")
        {
            Self::CcBy
        } else if lower.contains("mit") {
            Self::Mit
        } else if lower.contains("bsd") {
            Self::Bsd
        } else if lower.contains("gpl") {
            Self::Gpl
        } else {
            let short: String = text.chars().take(64).collect();
            Self::Custom(short)
        }
    }

    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Cc0 => "CC0".into(),
            Self::CcBy => "CC-BY".into(),
            Self::CcByNc => "CC-BY-NC".into(),
            Self::CcBySa => "CC-BY-SA".into(),
            Self::Mit => "MIT".into(),
            Self::Bsd => "BSD".into(),
            Self::Gpl => "GPL".into(),
            Self::Custom(_) => "Custom".into(),
            Self::Unknown => "Unknown".into(),
        }
    }
}

/// Deposit metadata saved in `<deposit_dir>/manifest.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DepositManifest {
    pub doi: String,
    pub slug: String,
    pub source: ArchiveSource,
    pub title: String,
    pub journal: String,
    pub year: Option<u16>,
    pub license: LicenseKind,
    pub raw_license: Option<String>,
    pub total_bytes_remote: u64,
    pub downloaded_bytes: u64,
    pub script_files: Vec<String>,
    pub all_files: Vec<String>,
}

/// Deterministic Dev / Sealed Hold-Out partition assignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Split {
    Dev,
    HoldOut,
}

/// Deterministically assign a normalized DOI to [`Split::Dev`] (~75%) or [`Split::HoldOut`] (~25%)
/// using `SHA256(normalized_doi + "\n" + salt)`.
#[must_use]
pub fn assign_split(doi: &str, salt: &str) -> Split {
    let norm = normalize_doi(doi);
    let mut hasher = Sha256::new();
    hasher.update(norm.as_bytes());
    hasher.update(b"\n");
    hasher.update(salt.as_bytes());
    let digest = hasher.finalize();
    let bucket = u64::from_be_bytes(digest[..8].try_into().expect("8 bytes")) % 100;
    if bucket < HOLDOUT_PERCENT {
        Split::HoldOut
    } else {
        Split::Dev
    }
}

/// Normalize a DOI string (`doi:10.7910/DVN/ABC` or `https://doi.org/...` -> `10.7910/dvn/abc`).
#[must_use]
pub fn normalize_doi(raw: &str) -> String {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("https://doi.org/")
        .or_else(|| trimmed.strip_prefix("http://doi.org/"))
        .or_else(|| trimmed.strip_prefix("doi:"))
        .or_else(|| trimmed.strip_prefix("DOI:"))
        .unwrap_or(trimmed);
    stripped.trim().to_ascii_lowercase()
}

/// Convert a DOI into a safe single-segment filesystem directory slug (never `.`, `..`,
/// hidden dot-prefixed, or containing path traversal sequences).
#[must_use]
pub fn doi_slug(doi: &str) -> String {
    let norm = normalize_doi(doi);
    let mut out = String::with_capacity(norm.len());
    for ch in norm.chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        return "unknown_doi".into();
    }
    if out == "." || out == ".." || out.starts_with('.') || out.contains("..") {
        out = out.replace('.', "_");
    }
    if out.chars().all(|c| c == '_') {
        format!(
            "doi_{}",
            &crate::clean_room::sha256_hex(norm.as_bytes())[..12]
        )
    } else {
        out
    }
}

/// Parse the numeric generation of a valid Crater cohort label (`"v1"` -> `Some(1)`,
/// `"v2"` -> `Some(2)`, `"v3"` -> `Some(3)`).
#[must_use]
pub fn cohort_version_number(cohort: &str) -> Option<u32> {
    if !is_valid_cohort_version(cohort) {
        return None;
    }
    cohort[1..].parse::<u32>().ok()
}

/// Validate a Crater cohort label (`"v1"`, `"v2"`, `"v3"`, etc.) so arbitrary text, DOIs, or slugs
/// can never be smuggled through `cohort_version` into redacted reports or cache namespaces.
#[must_use]
pub fn is_valid_cohort_version(cohort: &str) -> bool {
    let bytes = cohort.as_bytes();
    bytes.len() >= 2
        && bytes.len() <= 8
        && bytes[0] == b'v'
        && bytes[1] != b'0'
        && bytes[1..].iter().all(u8::is_ascii_digit)
}

fn default_cohort_version() -> String {
    "v1".to_string()
}

fn is_zero_usize(v: &usize) -> bool {
    *v == 0
}

/// Locked partition manifest written BEFORE the first Rustata run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockedPartition {
    pub schema_version: u32,
    #[serde(default = "default_cohort_version")]
    pub cohort_version: String,
    pub salt: String,
    pub holdout_percent: u64,
    pub qualified_total: usize,
    #[serde(default)]
    pub holdout_count: usize,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub v1_dev_count: usize,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub v2_fresh_dev_count: usize,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub v3_fresh_dev_count: usize,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub v1_holdout_count: usize,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub v2_fresh_holdout_count: usize,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub v3_fresh_holdout_count: usize,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub baseline_missing_dev_count: usize,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub baseline_missing_holdout_count: usize,
    pub dev_dois: Vec<String>,
    pub holdout_dois: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub v1_holdout_dois: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub v2_fresh_holdout_dois: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub v3_fresh_holdout_dois: Vec<String>,
}

impl LockedPartition {
    /// Build a locked partition over unique Stata-qualified DOIs (sorted deterministically).
    #[must_use]
    pub fn build(qualified_dois: &[String], salt: &str) -> Self {
        let mut uniq: Vec<String> = qualified_dois.iter().map(|d| normalize_doi(d)).collect();
        uniq.sort();
        uniq.dedup();
        let mut dev_dois = Vec::new();
        let mut holdout_dois = Vec::new();
        for doi in &uniq {
            match assign_split(doi, salt) {
                Split::Dev => dev_dois.push(doi.clone()),
                Split::HoldOut => holdout_dois.push(doi.clone()),
            }
        }
        let holdout_count = holdout_dois.len();
        Self {
            schema_version: 1,
            cohort_version: default_cohort_version(),
            salt: salt.to_string(),
            holdout_percent: HOLDOUT_PERCENT,
            qualified_total: uniq.len(),
            holdout_count,
            v1_dev_count: 0,
            v2_fresh_dev_count: 0,
            v3_fresh_dev_count: 0,
            v1_holdout_count: 0,
            v2_fresh_holdout_count: 0,
            v3_fresh_holdout_count: 0,
            baseline_missing_dev_count: 0,
            baseline_missing_holdout_count: 0,
            dev_dois,
            holdout_dois,
            v1_holdout_dois: Vec::new(),
            v2_fresh_holdout_dois: Vec::new(),
            v3_fresh_holdout_dois: Vec::new(),
        }
    }

    /// Validate cohort provenance invariants (counts, ordering, uniqueness, hash-bucket
    /// membership, disjointness, and exact union with `holdout_dois`) across `v1`, `v2`, and
    /// `v3` partitions.
    pub fn validate_cohort_provenance(&self, label: &str) -> Result<(), String> {
        let Some(ver) = cohort_version_number(&self.cohort_version) else {
            return Err(format!(
                "invalid cohort_version `{}` in {label}",
                self.cohort_version
            ));
        };
        if ver > 3 {
            return Err(format!(
                "unsupported cohort_version `{}` in {label} (supported: v1, v2, v3)",
                self.cohort_version
            ));
        }
        if ver <= 2
            && (self.v3_fresh_dev_count > 0
                || self.v3_fresh_holdout_count > 0
                || !self.v3_fresh_holdout_dois.is_empty())
        {
            return Err(format!(
                "corrupt cohort provenance in {label}: v3_fresh fields must be empty for cohort `{}`",
                self.cohort_version
            ));
        }
        let has_any = ver > 1
            || !self.v1_holdout_dois.is_empty()
            || !self.v2_fresh_holdout_dois.is_empty()
            || !self.v3_fresh_holdout_dois.is_empty()
            || self.v1_holdout_count > 0
            || self.v2_fresh_holdout_count > 0
            || self.v3_fresh_holdout_count > 0
            || self.v1_dev_count > 0
            || self.v2_fresh_dev_count > 0
            || self.v3_fresh_dev_count > 0;
        if !has_any {
            return Ok(());
        }
        if self.salt.trim().is_empty() {
            return Err(format!("corrupt cohort provenance in {label}: empty salt"));
        }
        let dev_sum = self
            .v1_dev_count
            .saturating_add(self.v2_fresh_dev_count)
            .saturating_add(self.v3_fresh_dev_count);
        if dev_sum != self.dev_dois.len() {
            return Err(format!(
                "inconsistent cohort Dev provenance counts in {label}: v1={} + v2_fresh={} + v3_fresh={} != dev_dois={}",
                self.v1_dev_count,
                self.v2_fresh_dev_count,
                self.v3_fresh_dev_count,
                self.dev_dois.len()
            ));
        }
        let ho_sum = self
            .v1_holdout_count
            .saturating_add(self.v2_fresh_holdout_count)
            .saturating_add(self.v3_fresh_holdout_count);
        if ho_sum != self.holdout_dois.len() {
            return Err(format!(
                "inconsistent cohort Hold-Out provenance sum in {label}: v1={} + v2_fresh={} + v3_fresh={} != holdout_dois={}",
                self.v1_holdout_count,
                self.v2_fresh_holdout_count,
                self.v3_fresh_holdout_count,
                self.holdout_dois.len()
            ));
        }
        if self.v1_holdout_dois.len() != self.v1_holdout_count
            || self.v2_fresh_holdout_dois.len() != self.v2_fresh_holdout_count
            || self.v3_fresh_holdout_dois.len() != self.v3_fresh_holdout_count
        {
            return Err(format!(
                "inconsistent cohort Hold-Out provenance counts in {label}: v1=({}, {}), v2_fresh=({}, {}), v3_fresh=({}, {})",
                self.v1_holdout_dois.len(),
                self.v1_holdout_count,
                self.v2_fresh_holdout_dois.len(),
                self.v2_fresh_holdout_count,
                self.v3_fresh_holdout_dois.len(),
                self.v3_fresh_holdout_count
            ));
        }
        let mut union = std::collections::BTreeSet::new();
        for list in [
            &self.v1_holdout_dois,
            &self.v2_fresh_holdout_dois,
            &self.v3_fresh_holdout_dois,
        ] {
            let mut prev: Option<&str> = None;
            for d in list {
                if *d != normalize_doi(d) || assign_split(d, &self.salt) != Split::HoldOut {
                    return Err(format!(
                        "corrupt cohort Hold-Out provenance list in {label}"
                    ));
                }
                if let Some(p) = prev
                    && p >= d.as_str()
                {
                    return Err(format!(
                        "corrupt cohort Hold-Out provenance list in {label}: unsorted or duplicate"
                    ));
                }
                prev = Some(d.as_str());
                if !union.insert(d.clone()) {
                    return Err(format!(
                        "corrupt cohort Hold-Out provenance in {label}: overlapping Hold-Out cohort lists"
                    ));
                }
            }
        }
        let expected: std::collections::BTreeSet<String> =
            self.holdout_dois.iter().cloned().collect();
        if union != expected {
            return Err(format!(
                "corrupt cohort Hold-Out provenance in {label}: cohort Hold-Out union does not equal holdout_dois"
            ));
        }
        Ok(())
    }

    fn validate_unredacted_baseline(
        base: &Self,
        salt: &str,
        expected_ver: u32,
        label: &str,
    ) -> Result<
        (
            std::collections::BTreeSet<String>,
            std::collections::BTreeSet<String>,
        ),
        String,
    > {
        let Some(base_ver) = cohort_version_number(&base.cohort_version) else {
            return Err(format!(
                "{label} has invalid cohort_version `{}`",
                base.cohort_version
            ));
        };
        if base_ver != expected_ver {
            return Err(format!(
                "{label} must have cohort_version == `v{expected_ver}` (got `{}`)",
                base.cohort_version
            ));
        }
        if base.salt.trim().is_empty() || base.salt != salt {
            return Err(format!(
                "{label} salt mismatch (values withheld); refusing to mix salts"
            ));
        }
        if base.holdout_dois.len() != base.holdout_count
            || base.dev_dois.len().saturating_add(base.holdout_dois.len()) != base.qualified_total
        {
            return Err(format!(
                "{label} is redacted or incomplete; need unredacted partition.json"
            ));
        }
        base.validate_cohort_provenance(label)?;
        let mut base_dev = std::collections::BTreeSet::new();
        for raw in &base.dev_dois {
            let norm = normalize_doi(raw);
            if assign_split(&norm, salt) != Split::Dev || !base_dev.insert(norm) {
                return Err(format!(
                    "FIREWALL VIOLATION: {label} contains a duplicate or misplaced Dev DOI"
                ));
            }
        }
        let mut base_ho = std::collections::BTreeSet::new();
        for raw in &base.holdout_dois {
            let norm = normalize_doi(raw);
            if assign_split(&norm, salt) != Split::HoldOut || !base_ho.insert(norm) {
                return Err(format!(
                    "FIREWALL VIOLATION: {label} contains a duplicate or misplaced Hold-Out DOI"
                ));
            }
        }
        Ok((base_dev, base_ho))
    }

    /// Build a versioned cohort partition (`v1` or `v2`), tracking exact provenance against a
    /// read-only Cohort `v1` baseline partition for `v2`. For `v3`, use
    /// [`Self::build_v3_with_baselines`] which requires BOTH `v1` and `v2` baselines so v1 papers
    /// that dropped in v2 and requalified in v3 are never mislabeled as `v3_fresh`.
    pub fn build_with_cohort(
        qualified_dois: &[String],
        salt: &str,
        cohort_version: &str,
        v1_baseline: Option<&Self>,
    ) -> Result<Self, String> {
        if salt.trim().is_empty() {
            return Err("crater partition salt must be non-empty".into());
        }
        let cohort_trimmed = cohort_version.trim();
        let Some(target_ver) = cohort_version_number(cohort_trimmed) else {
            return Err(format!(
                "invalid crater cohort version `{cohort_trimmed}` (expected `v1`, `v2`, `v3`)"
            ));
        };
        if target_ver > 3 {
            return Err(format!(
                "unsupported crater cohort version `{cohort_trimmed}` (supported: v1, v2, v3)"
            ));
        }
        if target_ver == 3 {
            return Err(
                "cohort `v3` requires both v1 and v2 baselines; use LockedPartition::build_v3_with_baselines"
                    .into(),
            );
        }
        if target_ver == 2 && v1_baseline.is_none() {
            return Err(format!(
                "cohort `{cohort_trimmed}` requires an unredacted Cohort v1 baseline partition (--v1-partition) to track v1 vs v2-fresh provenance"
            ));
        }
        let mut part = Self::build(qualified_dois, salt);
        part.cohort_version = cohort_trimmed.to_string();
        if let Some(v1) = v1_baseline {
            if target_ver == 1 {
                return Err("cohort `v1` must not specify a prior baseline partition".into());
            }
            let (v1_dev, v1_ho) =
                Self::validate_unredacted_baseline(v1, salt, 1, "cohort v1 baseline")?;
            for d in &part.dev_dois {
                if v1_ho.contains(d) {
                    return Err(
                        "FIREWALL VIOLATION: Cohort v1 Hold-Out DOI landed in Cohort v2 Dev split"
                            .into(),
                    );
                }
            }
            for d in &part.holdout_dois {
                if v1_dev.contains(d) {
                    return Err(
                        "FIREWALL VIOLATION: Cohort v1 Dev DOI landed in Cohort v2 Hold-Out split"
                            .into(),
                    );
                }
            }
            let part_dev_set: std::collections::BTreeSet<&str> =
                part.dev_dois.iter().map(String::as_str).collect();
            let part_ho_set: std::collections::BTreeSet<&str> =
                part.holdout_dois.iter().map(String::as_str).collect();
            part.v1_dev_count = part.dev_dois.iter().filter(|d| v1_dev.contains(*d)).count();
            part.v2_fresh_dev_count = part.dev_dois.len().saturating_sub(part.v1_dev_count);
            part.v1_holdout_dois = part
                .holdout_dois
                .iter()
                .filter(|d| v1_ho.contains(*d))
                .cloned()
                .collect();
            part.v2_fresh_holdout_dois = part
                .holdout_dois
                .iter()
                .filter(|d| !v1_ho.contains(*d))
                .cloned()
                .collect();
            part.v1_holdout_count = part.v1_holdout_dois.len();
            part.v2_fresh_holdout_count = part.v2_fresh_holdout_dois.len();
            part.baseline_missing_dev_count = v1_dev
                .iter()
                .filter(|d| !part_dev_set.contains(d.as_str()))
                .count();
            part.baseline_missing_holdout_count = v1_ho
                .iter()
                .filter(|d| !part_ho_set.contains(d.as_str()))
                .count();
            part.validate_cohort_provenance("cohort v2")?;
        }
        Ok(part)
    }

    /// Validate that a read-only `(v1, v2)` baseline pair is unredacted, matches `salt`, and has
    /// exact Dev and Hold-Out provenance agreement (`v1 ∩ v2` counts + Hold-Out subset/disjointness).
    /// Called both fail-fast before running `qualify --cohort v3` and inside
    /// [`Self::build_v3_with_baselines`].
    pub fn validate_v1_v2_baselines(
        v1_baseline: &Self,
        v2_baseline: &Self,
        salt: &str,
    ) -> Result<(), String> {
        if salt.trim().is_empty() {
            return Err("crater partition salt must be non-empty".into());
        }
        let (v1_dev, v1_ho) =
            Self::validate_unredacted_baseline(v1_baseline, salt, 1, "cohort v1 baseline")?;
        let (v2_dev, v2_ho) =
            Self::validate_unredacted_baseline(v2_baseline, salt, 2, "cohort v2 baseline")?;

        let v1_v2_dev_overlap = v2_dev.intersection(&v1_dev).count();
        if v1_v2_dev_overlap != v2_baseline.v1_dev_count {
            return Err(format!(
                "cohort v1/v2 Dev baseline mismatch: overlap between v1 and v2 Dev sets ({v1_v2_dev_overlap}) != v2 baseline v1_dev_count ({})",
                v2_baseline.v1_dev_count
            ));
        }
        let v1_v2_ho_overlap = v2_ho.intersection(&v1_ho).count();
        if v1_v2_ho_overlap != v2_baseline.v1_holdout_count {
            return Err(format!(
                "cohort v1/v2 Hold-Out baseline mismatch: overlap between v1 and v2 Hold-Out sets ({v1_v2_ho_overlap}) != v2 baseline v1_holdout_count ({})",
                v2_baseline.v1_holdout_count
            ));
        }
        for d in &v2_baseline.v1_holdout_dois {
            if !v1_ho.contains(&normalize_doi(d)) {
                return Err(
                    "cohort v2 baseline lists a v1 Hold-Out DOI absent from cohort v1 baseline"
                        .into(),
                );
            }
        }
        for d in &v2_baseline.v2_fresh_holdout_dois {
            if v1_ho.contains(&normalize_doi(d)) {
                return Err(
                    "cohort v2 baseline mislabels a cohort v1 Hold-Out DOI as v2_fresh".into(),
                );
            }
        }
        Ok(())
    }

    /// Build a Cohort `v3` partition using BOTH read-only `v1` and `v2` baselines so exact
    /// `v1` / `v2_fresh` / `v3_fresh` provenance is computed by set membership (zero approximation
    /// and never mislabeling v1 papers that dropped in v2 and requalified in v3 as `v3_fresh`).
    ///
    /// When `allow_baseline_drops` is `false`, any `v2` baseline Dev or Hold-Out paper missing
    /// from `qualified_dois` fails closed with an identifier-free error; when `true`, the exact
    /// aggregate drop counts are recorded in `baseline_missing_dev_count` and
    /// `baseline_missing_holdout_count`.
    pub fn build_v3_with_baselines(
        qualified_dois: &[String],
        salt: &str,
        v1_baseline: &Self,
        v2_baseline: &Self,
        allow_baseline_drops: bool,
    ) -> Result<Self, String> {
        Self::validate_v1_v2_baselines(v1_baseline, v2_baseline, salt)?;
        let (v1_dev, v1_ho) =
            Self::validate_unredacted_baseline(v1_baseline, salt, 1, "cohort v1 baseline")?;
        let (v2_dev, v2_ho) =
            Self::validate_unredacted_baseline(v2_baseline, salt, 2, "cohort v2 baseline")?;

        let v2_fresh_dev: std::collections::BTreeSet<String> =
            v2_dev.difference(&v1_dev).cloned().collect();
        let v2_fresh_ho: std::collections::BTreeSet<String> =
            v2_ho.difference(&v1_ho).cloned().collect();
        let all_prior_dev: std::collections::BTreeSet<String> =
            v1_dev.union(&v2_dev).cloned().collect();
        let all_prior_ho: std::collections::BTreeSet<String> =
            v1_ho.union(&v2_ho).cloned().collect();

        let mut part = Self::build(qualified_dois, salt);
        part.cohort_version = "v3".to_string();

        for d in &part.dev_dois {
            if all_prior_ho.contains(d) {
                return Err(
                    "FIREWALL VIOLATION: prior v1/v2 Hold-Out DOI landed in Cohort v3 Dev split"
                        .into(),
                );
            }
        }
        for d in &part.holdout_dois {
            if all_prior_dev.contains(d) {
                return Err(
                    "FIREWALL VIOLATION: prior v1/v2 Dev DOI landed in Cohort v3 Hold-Out split"
                        .into(),
                );
            }
        }

        part.v1_dev_count = part.dev_dois.iter().filter(|d| v1_dev.contains(*d)).count();
        part.v2_fresh_dev_count = part
            .dev_dois
            .iter()
            .filter(|d| v2_fresh_dev.contains(*d))
            .count();
        part.v3_fresh_dev_count = part
            .dev_dois
            .iter()
            .filter(|d| !all_prior_dev.contains(*d))
            .count();

        part.v1_holdout_dois = part
            .holdout_dois
            .iter()
            .filter(|d| v1_ho.contains(*d))
            .cloned()
            .collect();
        part.v2_fresh_holdout_dois = part
            .holdout_dois
            .iter()
            .filter(|d| v2_fresh_ho.contains(*d))
            .cloned()
            .collect();
        part.v3_fresh_holdout_dois = part
            .holdout_dois
            .iter()
            .filter(|d| !all_prior_ho.contains(*d))
            .cloned()
            .collect();
        part.v1_holdout_count = part.v1_holdout_dois.len();
        part.v2_fresh_holdout_count = part.v2_fresh_holdout_dois.len();
        part.v3_fresh_holdout_count = part.v3_fresh_holdout_dois.len();

        let part_dev_set: std::collections::BTreeSet<&str> =
            part.dev_dois.iter().map(String::as_str).collect();
        let part_ho_set: std::collections::BTreeSet<&str> =
            part.holdout_dois.iter().map(String::as_str).collect();
        part.baseline_missing_dev_count = v2_dev
            .iter()
            .filter(|d| !part_dev_set.contains(d.as_str()))
            .count();
        part.baseline_missing_holdout_count = v2_ho
            .iter()
            .filter(|d| !part_ho_set.contains(d.as_str()))
            .count();

        if !allow_baseline_drops
            && (part.baseline_missing_dev_count > 0 || part.baseline_missing_holdout_count > 0)
        {
            return Err(format!(
                "BASELINE LOSS: cohort v3 dropped {} prior v2 Dev and {} prior v2 Hold-Out paper(s)",
                part.baseline_missing_dev_count, part.baseline_missing_holdout_count
            ));
        }

        part.validate_cohort_provenance("cohort v3")?;
        Ok(part)
    }

    /// Return a firewall-redacted copy that omits all Hold-Out DOIs (including any misplaced
    /// Hold-Out-bucket DOI in `dev_dois`, fail-closed on empty salt) while retaining aggregate counts.
    #[must_use]
    pub fn redacted(&self) -> Self {
        let dev_dois = if self.salt.trim().is_empty() {
            Vec::new()
        } else {
            self.dev_dois
                .iter()
                .filter(|d| assign_split(d, &self.salt) == Split::Dev)
                .cloned()
                .collect()
        };
        let cohort_version = if is_valid_cohort_version(&self.cohort_version) {
            self.cohort_version.clone()
        } else {
            "redacted".to_string()
        };
        Self {
            schema_version: self.schema_version,
            cohort_version,
            salt: self.salt.clone(),
            holdout_percent: self.holdout_percent,
            qualified_total: self.qualified_total,
            holdout_count: self.holdout_count.max(self.holdout_dois.len()),
            v1_dev_count: self.v1_dev_count,
            v2_fresh_dev_count: self.v2_fresh_dev_count,
            v3_fresh_dev_count: self.v3_fresh_dev_count,
            v1_holdout_count: self.v1_holdout_count.max(self.v1_holdout_dois.len()),
            v2_fresh_holdout_count: self
                .v2_fresh_holdout_count
                .max(self.v2_fresh_holdout_dois.len()),
            v3_fresh_holdout_count: self
                .v3_fresh_holdout_count
                .max(self.v3_fresh_holdout_dois.len()),
            baseline_missing_dev_count: self.baseline_missing_dev_count,
            baseline_missing_holdout_count: self.baseline_missing_holdout_count,
            dev_dois,
            holdout_dois: Vec::new(),
            v1_holdout_dois: Vec::new(),
            v2_fresh_holdout_dois: Vec::new(),
            v3_fresh_holdout_dois: Vec::new(),
        }
    }

    #[must_use]
    pub fn effective_holdout_count(&self) -> usize {
        self.holdout_count.max(self.holdout_dois.len())
    }

    #[must_use]
    pub fn split_of(&self, doi: &str) -> Option<Split> {
        let norm = normalize_doi(doi);
        if self.dev_dois.binary_search(&norm).is_ok() {
            Some(Split::Dev)
        } else if self.holdout_dois.binary_search(&norm).is_ok() {
            Some(Split::HoldOut)
        } else {
            None
        }
    }
}

/// Strict firewall policy preventing Hold-Out scripts, filenames, or error details from leaking
/// into Dev reports or Hold-Out checkpoint ledgers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HoldOutFirewall;

impl HoldOutFirewall {
    /// Verify a deposit is permitted in Dev hardening mode (rejects any Hold-Out-bucket DOI,
    /// qualified or not, and fails closed if salt is empty; error diagnostics are identifier-free).
    pub fn assert_dev_allowed(partition: &LockedPartition, doi: &str) -> Result<(), String> {
        if partition.salt.is_empty() {
            return Err("FIREWALL VIOLATION: locked partition salt is empty".into());
        }
        if assign_split(doi, &partition.salt) == Split::HoldOut {
            return Err(
                "FIREWALL VIOLATION: deposit hashes to the sealed Hold-Out bucket and may not be inspected in Dev mode"
                    .into(),
            );
        }
        match partition.split_of(doi) {
            Some(Split::Dev) => Ok(()),
            Some(Split::HoldOut) => Err(
                "FIREWALL VIOLATION: deposit belongs to the sealed Hold-Out split and may not be inspected in Dev mode"
                    .into(),
            ),
            None => Err(
                "FIREWALL VIOLATION: deposit is absent from the locked qualified partition".into(),
            ),
        }
    }

    /// Produce an aggregate-only blind checkpoint summary for the sealed Hold-Out split.
    /// Individual DOIs, script paths, stdout/stderr logs, and failure messages are NEVER retained.
    #[must_use]
    pub fn summarize_blind_holdout(
        checkpoint_label: &str,
        outcomes: &[runner::HoldOutRawOutcome],
    ) -> BlindHoldOutCheckpoint {
        let n_holdout = outcomes.len();
        let passed = outcomes.iter().filter(|o| o.pass).count();
        let pass_rate = if n_holdout > 0 {
            (passed as f64) / (n_holdout as f64)
        } else {
            0.0
        };
        let pass_clocks: Vec<PaperClocks> = outcomes
            .iter()
            .filter(|o| o.pass)
            .map(runner::HoldOutRawOutcome::clocks)
            .collect();
        let mut licenses = BTreeMap::new();
        for o in outcomes {
            *licenses.entry(o.license.label()).or_insert(0usize) += 1;
        }
        let has_v3_bucket = outcomes.iter().any(|o| o.cohort_bucket.is_some());
        let has_cohort_split = has_v3_bucket || outcomes.iter().any(|o| o.is_v2_fresh.is_some());
        let (
            v1_passed,
            v1_n_holdout,
            v2_fresh_passed,
            v2_fresh_n_holdout,
            v3_fresh_passed,
            v3_fresh_n_holdout,
        ) = if has_v3_bucket {
            let v1_all: Vec<_> = outcomes
                .iter()
                .filter(|o| o.cohort_bucket.as_deref() == Some("v1"))
                .collect();
            let v2_all: Vec<_> = outcomes
                .iter()
                .filter(|o| o.cohort_bucket.as_deref() == Some("v2_fresh"))
                .collect();
            let v3_all: Vec<_> = outcomes
                .iter()
                .filter(|o| o.cohort_bucket.as_deref() == Some("v3_fresh"))
                .collect();
            (
                Some(v1_all.iter().filter(|o| o.pass).count()),
                Some(v1_all.len()),
                Some(v2_all.iter().filter(|o| o.pass).count()),
                Some(v2_all.len()),
                Some(v3_all.iter().filter(|o| o.pass).count()),
                Some(v3_all.len()),
            )
        } else if has_cohort_split {
            let v1_all: Vec<_> = outcomes
                .iter()
                .filter(|o| o.is_v2_fresh == Some(false))
                .collect();
            let v2_all: Vec<_> = outcomes
                .iter()
                .filter(|o| o.is_v2_fresh == Some(true))
                .collect();
            (
                Some(v1_all.iter().filter(|o| o.pass).count()),
                Some(v1_all.len()),
                Some(v2_all.iter().filter(|o| o.pass).count()),
                Some(v2_all.len()),
                None,
                None,
            )
        } else {
            (None, None, None, None, None, None)
        };
        BlindHoldOutCheckpoint {
            schema_version: 1,
            checkpoint: checkpoint_label.to_string(),
            firewall_redacted: true,
            evaluation_count: 1,
            passed,
            n_holdout,
            pass_rate,
            v1_passed,
            v1_n_holdout,
            v2_fresh_passed,
            v2_fresh_n_holdout,
            v3_fresh_passed,
            v3_fresh_n_holdout,
            speedup: SpeedupSummary::from_clocks(&pass_clocks).without_paper_lengths(),
            licenses,
        }
    }
}

/// Summary distribution of 1-pass speedup ratios (stata-se time / Rustata time) at `threads = 1`,
/// all on one [`TimingBasis`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SpeedupSummary {
    /// What every time and ratio in this summary covers (summaries written before the paper-only
    /// clock name no basis and timed whole processes).
    #[serde(default)]
    pub timing_basis: TimingBasis,
    /// Papers with a paper-only time in both engines. `timing_basis` is `paper_only` exactly when
    /// there is a paper and that is every paper.
    #[serde(default)]
    pub papers_with_paper_time: usize,
    pub count: usize,
    pub p25: f64,
    pub median: f64,
    pub p75: f64,
    pub aggregate: f64,
    pub total_stata_ms: u64,
    pub total_rustata_ms: u64,
    /// The same papers by the length of their stata-se run (never recorded for the Hold-Out: a
    /// bucket can hold a single paper).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by_paper_length: Vec<PaperLengthBucket>,
}

impl SpeedupSummary {
    /// Summarize `papers` on ONE basis: paper-only times when every paper has them in both
    /// engines, otherwise whole processes for all of them. A cached stata-se capture taken before
    /// the timing markers existed has no paper-only time, and its whole-process time is never
    /// divided by a paper-only Rustata time.
    #[must_use]
    pub fn from_clocks(papers: &[PaperClocks]) -> Self {
        let paper_only = Self::on_basis(papers, TimingBasis::PaperOnly);
        if !papers.is_empty() && paper_only.count == papers.len() {
            return paper_only;
        }
        Self {
            papers_with_paper_time: paper_only.count,
            ..Self::on_basis(papers, TimingBasis::ProcessWall)
        }
    }

    /// The papers that do have paper-only times, when [`Self::from_clocks`] fell back to whole
    /// processes (`None` when it did not, or when no paper has them).
    #[must_use]
    pub fn paper_only_subset(papers: &[PaperClocks]) -> Option<Self> {
        let subset = Self::on_basis(papers, TimingBasis::PaperOnly);
        (0 < subset.count && subset.count < papers.len()).then_some(subset)
    }

    /// The papers of `papers` that both engines timed on `basis`.
    fn on_basis(papers: &[PaperClocks], basis: TimingBasis) -> Self {
        let timings: Vec<MatchedTiming> = papers.iter().filter_map(|p| p.on(basis)).collect();
        let ratios: Vec<f64> = timings.iter().filter_map(|t| t.speedup()).collect();
        let total = |pick: fn(&MatchedTiming) -> f64| timings.iter().map(pick).sum::<f64>();
        let (stata, rustata) = (total(|t| t.stata_ms), total(|t| t.rustata_ms));
        Self {
            timing_basis: basis,
            aggregate: speedup(stata, rustata).unwrap_or(0.0),
            papers_with_paper_time: match basis {
                TimingBasis::PaperOnly => timings.len(),
                TimingBasis::ProcessWall => 0,
            },
            by_paper_length: speedup_by_paper_length(&timings),
            ..Self::from_samples(&ratios, stata.round() as u64, rustata.round() as u64)
        }
    }

    /// Without the per-length breakdown.
    #[must_use]
    pub fn without_paper_lengths(mut self) -> Self {
        self.by_paper_length = Vec::new();
        self
    }

    #[must_use]
    pub fn from_samples(samples: &[f64], total_stata_ms: u64, total_rustata_ms: u64) -> Self {
        let mut sorted: Vec<f64> = samples
            .iter()
            .copied()
            .filter(|v| v.is_finite() && *v > 0.0)
            .collect();
        sorted.sort_by(f64::total_cmp);
        let pct = |q: f64| -> f64 {
            if sorted.is_empty() {
                return 0.0;
            }
            let idx = ((sorted.len() - 1) as f64 * q).round() as usize;
            sorted[idx.min(sorted.len() - 1)]
        };
        let aggregate = if total_rustata_ms > 0 {
            (total_stata_ms as f64) / (total_rustata_ms as f64)
        } else {
            0.0
        };
        Self {
            count: sorted.len(),
            p25: pct(0.25),
            median: pct(0.50),
            p75: pct(0.75),
            aggregate,
            total_stata_ms,
            total_rustata_ms,
            ..Self::default()
        }
    }

    /// What the summary's times cover, or `none` when it times no paper.
    #[must_use]
    pub fn basis_label(&self) -> &'static str {
        if self.count == 0 {
            "none"
        } else {
            self.timing_basis.label()
        }
    }

    /// Median, quartiles, totals and basis as two Markdown bullets.
    fn render_markdown(&self) -> String {
        if self.count == 0 {
            return "- 1-pass parity speedup vs `stata-se`: none (no passing paper was timed)\n"
                .into();
        }
        format!(
            "- 1-pass parity speedup vs `stata-se`, {} time: median **{:.2}x**, p25 {:.2}x, p75 {:.2}x\n- Total {} time of those {} passing papers: **{:.1}s** Stata vs **{:.1}s** Rustata (**{:.2}x**)\n",
            self.timing_basis.label(),
            self.median,
            self.p25,
            self.p75,
            self.timing_basis.label(),
            self.count,
            self.total_stata_ms as f64 / 1000.0,
            self.total_rustata_ms as f64 / 1000.0,
            self.aggregate,
        )
    }
}

/// Blind Sealed Hold-Out evaluation checkpoint (strictly aggregate-only).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BlindHoldOutCheckpoint {
    pub schema_version: u32,
    pub checkpoint: String,
    pub firewall_redacted: bool,
    #[serde(default)]
    pub evaluation_count: u64,
    pub passed: usize,
    pub n_holdout: usize,
    pub pass_rate: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v1_passed: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v1_n_holdout: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v2_fresh_passed: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v2_fresh_n_holdout: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v3_fresh_passed: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub v3_fresh_n_holdout: Option<usize>,
    pub speedup: SpeedupSummary,
    pub licenses: BTreeMap<String, usize>,
}

/// Unified machine-readable ledger covering Tier A census, Tier B qualification, Dev hardening,
/// and Blind Sealed Hold-Out evaluation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CraterReport {
    pub schema_version: u32,
    pub threads: usize,
    pub tier_a: Option<census::TierACensusReport>,
    pub qualification: Option<runner::QualificationReport>,
    pub dev: Option<runner::DevRunReport>,
    pub blind_holdout: Option<BlindHoldOutCheckpoint>,
}

fn sanitize_license_counts(raw: &BTreeMap<String, usize>) -> BTreeMap<String, usize> {
    const ALLOWED: &[&str] = &[
        "CC0", "CC-BY", "CC-BY-SA", "CC-BY-NC", "MIT", "BSD", "GPL", "Custom", "Unknown",
    ];
    let mut out = BTreeMap::new();
    for (k, &v) in raw {
        let bucket = if ALLOWED.contains(&k.as_str()) {
            k.as_str()
        } else {
            "Custom"
        };
        *out.entry(bucket.to_string()).or_insert(0usize) += v;
    }
    out
}

fn sanitize_taxonomy_counts(raw: &BTreeMap<String, usize>) -> BTreeMap<String, usize> {
    const FIXED: &[&str] = &[
        "pass",
        "missing_data",
        "missing_ssc_package",
        "hardcoded_path",
        "non_stata_dependency",
        "version_drift",
        "timeout",
        "no_entrypoint",
    ];
    let mut out = BTreeMap::new();
    for (k, &v) in raw {
        let valid_other = k
            .strip_prefix("other_stata_error_r(")
            .and_then(|r| r.strip_suffix(')'))
            .is_some_and(|digits| {
                !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit() || b == b'-')
            });
        let bucket = if FIXED.contains(&k.as_str()) || valid_other {
            k.as_str()
        } else {
            "other_stata_error_r(1)"
        };
        *out.entry(bucket.to_string()).or_insert(0usize) += v;
    }
    out
}

fn rebuild_dev_clusters_from_outcomes(
    outcomes: &[runner::DevOutcome],
) -> Vec<runner::FailureCluster> {
    let mut clusters_map: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for o in outcomes {
        if let Some(sig) = &o.failure_signature {
            clusters_map
                .entry(sig.clone())
                .or_default()
                .push(o.doi.clone());
        }
    }
    let mut failure_clusters: Vec<runner::FailureCluster> = clusters_map
        .into_iter()
        .map(|(signature, mut dois)| {
            dois.sort();
            dois.dedup();
            let count = dois.len();
            dois.truncate(5);
            runner::FailureCluster {
                signature,
                count,
                sample_dois: dois,
            }
        })
        .collect();
    failure_clusters.sort_by(|a, b| {
        b.count
            .cmp(&a.count)
            .then_with(|| a.signature.cmp(&b.signature))
    });
    failure_clusters
}

fn looks_like_clean_failure_signature(sig: &str) -> bool {
    let low = sig.to_ascii_lowercase();
    if low.contains("10.") || low.contains("doi:") {
        return false;
    }
    matches!(
        sig,
        "timeout"
            | "stale_ref_cache_key"
            | "transform_drift"
            | "missing_ref_cache"
            | "missing_ref_cache_file"
            | "corrupt_ref_cache"
            | "input_hash_error"
            | "stage_tempdir_error"
            | "stage_copy_error"
    ) || sig.starts_with("diff:")
        || sig.starts_with("r(")
        || sig.starts_with("error (r(")
}

fn is_clean_census_command_token(tok: &str) -> bool {
    if tok.is_empty() || tok.len() > 64 {
        return false;
    }
    let low = tok.to_ascii_lowercase();
    if low.contains("10.") || low.contains("doi:") || low.contains("10_") {
        return false;
    }
    let mut bytes = tok.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b':')
}

fn contains_doi_like_marker(s: &str, holdout_dois: &[String]) -> bool {
    let low = s.to_ascii_lowercase();
    if low.contains("10.") || low.contains("doi:") {
        return true;
    }
    for h in holdout_dois {
        let h_low = h.to_ascii_lowercase();
        let h_slug = doi_slug(h).to_ascii_lowercase();
        if low.contains(&h_low) || (!h_slug.is_empty() && low.contains(&h_slug)) {
            return true;
        }
    }
    false
}

impl CraterReport {
    /// Enforce the Hold-Out firewall across EVERY public field in the combined ledger:
    /// - Strips every Hold-Out-bucket DOI from `qualification.records`, `qualification.partition`,
    ///   `dev.outcomes`, and `dev.failure_clusters[*].sample_dois` (fail-closed when salt is
    ///   absent or empty).
    /// - Rebuilds `dev.failure_clusters` directly from validated Dev `outcomes` when outcomes are
    ///   present, and validates/scrubs cluster signatures when outcomes are absent.
    /// - Collapses any legacy/arbitrary license keys into canonical fixed buckets (`"Custom"`)
    ///   across Tier A, Tier B qualification, and Blind Hold-Out checkpoints.
    /// - Whitelists `qualification.taxonomy_counts` keys and validates surviving record slugs.
    #[must_use]
    pub fn redacted(&self) -> Self {
        let salt = self
            .qualification
            .as_ref()
            .map(|q| q.partition.salt.as_str())
            .filter(|s| !s.trim().is_empty());
        let is_safe_dev_doi = |doi: &str| -> bool {
            let Some(s) = salt else {
                return false;
            };
            if assign_split(doi, s) != Split::Dev {
                return false;
            }
            if let Some(q) = &self.qualification
                && q.partition.split_of(doi) == Some(Split::HoldOut)
            {
                return false;
            }
            true
        };

        let holdout_dois: Vec<String> = self
            .qualification
            .as_ref()
            .map(|q| {
                let mut all = q.partition.holdout_dois.clone();
                all.extend(q.partition.v1_holdout_dois.iter().cloned());
                all.extend(q.partition.v2_fresh_holdout_dois.iter().cloned());
                all.extend(q.partition.v3_fresh_holdout_dois.iter().cloned());
                all.sort();
                all.dedup();
                all
            })
            .unwrap_or_default();

        let tier_a = self.tier_a.as_ref().map(|a| {
            let mut copy = a.clone();
            copy.licenses = sanitize_license_counts(&copy.licenses);
            copy.top_commands.retain(|(cmd, _)| {
                is_clean_census_command_token(cmd) && !contains_doi_like_marker(cmd, &holdout_dois)
            });
            copy.by_journal
                .retain(|k, _| !contains_doi_like_marker(k, &holdout_dois));
            for bucket in copy.by_journal.values_mut() {
                bucket.top_commands.retain(|cmd, _| {
                    is_clean_census_command_token(cmd)
                        && !contains_doi_like_marker(cmd, &holdout_dois)
                });
            }
            for bucket in copy.by_year.values_mut() {
                bucket.top_commands.retain(|cmd, _| {
                    is_clean_census_command_token(cmd)
                        && !contains_doi_like_marker(cmd, &holdout_dois)
                });
            }
            copy
        });

        let qualification = self.qualification.as_ref().map(|q| {
            let filtered_records = q
                .records
                .iter()
                .filter(|r| is_safe_dev_doi(&r.doi) && r.slug == doi_slug(&r.doi))
                .cloned()
                .map(|mut r| {
                    if matches!(r.license, LicenseKind::Custom(_)) {
                        r.license = LicenseKind::Custom(String::new());
                    }
                    if matches!(r.category, runner::StataQualCategory::InfraError(_)) {
                        r.category = runner::StataQualCategory::InfraError("infra_error".into());
                    }
                    if let Some(hint) = &r.missing_command_hint
                        && (!is_clean_census_command_token(hint)
                            || contains_doi_like_marker(hint, &holdout_dois))
                    {
                        r.missing_command_hint = None;
                    }
                    r
                })
                .collect();
            runner::QualificationReport {
                schema_version: q.schema_version,
                total_sampled: q.total_sampled,
                qualified_count: q.qualified_count,
                taxonomy_counts: sanitize_taxonomy_counts(&q.taxonomy_counts),
                licenses: sanitize_license_counts(&q.licenses),
                partition: q.partition.redacted(),
                records: filtered_records,
            }
        });
        let dev = self.dev.as_ref().map(|d| {
            let outcomes: Vec<runner::DevOutcome> = d
                .outcomes
                .iter()
                .filter(|o| is_safe_dev_doi(&o.doi) && o.slug == doi_slug(&o.doi))
                .cloned()
                .collect();
            let failure_clusters = if !d.outcomes.is_empty() {
                rebuild_dev_clusters_from_outcomes(&outcomes)
            } else {
                d.failure_clusters
                    .iter()
                    .filter(|c| looks_like_clean_failure_signature(&c.signature))
                    .cloned()
                    .map(|mut c| {
                        c.sample_dois.retain(|doi| is_safe_dev_doi(doi));
                        c
                    })
                    .collect()
            };
            runner::DevRunReport {
                schema_version: d.schema_version,
                threads: d.threads,
                total_dev: d.total_dev,
                passed: d.passed,
                pass_rate: d.pass_rate,
                speedup: d.speedup.clone(),
                speedup_paper_only_subset: d.speedup_paper_only_subset.clone(),
                failure_clusters,
                outcomes,
            }
        });
        let blind_holdout = self.blind_holdout.as_ref().map(|h| BlindHoldOutCheckpoint {
            schema_version: h.schema_version,
            checkpoint: h.checkpoint.clone(),
            firewall_redacted: true,
            evaluation_count: h.evaluation_count,
            passed: h.passed,
            n_holdout: h.n_holdout,
            pass_rate: h.pass_rate,
            v1_passed: h.v1_passed,
            v1_n_holdout: h.v1_n_holdout,
            v2_fresh_passed: h.v2_fresh_passed,
            v2_fresh_n_holdout: h.v2_fresh_n_holdout,
            v3_fresh_passed: h.v3_fresh_passed,
            v3_fresh_n_holdout: h.v3_fresh_n_holdout,
            speedup: h.speedup.clone().without_paper_lengths(),
            licenses: sanitize_license_counts(&h.licenses),
        });
        Self {
            schema_version: self.schema_version,
            threads: self.threads,
            tier_a,
            qualification,
            dev,
            blind_holdout,
        }
    }
}

/// Write firewall-redacted `crater-report.json` and `crater-report.md` into `out_dir`.
pub fn write_crater_report(report: &CraterReport, out_dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(out_dir)?;
    let safe = report.redacted();
    let json_path = out_dir.join("crater-report.json");
    let md_path = out_dir.join("crater-report.md");
    std::fs::write(&json_path, serde_json::to_string_pretty(&safe).unwrap())?;
    std::fs::write(&md_path, render_crater_markdown(&safe))?;
    Ok(())
}

/// Render human-readable markdown summary for `crater-report.md`.
#[must_use]
pub fn render_crater_markdown(report: &CraterReport) -> String {
    let mut md = String::new();
    md.push_str("# Rustata Two-Tier Crater Corpus Report\n\n");
    md.push_str(&format!("- **Parity threads:** `{}`\n\n", report.threads));

    if let Some(a) = &report.tier_a {
        md.push_str("## Tier A — Static `.do`/`.ado` Parser & Footgun Census\n\n");
        md.push_str(&format!(
            "- Deposits scanned (Dev bucket): **{}** | Hold-Out skipped: **{}** | Scripts parsed: **{}** | Clean parse rate: **{:.2}%** ({}/{}) | Total commands: **{}**\n",
            a.deposits_scanned,
            a.holdout_deposits_skipped,
            a.scripts_parsed,
            a.clean_parse_rate * 100.0,
            a.scripts_clean,
            a.scripts_parsed,
            a.total_commands
        ));
        md.push_str(&format!(
            "- Static footguns: hardcoded_abs_path={}, if_gt_missing_trap={}, unstable_sort={}, default_float_id={}, unseeded_rng={}, silent_capture={}\n\n",
            a.footguns.hardcoded_abs_path,
            a.footguns.if_gt_missing_trap,
            a.footguns.unstable_sort_before_order_dep,
            a.footguns.default_float_id,
            a.footguns.unseeded_random_or_sort,
            a.footguns.silent_capture,
        ));
        if !a.top_commands.is_empty() {
            md.push_str("| Top Command | Count |\n|---|---|\n");
            for (cmd, cnt) in a.top_commands.iter().take(15) {
                md.push_str(&format!("| `{cmd}` | {cnt} |\n"));
            }
            md.push('\n');
        }
        if !a.top_ssc_packages.is_empty() {
            md.push_str("| Top Community / SSC Package | Count |\n|---|---|\n");
            for (pkg, cnt) in a.top_ssc_packages.iter().take(15) {
                md.push_str(&format!("| `{pkg}` | {cnt} |\n"));
            }
            md.push('\n');
        }
    }

    if let Some(q) = &report.qualification {
        md.push_str("## Tier B — `stata-se` Baseline Qualification & Failure Taxonomy\n\n");
        let has_v3_provenance = cohort_version_number(&q.partition.cohort_version)
            .is_some_and(|v| v >= 3)
            || q.partition.v3_fresh_dev_count > 0
            || q.partition.v3_fresh_holdout_count > 0;
        let dropped_suffix = if q.partition.baseline_missing_dev_count > 0
            || q.partition.baseline_missing_holdout_count > 0
        {
            format!(
                "; baseline missing Dev={}, Hold-Out={}",
                q.partition.baseline_missing_dev_count, q.partition.baseline_missing_holdout_count
            )
        } else {
            String::new()
        };
        let cohort_suffix = if has_v3_provenance {
            format!(
                " | Cohort: `{}` (Dev v1={}, v2-fresh={}, v3-fresh={}; Hold-Out v1={}, v2-fresh={}, v3-fresh={}{dropped_suffix})",
                q.partition.cohort_version,
                q.partition.v1_dev_count,
                q.partition.v2_fresh_dev_count,
                q.partition.v3_fresh_dev_count,
                q.partition.v1_holdout_count,
                q.partition.v2_fresh_holdout_count,
                q.partition.v3_fresh_holdout_count
            )
        } else if q.partition.v1_holdout_count > 0
            || q.partition.v2_fresh_holdout_count > 0
            || q.partition.cohort_version != "v1"
        {
            format!(
                " | Cohort: `{}` (Dev v1={}, v2-fresh={}; Hold-Out v1={}, v2-fresh={}{dropped_suffix})",
                q.partition.cohort_version,
                q.partition.v1_dev_count,
                q.partition.v2_fresh_dev_count,
                q.partition.v1_holdout_count,
                q.partition.v2_fresh_holdout_count
            )
        } else {
            String::new()
        };
        md.push_str(&format!(
            "- Sampled: **{}** | Qualified (`_rc == 0`): **{}** ({:.1}%) | Dev split: **{}** | Sealed Hold-Out: **{}**{}\n\n",
            q.total_sampled,
            q.qualified_count,
            if q.total_sampled > 0 {
                (q.qualified_count as f64) * 100.0 / (q.total_sampled as f64)
            } else {
                0.0
            },
            q.partition.dev_dois.len(),
            q.partition.effective_holdout_count(),
            cohort_suffix,
        ));
        md.push_str("| Category | Count |\n|---|---|\n");
        for (cat, cnt) in &q.taxonomy_counts {
            md.push_str(&format!("| `{cat}` | {cnt} |\n"));
        }
        md.push('\n');
    }

    if let Some(d) = &report.dev {
        let deposit_artifact_passes = d
            .outcomes
            .iter()
            .filter(|o| o.pass && o.deposit_files_compared > 0)
            .count();
        let harness_only_passes = d.passed.saturating_sub(deposit_artifact_passes);
        md.push_str("## Tier B — Dev Split Hardening (`threads = 1`)\n\n");
        md.push_str(&format!(
            "- Dev pass rate: **{}/{}** ({:.1}%) — deposit-output artifacts verified: **{}**, harness terminal-state/estimate CSV only: **{}**\n",
            d.passed,
            d.total_dev,
            d.pass_rate * 100.0,
            deposit_artifact_passes,
            harness_only_passes,
        ));
        md.push_str(&d.speedup.render_markdown());
        if d.speedup.count > 0 && d.speedup.timing_basis == TimingBasis::ProcessWall {
            md.push_str(&format!(
                "- **Not a paper-only figure:** whole process time includes Stata's start-up and its Java start. {} of {} passing papers have a paper-only time in both engines; `stata-se` captures taken before the timing markers existed have none. Re-capture them (`RUSTATA_REFRESH_STATA_CACHE=1 rustata-crater qualify`, or a new `--ref-cache`) for paper-only speedups.\n",
                d.speedup.papers_with_paper_time, d.passed,
            ));
        }
        md.push('\n');
        md.push_str(&render_paper_length_table(
            &d.speedup.by_paper_length,
            d.speedup.timing_basis,
        ));
        md.push('\n');
        if let Some(subset) = &d.speedup_paper_only_subset {
            md.push_str("Papers with a paper-only time in both engines:\n\n");
            md.push_str(&subset.render_markdown());
            md.push('\n');
            md.push_str(&render_paper_length_table(
                &subset.by_paper_length,
                subset.timing_basis,
            ));
            md.push('\n');
        }
        if !d.failure_clusters.is_empty() {
            md.push_str("| Root-Cause Cluster | Count | Sample DOIs |\n|---|---|---|\n");
            for c in d.failure_clusters.iter().take(15) {
                md.push_str(&format!(
                    "| `{}` | {} | {} |\n",
                    c.signature,
                    c.count,
                    c.sample_dois.join(", ")
                ));
            }
            md.push('\n');
        }
    }

    if let Some(h) = &report.blind_holdout {
        md.push_str("## Tier B — Blind Sealed Hold-Out Checkpoint (Firewall Redacted)\n\n");
        md.push_str(&format!(
            "- Checkpoint: `{}` | Evaluation count: `{}` | Firewall redacted: `{}`\n",
            h.checkpoint,
            h.evaluation_count.max(1),
            h.firewall_redacted
        ));
        md.push_str(&format!(
            "- **Blind Hold-Out Pass Rate:** **{}/{}** ({:.1}%)\n",
            h.passed,
            h.n_holdout,
            h.pass_rate * 100.0
        ));
        if let (Some(v1p), Some(v1n), Some(v2p), Some(v2n)) = (
            h.v1_passed,
            h.v1_n_holdout,
            h.v2_fresh_passed,
            h.v2_fresh_n_holdout,
        ) {
            if let (Some(v3p), Some(v3n)) = (h.v3_fresh_passed, h.v3_fresh_n_holdout) {
                md.push_str(&format!(
                    "- Sub-cohort Hold-Out pass rates: v1 **{v1p}/{v1n}**, v2-fresh **{v2p}/{v2n}**, v3-fresh **{v3p}/{v3n}**\n"
                ));
            } else {
                md.push_str(&format!(
                    "- Sub-cohort Hold-Out pass rates: v1 **{v1p}/{v1n}**, v2-fresh **{v2p}/{v2n}**\n"
                ));
            }
        }
        md.push_str(&h.speedup.render_markdown());
        md.push('\n');
    }

    md
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_SPLIT_SALT: &str = "test-synthetic-split-salt-v0";
    const OTHER_TEST_SPLIT_SALT: &str = "test-synthetic-split-salt-v1";

    fn write_salt_file(config_home: &Path, content: &[u8]) {
        let path = config_home.join(SPLIT_SALT_CONFIG_FILE);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    #[test]
    fn split_salt_resolution_prefers_flag_then_env_then_config_file() {
        let tmp = tempfile::tempdir().unwrap();
        let home_dir = tmp.path().join("home");
        let xdg_dir = tmp.path().join("xdg");
        write_salt_file(&home_dir.join(".config"), b"  test-synthetic-home \n");
        write_salt_file(&xdg_dir, b"test-synthetic-xdg\n");
        let env = Some(OsStr::new(OTHER_TEST_SPLIT_SALT));
        let home = Some(home_dir.as_os_str());
        let xdg = Some(xdg_dir.as_os_str());

        let resolve = resolve_split_salt_from;
        assert_eq!(
            resolve(Some(TEST_SPLIT_SALT), env, xdg, home).unwrap(),
            TEST_SPLIT_SALT
        );
        assert_eq!(
            resolve(None, env, xdg, home).unwrap(),
            OTHER_TEST_SPLIT_SALT
        );
        assert_eq!(
            resolve(None, None, xdg, home).unwrap(),
            "test-synthetic-xdg"
        );
        // An empty XDG_CONFIG_HOME counts as unset; the file content is trimmed.
        for no_xdg in [None, Some(OsStr::new(""))] {
            assert_eq!(
                resolve(None, None, no_xdg, home).unwrap(),
                "test-synthetic-home"
            );
        }
    }

    #[test]
    fn split_salt_resolution_fails_closed_without_falling_through() {
        let tmp = tempfile::tempdir().unwrap();
        let home_dir = tmp.path().join("home");
        write_salt_file(&home_dir.join(".config"), TEST_SPLIT_SALT.as_bytes());
        let env = Some(OsStr::new(TEST_SPLIT_SALT));
        let home = Some(home_dir.as_os_str());
        let resolve = resolve_split_salt_from;

        // A blank higher-priority source is an error even when every lower one is valid.
        for blank in ["", " \t\n"] {
            let err = resolve(Some(blank), env, None, home).unwrap_err();
            assert!(err.contains("--salt"), "{err}");
            let err = resolve(None, Some(OsStr::new(blank)), None, home).unwrap_err();
            assert!(err.contains(ENV_CRATER_SPLIT_SALT), "{err}");
        }

        // Nothing configured: the error names both ways to configure the salt. A set
        // XDG_CONFIG_HOME without the file does not fall back to HOME.
        let empty_dir = tmp.path().join("empty");
        std::fs::create_dir_all(&empty_dir).unwrap();
        let empty = Some(empty_dir.as_os_str());
        for (xdg, home) in [
            (None, empty),
            (empty, home),
            (None, None),
            (Some(OsStr::new("")), Some(OsStr::new(""))),
        ] {
            let err = resolve(None, None, xdg, home).unwrap_err();
            assert!(
                err.contains("no crater split salt is configured")
                    && err.contains(ENV_CRATER_SPLIT_SALT)
                    && err.contains("$HOME/.config/rustata/crater-split-salt"),
                "{err}"
            );
        }

        // Blank, multi-line and undecodable files are errors that never quote the content.
        for (content, expected) in [
            (&b" \n\n"[..], "is empty"),
            (
                &b"test-synthetic-a\ntest-synthetic-b\n"[..],
                "exactly one line",
            ),
            (&b"test-synthetic-\xff\n"[..], "failed to read"),
        ] {
            write_salt_file(&empty_dir, content);
            let err = resolve(None, None, empty, home).unwrap_err();
            assert!(err.contains(expected), "{err}");
            assert!(!err.contains("test-synthetic"), "{err}");
        }
    }

    #[test]
    fn baseline_salt_mismatch_error_withholds_both_salts() {
        let dois = ["10.1/a".to_string()];
        let v1 = LockedPartition::build(&dois, TEST_SPLIT_SALT);
        let err = LockedPartition::build_with_cohort(&dois, OTHER_TEST_SPLIT_SALT, "v2", Some(&v1))
            .unwrap_err();
        assert!(err.contains("salt mismatch"), "{err}");
        assert!(!err.contains("test-synthetic"), "{err}");
    }
}
