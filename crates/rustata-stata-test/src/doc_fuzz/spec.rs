//! Clean-room functional command specification loader and zero-prose validator.
//!
//! Loads Step 1 base Stata 19 specs from `RUSTATA_DOC_SPECS_DIR` (default
//! `$HOME/.cache/rustata-doc-specs/v1/commands/`) and checked-in bare-identifier
//! SSC specs from `crates/rustata-stata-test/doc_specs/ssc/`.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

/// Environment variable overriding the base Stata 19 doc-specs directory.
pub const ENV_DOC_SPECS_DIR: &str = "RUSTATA_DOC_SPECS_DIR";

/// Maximum spaces permitted in any string field of a clean-room spec JSON (strictly `< 5`).
pub const MAX_ALLOWED_SPACES: usize = 4;

/// Maximum byte length permitted in any string field of a clean-room spec JSON.
pub const MAX_ALLOWED_STRING_LEN: usize = 128;

const BUNDLED_SSC_SPECS: &[(&str, &str)] = &[
    (
        "binscatter.json",
        include_str!("../../doc_specs/ssc/binscatter.json"),
    ),
    (
        "ivreg2.json",
        include_str!("../../doc_specs/ssc/ivreg2.json"),
    ),
    (
        "ivreghdfe.json",
        include_str!("../../doc_specs/ssc/ivreghdfe.json"),
    ),
    (
        "ppmlhdfe.json",
        include_str!("../../doc_specs/ssc/ppmlhdfe.json"),
    ),
    (
        "reghdfe.json",
        include_str!("../../doc_specs/ssc/reghdfe.json"),
    ),
];

const PROSE_MARKERS: &[&str] = &[
    "copyright",
    "statacorp",
    "stata press",
    "all rights reserved",
    "specifies that",
    "for example,",
    "this command",
    "note that",
    "see [",
];

#[derive(Debug, Error)]
pub enum SpecError {
    #[error("I/O error reading spec {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("JSON parse error in spec {origin}: {source}")]
    Json {
        origin: String,
        #[source]
        source: serde_json::Error,
    },

    #[error("clean-room zero-prose violation in {origin} at {json_path}: {reason}")]
    ProseViolation {
        origin: String,
        json_path: String,
        reason: String,
    },

    #[error("malformed spec {origin}: {reason}")]
    Malformed { origin: String, reason: String },

    #[error("unknown suite or command selector {0:?}")]
    UnknownSelector(String),

    #[error("spec directory not found: {0}")]
    MissingDir(PathBuf),
}

/// Exact schema for Step 1 base Stata 19 and bare SSC command functional specs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommandSpec {
    pub schema_version: String,
    pub command: String,
    pub safe_name: String,
    pub manual: String,
    pub toc_title: String,
    #[serde(default)]
    pub page_range: Vec<u32>,
    pub min_abbrev: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub syntax_flags: SyntaxFlags,
    #[serde(default)]
    pub subcommands: Vec<SubcommandSpec>,
    #[serde(default)]
    pub options: Vec<OptionSpec>,
    #[serde(default)]
    pub option_groups_referenced: Vec<String>,
    pub stored_results: StoredResultsSpec,
    #[serde(default)]
    pub postestimation_commands: Vec<String>,
    #[serde(default)]
    pub boundary_tags: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyntaxFlags {
    pub allows_by: bool,
    pub allows_if: bool,
    pub allows_in: bool,
    #[serde(default)]
    pub allowed_weights: Vec<String>,
    pub allows_factor_vars: bool,
    pub allows_ts_ops: bool,
    #[serde(default)]
    pub allowed_prefixes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubcommandSpec {
    pub name: String,
    pub min_abbrev: String,
    #[serde(default)]
    pub role: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArgKind {
    Flag,
    Num,
    Numlist,
    String,
    Varname,
    Varlist,
    Exp,
    Filename,
    Subopts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OptionSpec {
    pub name: String,
    pub min_abbrev: String,
    pub arg_kind: ArgKind,
    pub group: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub arg_optional: bool,
    #[serde(default)]
    pub keywords: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ResultClass {
    E,
    R,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AdditionalResults {
    #[serde(default)]
    pub scalars: Vec<String>,
    #[serde(default)]
    pub macros: Vec<String>,
    #[serde(default)]
    pub matrices: Vec<String>,
    #[serde(default)]
    pub functions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoredResultsSpec {
    pub result_class: ResultClass,
    #[serde(default)]
    pub scalars: Vec<String>,
    #[serde(default)]
    pub macros: Vec<String>,
    #[serde(default)]
    pub matrices: Vec<String>,
    #[serde(default)]
    pub functions: Vec<String>,
    #[serde(default)]
    pub additional_r: Option<AdditionalResults>,
    #[serde(default)]
    pub additional_e: Option<AdditionalResults>,
    #[serde(default)]
    pub delegated_from: Option<String>,
}

impl CommandSpec {
    /// Look up an option by exact name (case-insensitive).
    #[must_use]
    pub fn find_option(&self, name: &str) -> Option<&OptionSpec> {
        self.options
            .iter()
            .find(|o| o.name.eq_ignore_ascii_case(name))
    }

    /// True if `weight` (e.g. `"fw"`, `"aw"`, `"pw"`, `"iw"`) is allowed by this spec.
    #[must_use]
    pub fn allows_weight(&self, weight: &str) -> bool {
        self.syntax_flags
            .allowed_weights
            .iter()
            .any(|w| w.eq_ignore_ascii_case(weight))
    }

    /// True if this spec defines an `e(sample)` function.
    #[must_use]
    pub fn has_e_sample(&self) -> bool {
        (self.stored_results.result_class == ResultClass::E
            && self.stored_results.functions.iter().any(|f| f == "sample"))
            || self
                .stored_results
                .additional_e
                .as_ref()
                .is_some_and(|ae| ae.functions.iter().any(|f| f == "sample"))
    }
}

/// Origin of a loaded spec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpecSource {
    BaseCache(PathBuf),
    SscFile(PathBuf),
    SscBundled(&'static str),
}

impl fmt::Display for SpecSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BaseCache(p) | Self::SscFile(p) => write!(f, "{}", p.display()),
            Self::SscBundled(name) => write!(f, "bundled:ssc/{name}"),
        }
    }
}

/// Named Tier-2 fuzz suites.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Suite {
    Iv,
    Ols,
    Survival,
    Mle,
    Data,
    Smooth,
    Wave3,
    All,
}

impl Suite {
    /// The 7 concrete domain suites (excluding `All`).
    pub const CONCRETE: [Self; 7] = [
        Self::Iv,
        Self::Ols,
        Self::Survival,
        Self::Mle,
        Self::Data,
        Self::Smooth,
        Self::Wave3,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Iv => "iv",
            Self::Ols => "ols",
            Self::Survival => "survival",
            Self::Mle => "mle",
            Self::Data => "data",
            Self::Smooth => "smooth",
            Self::Wave3 => "wave3",
            Self::All => "all",
        }
    }

    /// Canonical `safe_name` members of this suite.
    #[must_use]
    pub fn command_safe_names(self) -> Vec<&'static str> {
        match self {
            Self::Iv => vec!["ivreg2", "ivreghdfe"],
            Self::Ols => vec![
                "regress", "areg", "reghdfe", "margins", "predict", "testparm", "suest",
            ],
            Self::Survival => vec!["stset", "stcox"],
            Self::Mle => vec![
                "logit",
                "probit",
                "poisson",
                "ppmlhdfe",
                "mlogit",
                "ivregress",
                "newey",
            ],
            Self::Data => vec![
                "merge",
                "reshape",
                "import_delimited",
                "collapse",
                "use",
                "egen",
                "by",
            ],
            Self::Smooth => vec![
                "lowess",
                "lpoly",
                "kdensity",
                "twoway_lfit",
                "twoway_lfitci",
                "binscatter",
            ],
            Self::Wave3 => vec![
                "rolling",
                "alpha",
                "factor",
                "rotate",
                "ml",
                "shell",
                "twoway_area",
                "spshape2dta",
            ],
            Self::All => {
                let mut all = Vec::new();
                for suite in Self::CONCRETE {
                    all.extend(suite.command_safe_names());
                }
                all
            }
        }
    }
}

impl fmt::Display for Suite {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// CLI / API target selector: either a named suite or an individual `cmd:<name>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SuiteSelector {
    Suite(Suite),
    Command(String),
}

impl SuiteSelector {
    pub fn parse(raw: &str) -> Result<Self, SpecError> {
        let trimmed = raw.trim();
        if let Some(cmd) = trimmed
            .strip_prefix("cmd:")
            .or_else(|| trimmed.strip_prefix("CMD:"))
        {
            let cmd = cmd.trim();
            if cmd.is_empty() {
                return Err(SpecError::UnknownSelector(raw.to_string()));
            }
            return Ok(Self::Command(cmd.to_string()));
        }
        match trimmed.to_ascii_lowercase().as_str() {
            "iv" => Ok(Self::Suite(Suite::Iv)),
            "ols" => Ok(Self::Suite(Suite::Ols)),
            "survival" => Ok(Self::Suite(Suite::Survival)),
            "mle" => Ok(Self::Suite(Suite::Mle)),
            "data" => Ok(Self::Suite(Suite::Data)),
            "smooth" => Ok(Self::Suite(Suite::Smooth)),
            "wave3" => Ok(Self::Suite(Suite::Wave3)),
            "all" => Ok(Self::Suite(Suite::All)),
            _ => Err(SpecError::UnknownSelector(raw.to_string())),
        }
    }

    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Suite(s) => s.as_str().to_string(),
            Self::Command(c) => format!("cmd:{c}"),
        }
    }
}

/// Loaded catalog of clean-room validated Stata 19 + SSC command specs.
#[derive(Debug, Clone, Default)]
pub struct SpecCatalog {
    specs: BTreeMap<String, CommandSpec>,
    base_dir: Option<PathBuf>,
}

impl SpecCatalog {
    /// Resolve the default base Step 1 specs directory:
    /// `RUSTATA_DOC_SPECS_DIR` (if set) else `$HOME/.cache/rustata-doc-specs/v1/commands`.
    #[must_use]
    pub fn default_base_specs_dir() -> Option<PathBuf> {
        if let Ok(raw) = env::var(ENV_DOC_SPECS_DIR) {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                let p = PathBuf::from(trimmed);
                let sub = p.join("commands");
                return Some(if sub.is_dir() { sub } else { p });
            }
        }
        env::var_os("HOME").map(|home| {
            PathBuf::from(home)
                .join(".cache")
                .join("rustata-doc-specs")
                .join("v1")
                .join("commands")
        })
    }

    /// Resolve the checked-in SSC spec directory inside the workspace when available.
    #[must_use]
    pub fn default_ssc_specs_dir() -> Option<PathBuf> {
        let from_manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("doc_specs")
            .join("ssc");
        if from_manifest.is_dir() {
            return Some(from_manifest);
        }
        let from_ws = crate::bundles::workspace_root()
            .join("crates")
            .join("rustata-stata-test")
            .join("doc_specs")
            .join("ssc");
        if from_ws.is_dir() {
            return Some(from_ws);
        }
        None
    }

    /// Load all available base Stata 19 specs (if present on host) plus all checked-in SSC specs.
    /// Fails closed if any discovered spec violates clean-room zero-prose rules or schema rules.
    pub fn load_default() -> Result<Self, SpecError> {
        let base_dir = Self::default_base_specs_dir();
        let ssc_dir = Self::default_ssc_specs_dir();
        Self::load(base_dir.as_deref(), ssc_dir.as_deref(), false)
    }

    /// Load specs from explicit directories. When `require_base_dir` is `true`, a missing
    /// `base_dir` fails closed instead of loading SSC specs only.
    pub fn load(
        base_dir: Option<&Path>,
        ssc_dir: Option<&Path>,
        require_base_dir: bool,
    ) -> Result<Self, SpecError> {
        let mut catalog = Self::default();
        if let Some(dir) = base_dir {
            let resolved = {
                let sub = dir.join("commands");
                if sub.is_dir() { sub } else { dir.to_path_buf() }
            };
            if resolved.is_dir() {
                catalog.base_dir = Some(resolved.clone());
                catalog.load_dir(&resolved, false)?;
            } else if require_base_dir {
                return Err(SpecError::MissingDir(resolved));
            }
        } else if require_base_dir {
            return Err(SpecError::MissingDir(PathBuf::from("<unset>")));
        }

        if let Some(dir) = ssc_dir
            && dir.is_dir()
        {
            catalog.load_dir(dir, true)?;
        } else {
            catalog.load_bundled_ssc()?;
        }
        Ok(catalog)
    }

    /// Load ONLY the checked-in SSC specs from `dir` (for offline unit/contract tests).
    pub fn load_ssc_dir(dir: &Path) -> Result<Self, SpecError> {
        if !dir.is_dir() {
            return Err(SpecError::MissingDir(dir.to_path_buf()));
        }
        let mut catalog = Self::default();
        catalog.load_dir(dir, true)?;
        Ok(catalog)
    }

    fn load_dir(&mut self, dir: &Path, is_ssc: bool) -> Result<(), SpecError> {
        let mut paths: Vec<PathBuf> = Vec::new();
        for entry in fs::read_dir(dir).map_err(|source| SpecError::Io {
            path: dir.to_path_buf(),
            source,
        })? {
            let entry = entry.map_err(|source| SpecError::Io {
                path: dir.to_path_buf(),
                source,
            })?;
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json") {
                paths.push(path);
            }
        }
        paths.sort();
        for path in paths {
            let raw = fs::read_to_string(&path).map_err(|source| SpecError::Io {
                path: path.clone(),
                source,
            })?;
            let source = if is_ssc {
                SpecSource::SscFile(path)
            } else {
                SpecSource::BaseCache(path)
            };
            let spec = parse_and_validate_spec(&raw, &source.to_string())?;
            self.specs.insert(spec.safe_name.clone(), spec);
        }
        Ok(())
    }

    fn load_bundled_ssc(&mut self) -> Result<(), SpecError> {
        for &(name, raw) in BUNDLED_SSC_SPECS {
            let source = SpecSource::SscBundled(name);
            let spec = parse_and_validate_spec(raw, &source.to_string())?;
            self.specs.insert(spec.safe_name.clone(), spec);
        }
        Ok(())
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.specs.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.specs.is_empty()
    }

    #[must_use]
    pub fn base_dir(&self) -> Option<&Path> {
        self.base_dir.as_deref()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &CommandSpec)> {
        self.specs.iter()
    }

    /// Resolve a command by `safe_name`, `command`, `min_abbrev`, or `aliases`.
    #[must_use]
    pub fn get(&self, query: &str) -> Option<&CommandSpec> {
        let q = query.trim().to_ascii_lowercase();
        let q_under = q.replace(' ', "_");
        if let Some(spec) = self.specs.get(&q_under) {
            return Some(spec);
        }
        self.specs.values().find(|s| {
            s.safe_name.eq_ignore_ascii_case(&q)
                || s.safe_name.eq_ignore_ascii_case(&q_under)
                || s.command.eq_ignore_ascii_case(&q)
                || s.min_abbrev.eq_ignore_ascii_case(&q)
                || s.aliases.iter().any(|a| a.eq_ignore_ascii_case(&q))
        })
    }

    /// Resolve a [`SuiteSelector`] into the concrete ordered list of loaded [`CommandSpec`]s.
    pub fn select(&self, selector: &SuiteSelector) -> Result<Vec<&CommandSpec>, SpecError> {
        match selector {
            SuiteSelector::Suite(suite) => {
                let mut out = Vec::new();
                let mut seen = BTreeSet::new();
                for name in suite.command_safe_names() {
                    if let Some(spec) = self.get(name)
                        && seen.insert(spec.safe_name.clone())
                    {
                        out.push(spec);
                    }
                }
                if out.is_empty() {
                    return Err(SpecError::UnknownSelector(format!(
                        "suite {suite} resolved to 0 specs (base_dir={:?})",
                        self.base_dir
                    )));
                }
                Ok(out)
            }
            SuiteSelector::Command(name) => self
                .get(name)
                .map(|s| vec![s])
                .ok_or_else(|| SpecError::UnknownSelector(format!("cmd:{name}"))),
        }
    }
}

/// Parse a raw JSON string into a [`CommandSpec`] and enforce clean-room zero-prose & schema rules.
pub fn parse_and_validate_spec(raw: &str, origin: &str) -> Result<CommandSpec, SpecError> {
    let value: Value = serde_json::from_str(raw).map_err(|source| SpecError::Json {
        origin: origin.to_string(),
        source,
    })?;
    validate_json_zero_prose(&value, origin, "$")?;
    let spec: CommandSpec = serde_json::from_value(value).map_err(|source| SpecError::Json {
        origin: origin.to_string(),
        source,
    })?;
    validate_spec_structure(&spec, origin)?;
    Ok(spec)
}

/// Clean-room zero-prose validator: recursively verifies every string in a spec JSON is a bare
/// functional identifier / terse tag (`<= 4` spaces, no newlines, no prose sentences/copyrights).
pub fn validate_json_zero_prose(
    value: &Value,
    origin: &str,
    json_path: &str,
) -> Result<(), SpecError> {
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                validate_identifier_string(k, origin, json_path)?;
                let child_path = format!("{json_path}.{k}");
                validate_json_zero_prose(v, origin, &child_path)?;
            }
        }
        Value::Array(items) => {
            for (idx, item) in items.iter().enumerate() {
                let child_path = format!("{json_path}[{idx}]");
                validate_json_zero_prose(item, origin, &child_path)?;
            }
        }
        Value::String(text) => {
            validate_identifier_string(text, origin, json_path)?;
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
    Ok(())
}

fn validate_identifier_string(text: &str, origin: &str, json_path: &str) -> Result<(), SpecError> {
    if text.len() > MAX_ALLOWED_STRING_LEN {
        return Err(SpecError::ProseViolation {
            origin: origin.to_string(),
            json_path: json_path.to_string(),
            reason: format!(
                "string length {} exceeds max {} bytes",
                text.len(),
                MAX_ALLOWED_STRING_LEN
            ),
        });
    }
    if text.chars().any(|c| matches!(c, '\n' | '\r' | '\t')) {
        return Err(SpecError::ProseViolation {
            origin: origin.to_string(),
            json_path: json_path.to_string(),
            reason: "control whitespace (newline/tab) forbidden in bare functional spec"
                .to_string(),
        });
    }
    let space_count = text.matches(' ').count();
    if space_count > MAX_ALLOWED_SPACES {
        return Err(SpecError::ProseViolation {
            origin: origin.to_string(),
            json_path: json_path.to_string(),
            reason: format!(
                "string {text:?} contains {space_count} spaces (max {MAX_ALLOWED_SPACES}; prose forbidden)"
            ),
        });
    }
    let lower = text.to_ascii_lowercase();
    for marker in PROSE_MARKERS {
        if lower.contains(marker) {
            return Err(SpecError::ProseViolation {
                origin: origin.to_string(),
                json_path: json_path.to_string(),
                reason: format!("string {text:?} matches forbidden prose marker {marker:?}"),
            });
        }
    }
    // Reject sentence punctuation followed by whitespace + prose word (e.g., "Fits a model. See").
    let bytes = text.as_bytes();
    for i in 0..bytes.len().saturating_sub(2) {
        if matches!(bytes[i], b'.' | b';' | b'?' | b'!')
            && bytes[i + 1] == b' '
            && bytes[i + 2].is_ascii_alphabetic()
        {
            return Err(SpecError::ProseViolation {
                origin: origin.to_string(),
                json_path: json_path.to_string(),
                reason: format!("string {text:?} looks like multi-clause prose"),
            });
        }
    }
    Ok(())
}

fn validate_spec_structure(spec: &CommandSpec, origin: &str) -> Result<(), SpecError> {
    let fail = |reason: String| SpecError::Malformed {
        origin: origin.to_string(),
        reason,
    };
    if spec.schema_version != "1.0" {
        return Err(fail(format!(
            "unsupported schema_version {:?} (expected \"1.0\")",
            spec.schema_version
        )));
    }
    if spec.command.trim().is_empty()
        || spec.safe_name.trim().is_empty()
        || spec.min_abbrev.trim().is_empty()
        || spec.manual.trim().is_empty()
    {
        return Err(fail(
            "command, safe_name, min_abbrev, and manual must be non-empty".to_string(),
        ));
    }
    if !spec
        .safe_name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(fail(format!(
            "safe_name {:?} must be ASCII alphanumeric/underscore",
            spec.safe_name
        )));
    }
    if !abbrev_matches_phrase(&spec.command, &spec.min_abbrev) {
        return Err(fail(format!(
            "command min_abbrev {:?} is not a word-prefix of command {:?}",
            spec.min_abbrev, spec.command
        )));
    }
    for w in &spec.syntax_flags.allowed_weights {
        if !matches!(w.as_str(), "fw" | "aw" | "pw" | "iw") {
            return Err(fail(format!("invalid allowed_weights entry {w:?}")));
        }
    }
    for opt in &spec.options {
        if opt.name.trim().is_empty() || opt.min_abbrev.trim().is_empty() {
            return Err(fail("option name and min_abbrev must be non-empty".into()));
        }
        if !opt
            .name
            .to_ascii_lowercase()
            .starts_with(&opt.min_abbrev.to_ascii_lowercase())
        {
            return Err(fail(format!(
                "option min_abbrev {:?} is not a prefix of option name {:?}",
                opt.min_abbrev, opt.name
            )));
        }
    }
    for sub in &spec.subcommands {
        if sub.name.trim().is_empty() || sub.min_abbrev.trim().is_empty() {
            return Err(fail(
                "subcommand name and min_abbrev must be non-empty".into(),
            ));
        }
    }
    Ok(())
}

fn abbrev_matches_phrase(full: &str, abbrev: &str) -> bool {
    let full_words: Vec<&str> = full.split_whitespace().collect();
    let abbrev_words: Vec<&str> = abbrev.split_whitespace().collect();
    if full_words.len() != abbrev_words.len() || full_words.is_empty() {
        return false;
    }
    full_words.iter().zip(abbrev_words.iter()).all(|(f, a)| {
        let fl = f.to_ascii_lowercase();
        let al = a.to_ascii_lowercase();
        fl.starts_with(&al)
    })
}
