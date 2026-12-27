use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use rustata_kernel::ExecutionTraceEntry;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

pub const DEFAULT_OBSERVATION_MARKER: &str = "* @OBSERVE";
pub const DEFAULT_ABS_TOL: f64 = 1e-8;
pub const DEFAULT_REL_TOL: f64 = 1e-7;
pub const DEFAULT_TIMEOUT_SECS: u64 = 30;

/// All 27 Stata numeric missing value tags ordered as `. < .a < .b < ... < .z`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MissingTag {
    Dot,
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
}

impl MissingTag {
    pub const ALL: [Self; 27] = [
        Self::Dot,
        Self::A,
        Self::B,
        Self::C,
        Self::D,
        Self::E,
        Self::F,
        Self::G,
        Self::H,
        Self::I,
        Self::J,
        Self::K,
        Self::L,
        Self::M,
        Self::N,
        Self::O,
        Self::P,
        Self::Q,
        Self::R,
        Self::S,
        Self::T,
        Self::U,
        Self::V,
        Self::W,
        Self::X,
        Self::Y,
        Self::Z,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Dot => ".",
            Self::A => ".a",
            Self::B => ".b",
            Self::C => ".c",
            Self::D => ".d",
            Self::E => ".e",
            Self::F => ".f",
            Self::G => ".g",
            Self::H => ".h",
            Self::I => ".i",
            Self::J => ".j",
            Self::K => ".k",
            Self::L => ".l",
            Self::M => ".m",
            Self::N => ".n",
            Self::O => ".o",
            Self::P => ".p",
            Self::Q => ".q",
            Self::R => ".r",
            Self::S => ".s",
            Self::T => ".t",
            Self::U => ".u",
            Self::V => ".v",
            Self::W => ".w",
            Self::X => ".x",
            Self::Y => ".y",
            Self::Z => ".z",
        }
    }

    #[must_use]
    pub fn parse_tag(tag: &str) -> Option<Self> {
        match tag {
            "." => Some(Self::Dot),
            ".a" => Some(Self::A),
            ".b" => Some(Self::B),
            ".c" => Some(Self::C),
            ".d" => Some(Self::D),
            ".e" => Some(Self::E),
            ".f" => Some(Self::F),
            ".g" => Some(Self::G),
            ".h" => Some(Self::H),
            ".i" => Some(Self::I),
            ".j" => Some(Self::J),
            ".k" => Some(Self::K),
            ".l" => Some(Self::L),
            ".m" => Some(Self::M),
            ".n" => Some(Self::N),
            ".o" => Some(Self::O),
            ".p" => Some(Self::P),
            ".q" => Some(Self::Q),
            ".r" => Some(Self::R),
            ".s" => Some(Self::S),
            ".t" => Some(Self::T),
            ".u" => Some(Self::U),
            ".v" => Some(Self::V),
            ".w" => Some(Self::W),
            ".x" => Some(Self::X),
            ".y" => Some(Self::Y),
            ".z" => Some(Self::Z),
            _ => None,
        }
    }

    #[must_use]
    pub const fn from_offset(offset: u8) -> Option<Self> {
        match offset {
            0 => Some(Self::Dot),
            1 => Some(Self::A),
            2 => Some(Self::B),
            3 => Some(Self::C),
            4 => Some(Self::D),
            5 => Some(Self::E),
            6 => Some(Self::F),
            7 => Some(Self::G),
            8 => Some(Self::H),
            9 => Some(Self::I),
            10 => Some(Self::J),
            11 => Some(Self::K),
            12 => Some(Self::L),
            13 => Some(Self::M),
            14 => Some(Self::N),
            15 => Some(Self::O),
            16 => Some(Self::P),
            17 => Some(Self::Q),
            18 => Some(Self::R),
            19 => Some(Self::S),
            20 => Some(Self::T),
            21 => Some(Self::U),
            22 => Some(Self::V),
            23 => Some(Self::W),
            24 => Some(Self::X),
            25 => Some(Self::Y),
            26 => Some(Self::Z),
            _ => None,
        }
    }
}

impl fmt::Display for MissingTag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for MissingTag {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for MissingTag {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse_tag(&s)
            .ok_or_else(|| serde::de::Error::custom(format!("invalid Stata missing tag: {s:?}")))
    }
}

/// Numeric value in a matrix cell or dataset numeric column.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum NumericCell {
    Finite(f64),
    Missing(MissingTag),
}

impl fmt::Display for NumericCell {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Finite(v) => write!(f, "{v}"),
            Self::Missing(tag) => write!(f, "{tag}"),
        }
    }
}

/// Captured scalar or macro return value.
///
/// Keys in `CapturedObservation.scalars` are namespace-qualified so `r()`, `e()`, `s()`,
/// and user `scalar()` namespaces never collide (for example `"r(N)"` vs `"e(N)"`).
/// Absence is represented by the key being omitted from the map; a present Stata missing
/// value is represented by `ScalarValue::Missing(MissingTag)`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ScalarValue {
    Float(f64),
    Missing(MissingTag),
    String(String),
}

impl fmt::Display for ScalarValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Float(v) => write!(f, "{v}"),
            Self::Missing(tag) => write!(f, "{tag}"),
            Self::String(s) => write!(f, "{s:?}"),
        }
    }
}

/// Helper constructors for namespace-qualified scalar keys.
pub mod scalar_key {
    #[must_use]
    pub fn r(name: &str) -> String {
        format!("r({name})")
    }

    #[must_use]
    pub fn e(name: &str) -> String {
        format!("e({name})")
    }

    #[must_use]
    pub fn s(name: &str) -> String {
        format!("s({name})")
    }

    #[must_use]
    pub fn scalar(name: &str) -> String {
        format!("scalar({name})")
    }

    #[must_use]
    pub fn is_qualified(key: &str) -> bool {
        (key.starts_with("r(")
            || key.starts_with("e(")
            || key.starts_with("s(")
            || key.starts_with("scalar("))
            && key.ends_with(')')
            && key.find('(').is_some_and(|idx| idx + 1 < key.len() - 1)
    }
}

/// Matrix with ordered `(equation, term)` stripes on both axes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StripedMatrix {
    pub rows: usize,
    pub cols: usize,
    pub row_stripes: Vec<(String, String)>,
    pub col_stripes: Vec<(String, String)>,
    /// Row-major matrix entries (`rows * cols`).
    pub values: Vec<NumericCell>,
}

impl StripedMatrix {
    #[must_use]
    pub fn new(
        rows: usize,
        cols: usize,
        row_stripes: Vec<(String, String)>,
        col_stripes: Vec<(String, String)>,
        values: Vec<NumericCell>,
    ) -> Self {
        Self {
            rows,
            cols,
            row_stripes,
            col_stripes,
            values,
        }
    }

    pub fn validate_shape(&self) -> Result<(), String> {
        if self.row_stripes.len() != self.rows {
            return Err(format!(
                "row_stripes len {} != rows {}",
                self.row_stripes.len(),
                self.rows
            ));
        }
        if self.col_stripes.len() != self.cols {
            return Err(format!(
                "col_stripes len {} != cols {}",
                self.col_stripes.len(),
                self.cols
            ));
        }
        let expected_cells = self.rows.saturating_mul(self.cols);
        if self.values.len() != expected_cells {
            return Err(format!(
                "values len {} != rows * cols ({})",
                self.values.len(),
                expected_cells
            ));
        }
        Ok(())
    }
}

/// Stata storage types for dataset variables.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "width", rename_all = "snake_case")]
pub enum StataStorageType {
    Byte,
    Int,
    Long,
    Float,
    Double,
    Str(u16),
    StrL,
}

impl StataStorageType {
    #[must_use]
    pub const fn is_integer(self) -> bool {
        matches!(self, Self::Byte | Self::Int | Self::Long)
    }

    #[must_use]
    pub const fn is_numeric(self) -> bool {
        matches!(
            self,
            Self::Byte | Self::Int | Self::Long | Self::Float | Self::Double
        )
    }
}

impl fmt::Display for StataStorageType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Byte => f.write_str("byte"),
            Self::Int => f.write_str("int"),
            Self::Long => f.write_str("long"),
            Self::Float => f.write_str("float"),
            Self::Double => f.write_str("double"),
            Self::Str(n) => write!(f, "str{n}"),
            Self::StrL => f.write_str("strL"),
        }
    }
}

/// Individual cell value inside a `VariableSnapshot`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum CellValue {
    Numeric(NumericCell),
    Str(String),
    /// Fixed-width `str#` cell containing non-UTF-8 raw bytes (e.g. Stata byte truncation
    /// of a multibyte UTF-8 sequence in `str1`).
    StrBytes(Vec<u8>),
    StrLText(String),
    StrLBinary(Vec<u8>),
}

/// Column snapshot preserving Stata metadata and per-observation values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VariableSnapshot {
    pub name: String,
    pub storage_type: StataStorageType,
    pub label: Option<String>,
    pub display_format: String,
    pub value_label_name: Option<String>,
    pub values: Vec<CellValue>,
}

/// Full Stata dataset snapshot including labels, formats, value labels, sort order, and characteristics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatasetSnapshot {
    pub dataset_label: Option<String>,
    pub n_obs: usize,
    pub variables: Vec<VariableSnapshot>,
    pub value_labels: BTreeMap<String, BTreeMap<i32, String>>,
    /// Characteristics keyed by `(target, name)` where `target` is `"_dta"` or a variable name
    /// (for example `("_dta", "_TSpanel")`, `("_dta", "_TStvar")`, notes, etc.).
    #[serde(with = "characteristics_serde")]
    pub characteristics: BTreeMap<(String, String), String>,
    /// Declared dataset sort keys (`: sortedby` / DTA `sort_order`).
    #[serde(default)]
    pub sort_keys: Vec<String>,
    /// Optional sort-key variable names whose tied groups may appear in any order
    /// (for unstable `sort` tests without `stable` or unique keys).
    #[serde(default)]
    pub unordered_tie_keys: Option<Vec<String>>,
}

mod characteristics_serde {
    use std::collections::BTreeMap;

    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    #[derive(Serialize, Deserialize)]
    struct CharacteristicEntry {
        target: String,
        name: String,
        value: String,
    }

    pub fn serialize<S: Serializer>(
        map: &BTreeMap<(String, String), String>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let entries: Vec<CharacteristicEntry> = map
            .iter()
            .map(|((target, name), value)| CharacteristicEntry {
                target: target.clone(),
                name: name.clone(),
                value: value.clone(),
            })
            .collect();
        entries.serialize(serializer)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<BTreeMap<(String, String), String>, D::Error> {
        let entries = Vec::<CharacteristicEntry>::deserialize(deserializer)?;
        let mut map = BTreeMap::new();
        for entry in entries {
            let key = (entry.target, entry.name);
            if map.insert(key.clone(), entry.value).is_some() {
                return Err(serde::de::Error::custom(format!(
                    "duplicate characteristic entry for ({:?}, {:?})",
                    key.0, key.1
                )));
            }
        }
        Ok(map)
    }
}

/// Captured engine observables at a `DiffCase`'s explicit observation point.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CapturedObservation {
    pub observed_rc: i32,
    pub scalars: BTreeMap<String, ScalarValue>,
    pub matrices: BTreeMap<String, StripedMatrix>,
    pub sample: Option<Vec<bool>>,
    pub dataset: Option<DatasetSnapshot>,
    pub stdout: String,
    #[serde(default)]
    pub output_files: BTreeMap<String, Vec<u8>>,
    pub completed: bool,
}

impl CapturedObservation {
    #[must_use]
    pub fn empty_completed(observed_rc: i32) -> Self {
        Self {
            observed_rc,
            scalars: BTreeMap::new(),
            matrices: BTreeMap::new(),
            sample: None,
            dataset: None,
            stdout: String::new(),
            output_files: BTreeMap::new(),
            completed: true,
        }
    }
}

/// Declaration of a single differential test case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiffCase {
    pub case_id: String,
    pub do_script: String,
    pub observation_marker: String,
    pub expected_rc: i32,
    pub required_scalars: Vec<String>,
    pub required_matrices: Vec<String>,
    pub require_sample: bool,
    pub compare_dataset: bool,
    pub compare_stdout: bool,
    pub required_addons: Vec<String>,
    pub abs_tol: f64,
    pub rel_tol: f64,
    #[serde(default)]
    pub unordered_tie_keys: Option<Vec<String>>,
    #[serde(default)]
    pub input_files: BTreeMap<String, Vec<u8>>,
    #[serde(default)]
    pub capture_output_files: Vec<String>,
    #[serde(default = "default_timeout_secs")]
    pub timeout_secs: u64,
    /// Multi-checkpoint workflow mode: `0..=N` standalone markers split the script into `N`
    /// checkpoint segments plus an EOF suffix that is ALSO executed (legacy mode requires exactly
    /// one marker and ignores every line after it).
    #[serde(default)]
    pub multi_checkpoint: bool,
    /// Require both engines to run the whole script (including the EOF suffix) to completion.
    #[serde(default)]
    pub require_eof_completion: bool,
    /// Expected `_rc` that ends the run (`0` for a clean end-of-file).
    #[serde(default)]
    pub expected_eof_rc: Option<i32>,
    /// Per-checkpoint expected `_rc` (index `k` = checkpoint `k`); checkpoints beyond the list
    /// fall back to `expected_rc`.
    #[serde(default)]
    pub checkpoint_expected_rcs: Vec<i32>,
    /// Executable `.ado`/`.mata`/`.class` fixtures admitted to the clean room, keyed by relative
    /// path and pinned by SHA-256 plus provenance (never StataCorp-authored sources).
    #[serde(default)]
    pub pinned_sources: BTreeMap<String, PinnedSource>,
    /// Decoded comparators for captured output files (default: exact bytes).
    #[serde(default)]
    pub output_decoders: BTreeMap<String, OutputDecoder>,
    /// Inputs staged from host paths (large replication-bundle files that must not be inlined).
    #[serde(default)]
    pub host_input_files: BTreeMap<String, PathBuf>,
    /// Stata dependency packages (SSC) the `stata-se` reference may load. Only the files that
    /// host `~/ado/plus/stata.trk` lists for these packages (plus their declared transitive
    /// dependencies and every `required_addons` entry) are staged read-only into the private
    /// reference `PLUS` directory; the rest of the host `~/ado` tree is masked. Rustata never
    /// sees reference SSC packages.
    #[serde(default)]
    pub reference_ssc_packages: Vec<String>,
    /// Observables captured when present: both engines must agree on presence, and values are
    /// compared when both captured them (never required).
    #[serde(default)]
    pub optional_scalars: Vec<String>,
    #[serde(default)]
    pub optional_matrices: Vec<String>,
    /// Observables that must be ABSENT in both engines (e.g. no `e(b)` after `estpost`).
    #[serde(default)]
    pub absent_scalars: Vec<String>,
    #[serde(default)]
    pub absent_matrices: Vec<String>,
    /// Per-output `(abs, rel)` tolerances (outputs without an entry use the case tolerances).
    #[serde(default)]
    pub output_tolerances: BTreeMap<String, (f64, f64)>,
    /// Replication-corpus workflow case: its observables embed third-party bundle payloads and
    /// may never be recorded into a tracked golden store.
    #[serde(default)]
    pub corpus_workflow: bool,
    /// Nested `do` / `run` / `include` targets that are deliberately NOT staged (to compare the
    /// `r(601)` "file not found" path). Every other undeclared nested-script target is rejected
    /// by the clean-room guard; an opted-in name must not match a staged input or be the target
    /// of a file-writing command (see `clean_room::validate_case`).
    #[serde(default)]
    pub allowed_missing_scripts: Vec<String>,
    /// Harness sentinel `_rc` (never a command error): a checkpoint whose expected `_rc` equals
    /// this value was reached by a deliberate harness abort (e.g. a declared-estimate probe hook
    /// `exit`ing once it has captured its observables), so its required scalars / matrices /
    /// `e(sample)` / dataset are enforced exactly as at a clean `_rc 0` checkpoint. Any OTHER
    /// non-zero expected `_rc` remains an expected command error whose required observables are
    /// not enforced.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation_sentinel_rc: Option<i32>,
    /// Captured `.dta` / CSV outputs whose ROW ORDER is not a parity observable (AIE-102: an
    /// upstream unstable `sort` / `bysort` without `, stable` orders tied rows by the engine's
    /// tie stream). Such an output is compared with its exact schema (CSV header line; `.dta`
    /// variables, storage types, labels, formats, value labels, characteristics, sort keys and
    /// `_N`) in place and its data rows as a 1-to-1 multiset match: every row of each engine
    /// paired with exactly one row of the other, every cell agreeing exactly (strings, missing
    /// tags, integer storage) or within the output tolerance (other numbers). Every other output
    /// stays row-ordered.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub row_order_invariant_outputs: Vec<String>,
    /// The captured dataset (`compare_dataset`) is compared like a row-order-invariant output.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub row_order_invariant_dataset: bool,
    /// Optional explicit host reference `PLUS` directory (`.../ado/plus`) for staging
    /// `reference_ssc_packages` without mutating process-wide `HOME`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference_plus_dir: Option<PathBuf>,
}

/// Declared Stata-side transitive dependencies of SSC packages used by the reference engine.
pub const REFERENCE_SSC_TRANSITIVE_DEPS: [(&str, &[&str]); 8] = [
    ("reghdfe", &["ftools", "require"]),
    (
        "ivreghdfe",
        &["reghdfe", "ftools", "require", "ivreg2", "ranktest"],
    ),
    ("ppmlhdfe", &["reghdfe", "ftools", "require"]),
    ("ivreg2", &["ranktest"]),
    ("ranktest", &[]),
    ("ftools", &[]),
    ("estout", &[]),
    ("require", &[]),
];

/// SHA-256 + provenance pin for an executable clean-room fixture (`.ado`/`.mata`/`.class`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PinnedSource {
    /// Lowercase hex SHA-256 of the exact fixture bytes.
    pub sha256: String,
    /// Where the fixture came from (author / package / bundle DOI); must not be StataCorp.
    pub provenance: String,
    /// Explicit opt-in for hash-pinned third-party community `.ado` files (e.g., SSC
    /// `outreg2`, `acreg`, `twowayfeweights`, `wyoung`) to allow `capture which`, non-StataCorp
    /// `findfile`, and captured Windows-only `winexec` while keeping all core clean-room blocks
    /// absolute (`viewsource`, `set trace`, `/usr/local/stata*`, `stata.lic`, `c(sysdir_*)`,
    /// `sysdir`, `!`, `shell`, `xshell`, non-local `adopath`, and every restriction on `.do`
    /// scripts and non-community fixtures).
    #[serde(default)]
    pub community_ado: bool,
}

/// Decoder used to compare a captured output file semantically instead of byte-for-byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputDecoder {
    /// Exact byte equality (default).
    Bytes,
    /// Stata `.dta`: decoded `DatasetSnapshot` comparison (ignores the embedded timestamp).
    Dta,
    /// Excel `.xlsx`: decoded sheets/cells (numeric tolerance, exact strings; ignores metadata).
    Xlsx,
    /// Whitespace-aligned text table (numeric tokens compared with tolerance).
    TextTable,
    /// LaTeX tabular (cells split on `&`/`\\`; numeric tokens compared with tolerance).
    LatexTable,
    /// CSV table (cells parsed; `="..."` Excel guards stripped; numeric tolerance).
    CsvTable,
}

impl OutputDecoder {
    /// Infer a decoder from a file extension (`.dta`, `.xlsx`, `.tex`, `.csv`, `.txt`/`.smcl`).
    #[must_use]
    pub fn infer_from_path(path: &str) -> Self {
        let lower = path.to_ascii_lowercase();
        if lower.ends_with(".dta") {
            Self::Dta
        } else if lower.ends_with(".xlsx") {
            Self::Xlsx
        } else if lower.ends_with(".tex") {
            Self::LatexTable
        } else if lower.ends_with(".csv") {
            Self::CsvTable
        } else if lower.ends_with(".txt") || lower.ends_with(".smcl") || lower.ends_with(".rtf") {
            Self::TextTable
        } else {
            Self::Bytes
        }
    }
}

/// Script split for multi-checkpoint execution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointPlan {
    /// Segment `k` runs immediately before checkpoint `k`.
    pub segments: Vec<String>,
    /// Lines after the final marker (executed only in multi-checkpoint mode).
    pub suffix: String,
}

/// Confinement evidence recorded by an engine for one run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfinementEvidence {
    /// `"bwrap"` when the engine ran under bubblewrap, `"none"` when unconfined (offline only).
    pub sandbox: String,
    /// Staging directory (the only writable host path under bwrap).
    pub stage_dir: PathBuf,
    /// Rustata session state root inside the stage (`RUSTATA_STATE_ROOT`).
    #[serde(default)]
    pub state_root: Option<PathBuf>,
    /// Persisted Rustata session transcript, when written.
    #[serde(default)]
    pub transcript_path: Option<PathBuf>,
    /// Private per-run `HOME` inside the stage (host `~/ado` and `~/.stata*` are masked).
    #[serde(default)]
    pub private_home: Option<PathBuf>,
    /// The engine ran in its own network namespace (`bwrap --unshare-net`, loopback only).
    #[serde(default)]
    pub network_isolated: bool,
    /// The engine ran in its own PID namespace (`bwrap --unshare-pid`): every descendant is
    /// reaped by the kernel when the sandbox exits.
    #[serde(default)]
    pub pid_isolated: bool,
    /// Reference SSC packages staged read-only into the private `PLUS` directory (stata-se only).
    #[serde(default)]
    pub reference_ssc_packages: Vec<String>,
}

/// Captured observables for a whole (possibly multi-checkpoint) run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CapturedRun {
    pub checkpoints: Vec<CapturedObservation>,
    /// `_rc` that ended the run (`0` for a clean end-of-file or an early `exit`).
    pub eof_rc: i32,
    /// The whole script (including the EOF suffix in multi-checkpoint mode) ran to completion.
    pub eof_completed: bool,
    #[serde(default)]
    pub eof_diagnostic: Option<String>,
    /// Disk `.ado` / Mata dispatch trace (Rustata engine only).
    #[serde(default)]
    pub execution_trace: Vec<ExecutionTraceEntry>,
    #[serde(default)]
    pub confinement: Option<ConfinementEvidence>,
}

impl CapturedRun {
    /// Wrap a legacy single-checkpoint observation (EOF == the observation point).
    #[must_use]
    pub fn from_single(observation: CapturedObservation) -> Self {
        let eof_rc = if observation.completed {
            0
        } else {
            observation.observed_rc
        };
        Self {
            eof_completed: observation.completed,
            eof_rc,
            checkpoints: vec![observation],
            eof_diagnostic: None,
            execution_trace: Vec::new(),
            confinement: None,
        }
    }
}

const fn default_timeout_secs() -> u64 {
    DEFAULT_TIMEOUT_SECS
}

impl DiffCase {
    /// Construct a `DiffCase` with an explicit marker already inside `do_script`
    /// or appended as the final observation point if not present.
    #[must_use]
    pub fn new(case_id: impl Into<String>, do_script: impl Into<String>) -> Self {
        let mut script = do_script.into();
        let marker = DEFAULT_OBSERVATION_MARKER.to_string();
        if !script.lines().any(|line| line.trim() == marker) {
            if !script.ends_with('\n') && !script.is_empty() {
                script.push('\n');
            }
            script.push_str(&marker);
            script.push('\n');
        }
        Self {
            case_id: case_id.into(),
            do_script: script,
            observation_marker: marker,
            expected_rc: 0,
            required_scalars: Vec::new(),
            required_matrices: Vec::new(),
            require_sample: false,
            compare_dataset: false,
            compare_stdout: false,
            required_addons: Vec::new(),
            abs_tol: DEFAULT_ABS_TOL,
            rel_tol: DEFAULT_REL_TOL,
            unordered_tie_keys: None,
            input_files: BTreeMap::new(),
            capture_output_files: Vec::new(),
            timeout_secs: DEFAULT_TIMEOUT_SECS,
            multi_checkpoint: false,
            require_eof_completion: false,
            expected_eof_rc: None,
            checkpoint_expected_rcs: Vec::new(),
            pinned_sources: BTreeMap::new(),
            output_decoders: BTreeMap::new(),
            host_input_files: BTreeMap::new(),
            reference_ssc_packages: Vec::new(),
            optional_scalars: Vec::new(),
            optional_matrices: Vec::new(),
            absent_scalars: Vec::new(),
            absent_matrices: Vec::new(),
            output_tolerances: BTreeMap::new(),
            corpus_workflow: false,
            allowed_missing_scripts: Vec::new(),
            observation_sentinel_rc: None,
            row_order_invariant_outputs: Vec::new(),
            row_order_invariant_dataset: false,
            reference_plus_dir: None,
        }
    }

    /// Construct a `DiffCase` with a custom explicit observation point marker.
    #[must_use]
    pub fn with_marker(
        case_id: impl Into<String>,
        do_script: impl Into<String>,
        observation_marker: impl Into<String>,
    ) -> Self {
        Self {
            case_id: case_id.into(),
            do_script: do_script.into(),
            observation_marker: observation_marker.into(),
            expected_rc: 0,
            required_scalars: Vec::new(),
            required_matrices: Vec::new(),
            require_sample: false,
            compare_dataset: false,
            compare_stdout: false,
            required_addons: Vec::new(),
            abs_tol: DEFAULT_ABS_TOL,
            rel_tol: DEFAULT_REL_TOL,
            unordered_tie_keys: None,
            input_files: BTreeMap::new(),
            capture_output_files: Vec::new(),
            timeout_secs: DEFAULT_TIMEOUT_SECS,
            multi_checkpoint: false,
            require_eof_completion: false,
            expected_eof_rc: None,
            checkpoint_expected_rcs: Vec::new(),
            pinned_sources: BTreeMap::new(),
            output_decoders: BTreeMap::new(),
            host_input_files: BTreeMap::new(),
            reference_ssc_packages: Vec::new(),
            optional_scalars: Vec::new(),
            optional_matrices: Vec::new(),
            absent_scalars: Vec::new(),
            absent_matrices: Vec::new(),
            output_tolerances: BTreeMap::new(),
            corpus_workflow: false,
            allowed_missing_scripts: Vec::new(),
            observation_sentinel_rc: None,
            row_order_invariant_outputs: Vec::new(),
            row_order_invariant_dataset: false,
            reference_plus_dir: None,
        }
    }

    /// Construct a multi-checkpoint workflow case: every standalone marker line (zero or more)
    /// is a checkpoint, the EOF suffix is executed, and both engines must complete it with
    /// `_rc == 0` (override with `require_eof_completion` / `expected_eof_rc`).
    #[must_use]
    pub fn workflow(case_id: impl Into<String>, do_script: impl Into<String>) -> Self {
        let mut case = Self::with_marker(case_id, do_script, DEFAULT_OBSERVATION_MARKER);
        case.multi_checkpoint = true;
        case.require_eof_completion = true;
        case.expected_eof_rc = Some(0);
        case
    }

    #[must_use]
    pub fn multi_checkpoint(mut self, yes: bool) -> Self {
        self.multi_checkpoint = yes;
        self
    }

    #[must_use]
    pub fn require_eof_completion(mut self, yes: bool) -> Self {
        self.require_eof_completion = yes;
        self
    }

    #[must_use]
    pub fn expected_eof_rc(mut self, rc: i32) -> Self {
        self.expected_eof_rc = Some(rc);
        self
    }

    #[must_use]
    pub fn checkpoint_expected_rcs<I>(mut self, rcs: I) -> Self
    where
        I: IntoIterator<Item = i32>,
    {
        self.checkpoint_expected_rcs = rcs.into_iter().collect();
        self
    }

    /// Admit an executable fixture (`.ado`/`.mata`/`.class`) pinned by SHA-256 and provenance.
    #[must_use]
    pub fn with_pinned_source(
        mut self,
        rel_path: impl Into<String>,
        sha256: impl Into<String>,
        provenance: impl Into<String>,
    ) -> Self {
        self.pinned_sources.insert(
            rel_path.into(),
            PinnedSource {
                sha256: sha256.into(),
                provenance: provenance.into(),
                community_ado: false,
            },
        );
        self
    }

    /// Admit a hash-pinned third-party community `.ado` file (e.g., SSC `outreg2`, `acreg`,
    /// `twowayfeweights`, `wyoung`) with the narrow community-`.ado` clean-room allowance
    /// (`capture which`, non-StataCorp `findfile`, and captured `winexec` only).
    #[must_use]
    pub fn with_pinned_community_ado(
        mut self,
        rel_path: impl Into<String>,
        sha256: impl Into<String>,
        provenance: impl Into<String>,
    ) -> Self {
        self.pinned_sources.insert(
            rel_path.into(),
            PinnedSource {
                sha256: sha256.into(),
                provenance: provenance.into(),
                community_ado: true,
            },
        );
        self
    }

    #[must_use]
    pub fn with_output_decoder(
        mut self,
        rel_path: impl Into<String>,
        decoder: OutputDecoder,
    ) -> Self {
        self.output_decoders.insert(rel_path.into(), decoder);
        self
    }

    /// Use `OutputDecoder::infer_from_path` for every declared `capture_output_files` entry.
    #[must_use]
    pub fn decode_outputs_by_extension(mut self) -> Self {
        for path in &self.capture_output_files {
            self.output_decoders
                .insert(path.clone(), OutputDecoder::infer_from_path(path));
        }
        self
    }

    #[must_use]
    pub fn with_host_input_file(
        mut self,
        rel_path: impl Into<String>,
        host_path: impl Into<PathBuf>,
    ) -> Self {
        self.host_input_files
            .insert(rel_path.into(), host_path.into());
        self
    }

    /// Declare the SSC packages the `stata-se` reference may load (see
    /// [`DiffCase::reference_ssc_packages`]).
    #[must_use]
    pub fn with_reference_ssc_packages<I, S>(mut self, packages: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.reference_ssc_packages = packages.into_iter().map(Into::into).collect();
        self
    }

    /// Use an explicit host reference `PLUS` directory (`.../ado/plus`) when staging
    /// `reference_ssc_packages` for `stata-se` (avoids mutating process-wide `HOME`).
    #[must_use]
    pub fn with_reference_plus_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.reference_plus_dir = Some(dir.into());
        self
    }

    /// Every SSC package the reference engine may load: the declared
    /// `reference_ssc_packages`, every `required_addons` entry (plus `require` itself, which the
    /// driver preflight runs), closed over [`REFERENCE_SSC_TRANSITIVE_DEPS`].
    #[must_use]
    pub fn effective_reference_ssc_packages(&self) -> Vec<String> {
        let mut queue: Vec<String> = self
            .reference_ssc_packages
            .iter()
            .chain(&self.required_addons)
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect();
        if !self.required_addons.is_empty() {
            queue.push("require".to_string());
        }
        let mut out = std::collections::BTreeSet::new();
        while let Some(pkg) = queue.pop() {
            if !out.insert(pkg.clone()) {
                continue;
            }
            if let Some((_, deps)) = REFERENCE_SSC_TRANSITIVE_DEPS
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(&pkg))
            {
                queue.extend(deps.iter().map(|d| (*d).to_string()));
            }
        }
        out.into_iter().collect()
    }

    /// Scalars captured as optional observables (present-if-present, never required).
    #[must_use]
    pub fn optional_scalars<I, S>(mut self, keys: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.optional_scalars = keys.into_iter().map(Into::into).collect();
        self
    }

    /// Matrices captured as optional observables (present-if-present, never required).
    #[must_use]
    pub fn optional_matrices<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.optional_matrices = names.into_iter().map(Into::into).collect();
        self
    }

    /// Scalars that must be absent in both engines.
    #[must_use]
    pub fn absent_scalars<I, S>(mut self, keys: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.absent_scalars = keys.into_iter().map(Into::into).collect();
        self
    }

    /// Matrices that must be absent in both engines.
    #[must_use]
    pub fn absent_matrices<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.absent_matrices = names.into_iter().map(Into::into).collect();
        self
    }

    /// Every scalar key an engine must capture (required, optional, and expected-absent ones,
    /// so absence can be verified).
    #[must_use]
    pub fn captured_scalars(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for key in self
            .required_scalars
            .iter()
            .chain(&self.optional_scalars)
            .chain(&self.absent_scalars)
        {
            if !out.contains(key) {
                out.push(key.clone());
            }
        }
        out
    }

    /// Every matrix name an engine must capture (required, optional, expected-absent).
    #[must_use]
    pub fn captured_matrices(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for name in self
            .required_matrices
            .iter()
            .chain(&self.optional_matrices)
            .chain(&self.absent_matrices)
        {
            if !out.contains(name) {
                out.push(name.clone());
            }
        }
        out
    }

    /// Per-output `(abs, rel)` tolerance.
    #[must_use]
    pub fn with_output_tolerance(
        mut self,
        rel_path: impl Into<String>,
        abs: f64,
        rel: f64,
    ) -> Self {
        self.output_tolerances.insert(rel_path.into(), (abs, rel));
        self
    }

    /// `(abs, rel)` tolerance used for captured output `rel_path`.
    #[must_use]
    pub fn output_tolerance(&self, rel_path: &str) -> (f64, f64) {
        self.output_tolerances
            .get(rel_path)
            .copied()
            .unwrap_or((self.abs_tol, self.rel_tol))
    }

    /// Mark this case as a replication-corpus workflow (never recorded into goldens).
    #[must_use]
    pub fn corpus_workflow(mut self, yes: bool) -> Self {
        self.corpus_workflow = yes;
        self
    }

    /// Opt in to ONE deliberately missing nested-script target (e.g. `capture do nosuch.do`
    /// comparing `r(601)`): the clean-room guard otherwise rejects undeclared `do` / `run` /
    /// `include` targets. The name must not be staged or written by the case.
    #[must_use]
    pub fn allow_missing_script(mut self, target: impl Into<String>) -> Self {
        let target = target.into();
        if !self.allowed_missing_scripts.contains(&target) {
            self.allowed_missing_scripts.push(target);
        }
        self
    }

    /// Number of checkpoints every complete run of this case must report.
    pub fn expected_checkpoint_count(&self) -> Result<usize, String> {
        Ok(self.checkpoint_segments()?.segments.len())
    }

    /// The case without inline / host fixture payloads (cheap view for comparators).
    #[must_use]
    pub fn comparator_view(&self) -> Self {
        let mut view = Self::with_marker(
            self.case_id.clone(),
            String::new(),
            self.observation_marker.clone(),
        );
        view.do_script.clone_from(&self.do_script);
        view.expected_rc = self.expected_rc;
        view.required_scalars.clone_from(&self.required_scalars);
        view.required_matrices.clone_from(&self.required_matrices);
        view.require_sample = self.require_sample;
        view.compare_dataset = self.compare_dataset;
        view.compare_stdout = self.compare_stdout;
        view.required_addons.clone_from(&self.required_addons);
        view.abs_tol = self.abs_tol;
        view.rel_tol = self.rel_tol;
        view.unordered_tie_keys.clone_from(&self.unordered_tie_keys);
        view.capture_output_files
            .clone_from(&self.capture_output_files);
        view.timeout_secs = self.timeout_secs;
        view.multi_checkpoint = self.multi_checkpoint;
        view.require_eof_completion = self.require_eof_completion;
        view.expected_eof_rc = self.expected_eof_rc;
        view.checkpoint_expected_rcs
            .clone_from(&self.checkpoint_expected_rcs);
        view.output_decoders.clone_from(&self.output_decoders);
        view.reference_ssc_packages
            .clone_from(&self.reference_ssc_packages);
        view.optional_scalars.clone_from(&self.optional_scalars);
        view.optional_matrices.clone_from(&self.optional_matrices);
        view.absent_scalars.clone_from(&self.absent_scalars);
        view.absent_matrices.clone_from(&self.absent_matrices);
        view.output_tolerances.clone_from(&self.output_tolerances);
        view.corpus_workflow = self.corpus_workflow;
        view.allowed_missing_scripts
            .clone_from(&self.allowed_missing_scripts);
        view.observation_sentinel_rc = self.observation_sentinel_rc;
        view.row_order_invariant_outputs
            .clone_from(&self.row_order_invariant_outputs);
        view.row_order_invariant_dataset = self.row_order_invariant_dataset;
        view.reference_plus_dir.clone_from(&self.reference_plus_dir);
        view
    }

    /// Compare captured output `rel_path` as a row multiset (see
    /// [`Self::row_order_invariant_outputs`]).
    #[must_use]
    pub fn with_row_order_invariant_output(mut self, rel_path: impl Into<String>) -> Self {
        let rel_path = rel_path.into();
        if !self.row_order_invariant_outputs.contains(&rel_path) {
            self.row_order_invariant_outputs.push(rel_path);
        }
        self
    }

    /// Captured output `rel_path` is compared as a row multiset.
    #[must_use]
    pub fn output_row_order_invariant(&self, rel_path: &str) -> bool {
        self.row_order_invariant_outputs
            .iter()
            .any(|p| p == rel_path)
    }

    /// Compare the captured dataset (and its `e(sample)` mask, row by row) as a row multiset (see
    /// [`Self::row_order_invariant_dataset`]).
    #[must_use]
    pub fn row_order_invariant_dataset(mut self, yes: bool) -> Self {
        self.row_order_invariant_dataset = yes;
        self
    }

    /// The observation is enforced as a successful one: `expected_rc` is `0`, or it is the
    /// declared harness sentinel ([`Self::observation_sentinel_rc`]) rather than an expected
    /// command error. Required observables are only enforced at such observations.
    #[must_use]
    pub fn enforces_required_observables(&self) -> bool {
        self.expected_rc == 0
            || self
                .observation_sentinel_rc
                .is_some_and(|sentinel| sentinel != 0 && sentinel == self.expected_rc)
    }

    /// Decoder for a captured output file (`Bytes` unless configured).
    #[must_use]
    pub fn output_decoder(&self, rel_path: &str) -> OutputDecoder {
        self.output_decoders
            .get(rel_path)
            .copied()
            .unwrap_or(OutputDecoder::Bytes)
    }

    /// Expected `_rc` at checkpoint `k`.
    #[must_use]
    pub fn expected_rc_for_checkpoint(&self, k: usize) -> i32 {
        self.checkpoint_expected_rcs
            .get(k)
            .copied()
            .unwrap_or(self.expected_rc)
    }

    /// Split the script at every standalone marker line into checkpoint segments plus the EOF
    /// suffix. Legacy (non-multi-checkpoint) cases must contain exactly one marker.
    pub fn checkpoint_segments(&self) -> Result<CheckpointPlan, String> {
        let marker = self.observation_marker.trim();
        if marker.is_empty() {
            return Err("observation_marker must not be empty".to_string());
        }
        let mut segments = Vec::new();
        let mut current: Vec<&str> = Vec::new();
        for line in self.do_script.lines() {
            if line.trim() == marker {
                segments.push(join_segment(&current));
                current.clear();
            } else {
                current.push(line);
            }
        }
        if !self.multi_checkpoint && segments.len() != 1 {
            return Err(format!(
                "observation_marker {marker:?} must appear on exactly one standalone line (found {})",
                segments.len()
            ));
        }
        Ok(CheckpointPlan {
            segments,
            suffix: join_segment(&current),
        })
    }

    #[must_use]
    pub fn expected_rc(mut self, rc: i32) -> Self {
        self.expected_rc = rc;
        self
    }

    #[must_use]
    pub fn require_scalars<I, S>(mut self, keys: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.required_scalars = keys.into_iter().map(Into::into).collect();
        self
    }

    #[must_use]
    pub fn require_matrices<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.required_matrices = names.into_iter().map(Into::into).collect();
        self
    }

    #[must_use]
    pub fn require_sample(mut self, yes: bool) -> Self {
        self.require_sample = yes;
        self
    }

    #[must_use]
    pub fn compare_dataset(mut self, yes: bool) -> Self {
        self.compare_dataset = yes;
        self
    }

    #[must_use]
    pub fn compare_stdout(mut self, yes: bool) -> Self {
        self.compare_stdout = yes;
        self
    }

    #[must_use]
    pub fn require_addons<I, S>(mut self, addons: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.required_addons = addons.into_iter().map(Into::into).collect();
        self
    }

    #[must_use]
    pub fn tolerances(mut self, abs_tol: f64, rel_tol: f64) -> Self {
        self.abs_tol = abs_tol;
        self.rel_tol = rel_tol;
        self
    }

    #[must_use]
    pub fn unordered_tie_keys<I, S>(mut self, keys: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.unordered_tie_keys = Some(keys.into_iter().map(Into::into).collect());
        self
    }

    #[must_use]
    pub fn with_input_file(mut self, rel_path: impl Into<String>, content: Vec<u8>) -> Self {
        self.input_files.insert(rel_path.into(), content);
        self
    }

    #[must_use]
    pub fn capture_output_files<I, S>(mut self, files: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.capture_output_files = files.into_iter().map(Into::into).collect();
        self
    }

    #[must_use]
    pub fn timeout_secs(mut self, secs: u64) -> Self {
        self.timeout_secs = secs;
        self
    }

    /// Split the `.do` script into `(before_observation, after_observation)` at `observation_marker`.
    pub fn split_at_observation_point(&self) -> Result<(String, String), String> {
        let marker = self.observation_marker.trim();
        if marker.is_empty() {
            return Err("observation_marker must not be empty".to_string());
        }
        let mut before = Vec::new();
        let mut after = Vec::new();
        let mut count = 0usize;
        for line in self.do_script.lines() {
            if line.trim() == marker {
                count += 1;
                continue;
            }
            if count == 0 {
                before.push(line);
            } else {
                after.push(line);
            }
        }
        if count != 1 {
            return Err(format!(
                "observation_marker {marker:?} must appear on exactly one standalone line (found {count})"
            ));
        }
        let before_str = if before.is_empty() {
            String::new()
        } else {
            format!("{}\n", before.join("\n"))
        };
        let after_str = if after.is_empty() {
            String::new()
        } else {
            format!("{}\n", after.join("\n"))
        };
        Ok((before_str, after_str))
    }

    /// Validate structural invariants of this `DiffCase`.
    pub fn validate(&self) -> Result<(), String> {
        validate_case_id(&self.case_id)?;
        let plan = self.checkpoint_segments()?;
        if self.checkpoint_expected_rcs.len() > plan.segments.len() {
            return Err(format!(
                "checkpoint_expected_rcs has {} entries but the script has {} checkpoint(s)",
                self.checkpoint_expected_rcs.len(),
                plan.segments.len()
            ));
        }
        if !self.multi_checkpoint && (self.require_eof_completion || self.expected_eof_rc.is_some())
        {
            return Err(
                "require_eof_completion / expected_eof_rc need multi_checkpoint mode".to_string(),
            );
        }
        if self.observation_sentinel_rc == Some(0) {
            return Err(
                "observation_sentinel_rc must be a non-zero harness sentinel _rc".to_string(),
            );
        }
        if !self.abs_tol.is_finite() || self.abs_tol < 0.0 {
            return Err(format!(
                "abs_tol must be finite and >= 0, got {}",
                self.abs_tol
            ));
        }
        if !self.rel_tol.is_finite() || self.rel_tol < 0.0 {
            return Err(format!(
                "rel_tol must be finite and >= 0, got {}",
                self.rel_tol
            ));
        }
        if self.timeout_secs == 0 {
            return Err("timeout_secs must be >= 1".to_string());
        }
        for key in &self.required_scalars {
            if !scalar_key::is_qualified(key) {
                return Err(format!(
                    "required scalar key {key:?} must be namespace-qualified (e.g. r(N), e(r2), s(...), scalar(...))"
                ));
            }
        }
        for path in self.input_files.keys() {
            validate_relative_fixture_path(path)?;
        }
        for path in &self.capture_output_files {
            validate_relative_fixture_path(path)?;
            validate_capture_output_path(path)?;
        }
        for path in self.host_input_files.keys() {
            validate_relative_fixture_path(path)?;
            if self.input_files.contains_key(path) {
                return Err(format!(
                    "fixture path {path:?} is declared both inline and as a host input"
                ));
            }
        }
        for (path, pin) in &self.pinned_sources {
            validate_relative_fixture_path(path)?;
            if !self.input_files.contains_key(path) && !self.host_input_files.contains_key(path) {
                return Err(format!(
                    "pinned source {path:?} is not declared as an input file"
                ));
            }
            if pin.sha256.len() != 64
                || !pin
                    .sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return Err(format!(
                    "pinned source {path:?} sha256 must be 64 lowercase hex characters"
                ));
            }
            if pin.provenance.trim().is_empty() {
                return Err(format!("pinned source {path:?} requires provenance"));
            }
        }
        for path in self.output_decoders.keys() {
            if !self.capture_output_files.iter().any(|p| p == path) {
                return Err(format!(
                    "output decoder declared for {path:?}, which is not in capture_output_files"
                ));
            }
        }
        for path in &self.row_order_invariant_outputs {
            if !self.capture_output_files.iter().any(|p| p == path) {
                return Err(format!(
                    "row-order-invariant output {path:?} is not in capture_output_files"
                ));
            }
            if !matches!(
                self.output_decoder(path),
                OutputDecoder::Dta | OutputDecoder::CsvTable
            ) {
                return Err(format!(
                    "row-order-invariant output {path:?} must use the dta or csv_table decoder (rows are only defined there)"
                ));
            }
        }
        if self.row_order_invariant_dataset && !self.compare_dataset {
            return Err(
                "row_order_invariant_dataset requires compare_dataset (no dataset is captured)"
                    .to_string(),
            );
        }
        if self.row_order_invariant_dataset && self.unordered_tie_keys.is_some() {
            return Err(
                "row_order_invariant_dataset and unordered_tie_keys are mutually exclusive"
                    .to_string(),
            );
        }
        for (path, (abs, rel)) in &self.output_tolerances {
            if !self.capture_output_files.iter().any(|p| p == path) {
                return Err(format!(
                    "output tolerance declared for {path:?}, which is not in capture_output_files"
                ));
            }
            if !abs.is_finite() || *abs < 0.0 || !rel.is_finite() || *rel < 0.0 {
                return Err(format!(
                    "output tolerance for {path:?} must be finite and >= 0 (abs {abs}, rel {rel})"
                ));
            }
        }
        for key in self.optional_scalars.iter().chain(&self.absent_scalars) {
            if !scalar_key::is_qualified(key) {
                return Err(format!(
                    "optional/absent scalar key {key:?} must be namespace-qualified"
                ));
            }
        }
        for key in &self.absent_scalars {
            if self.required_scalars.contains(key) || self.optional_scalars.contains(key) {
                return Err(format!(
                    "scalar {key:?} is declared both absent and required/optional"
                ));
            }
        }
        for name in &self.absent_matrices {
            if self.required_matrices.contains(name) || self.optional_matrices.contains(name) {
                return Err(format!(
                    "matrix {name:?} is declared both absent and required/optional"
                ));
            }
        }
        for target in &self.allowed_missing_scripts {
            validate_relative_fixture_path(target)?;
            if target.contains(['`', '$', '*', '?', '\'', '"']) {
                return Err(format!(
                    "allowed missing script {target:?} must be a literal relative path"
                ));
            }
        }
        for pkg in &self.reference_ssc_packages {
            if pkg.is_empty()
                || !pkg
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
            {
                return Err(format!("invalid reference SSC package name {pkg:?}"));
            }
        }
        Ok(())
    }
}

fn join_segment(lines: &[&str]) -> String {
    if lines.is_empty() {
        String::new()
    } else {
        format!("{}\n", lines.join("\n"))
    }
}

pub fn validate_capture_output_path(path: &str) -> Result<(), String> {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".log") {
        return Err(format!(
            "capture_output_files path {path:?} is prohibited: Stata `.log` files must never be captured or persisted"
        ));
    }
    if path
        .split(['/', '\\'])
        .any(|seg| seg.to_ascii_lowercase().starts_with("__rustata_"))
    {
        return Err(format!(
            "capture_output_files path {path:?} references a reserved internal driver artifact"
        ));
    }
    Ok(())
}

pub fn validate_case_id(case_id: &str) -> Result<(), String> {
    if case_id.is_empty() {
        return Err("case_id must not be empty".to_string());
    }
    if case_id.contains("..")
        || case_id.starts_with('/')
        || case_id.starts_with('\\')
        || !case_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return Err(format!(
            "case_id {case_id:?} contains disallowed characters (allowed: ASCII alphanumeric, '_', '-', '.')"
        ));
    }
    Ok(())
}

pub fn validate_relative_fixture_path(path: &str) -> Result<(), String> {
    if path.is_empty()
        || path.starts_with('/')
        || path.starts_with('\\')
        || path
            .split(['/', '\\'])
            .any(|seg| seg == ".." || seg.is_empty())
    {
        return Err(format!(
            "fixture path {path:?} must be a safe relative path"
        ));
    }
    Ok(())
}
