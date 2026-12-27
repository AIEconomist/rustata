//! Full spec-driven oracle, observation model, and differential comparator.
//!
//! Automatically derives every documented scalar, macro, matrix, `e(sample)`, and dataset
//! observable from [`CommandSpec::stored_results`], plus command-family supplementary keys,
//! `_b`/`_se` probes, and restored `savefirst` checkpoints.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};

use crate::clean_room::sha256_hex;
use crate::doc_fuzz::spec::{AdditionalResults, CommandSpec, ResultClass};
use crate::schema::{
    CapturedObservation, CellValue, DatasetSnapshot, MissingTag, NumericCell, ScalarValue,
    StripedMatrix,
};

/// Default numeric tolerances for `--mode live` (Rustata vs live `stata-se`).
pub const DEFAULT_LIVE_RTOL: f64 = 1e-6;
pub const DEFAULT_LIVE_ATOL: f64 = 1e-8;

/// Default numeric tolerances for `--mode diff` and `--mode mt` (Rustata vs Rustata).
pub const DEFAULT_EQUIV_RTOL: f64 = 1e-12;
pub const DEFAULT_EQUIV_ATOL: f64 = 1e-12;

/// Display/host/metadata-only macros excluded from `--mode live` unless `--strict-macros` is set.
/// NEVER excluded in `--mode diff` or `--mode mt`.
/// Semantic macros (`e(cmd)`, `e(depvar)`, `e(vce)`, `e(vcetype)`, `e(clustvar)`, `e(chi2type)`,
/// `e(wtype)`, `e(wexp)`, `e(ties)`, `e(strata)`, `e(offset)`, `r(kernel)`, `e(absvars)`,
/// `e(partial)`, `e(instd)`, `e(insts)`, `e(inexog)`, `e(exexog)`, `e(eqnames)`, `e(baselab)`,
/// etc.) are ALWAYS compared in every mode.
const LIVE_COSMETIC_MACROS: &[&str] = &[
    "e(cmdline)",
    "e(title)",
    "e(title2)",
    "e(mtitle)",
    "e(footnote)",
    "e(datasignature)",
    "e(datasignaturevars)",
    "e(version)",
    "e(estat_cmd)",
    "e(marginsok)",
    "e(marginsnotok)",
    "e(marginsdefault)",
    "e(asbalanced)",
    "e(asobserved)",
    "e(rngstate)",
    "e(opt)",
    "e(which)",
    "e(ml_method)",
    "e(user)",
    "e(technique)",
    "e(crittype)",
    "e(singularHmethod)",
    "e(properties)",
    "e(predict)",
    "e(cmd2)",
    "e(rotate_cmd)",
];

/// Concrete set of observables to capture and compare for a generated fuzz case.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OraclePlan {
    /// Namespace-qualified scalar & macro keys (`e(...)`, `r(...)`, `scalar(...)`).
    pub scalar_keys: BTreeSet<String>,
    /// Namespace-qualified matrix keys (`e(...)`, `r(...)`).
    pub matrix_keys: BTreeSet<String>,
    /// Whether to capture and compare `e(sample)`.
    pub check_e_sample: bool,
    /// Whether to capture and compare the dataset / generated variables.
    pub check_dataset: bool,
    /// Optional explicit subset of variable names to compare (empty = all non-`__fz_` variables).
    pub dataset_vars: Vec<String>,
    /// True if this case explicitly probes Stata's known `1e8` OLS numerical cancellation.
    pub known_stata_ols_1e8_cancellation: bool,
    /// Required Stata SSC dependency packages for live `stata-se` staging.
    pub required_addons: BTreeSet<String>,
}

impl OraclePlan {
    /// Derive a full oracle plan directly from a [`CommandSpec`].
    #[must_use]
    pub fn from_spec(spec: &CommandSpec) -> Self {
        let mut plan = Self::default();
        let primary_ns = match spec.stored_results.result_class {
            ResultClass::E => Some("e"),
            ResultClass::R => Some("r"),
            ResultClass::None => None,
        };
        if let Some(ns) = primary_ns {
            insert_expanded(&mut plan.scalar_keys, ns, &spec.stored_results.scalars);
            insert_expanded(&mut plan.scalar_keys, ns, &spec.stored_results.macros);
            insert_expanded(&mut plan.matrix_keys, ns, &spec.stored_results.matrices);
        }
        if let Some(ae) = &spec.stored_results.additional_e {
            add_additional(&mut plan, "e", ae);
        }
        if let Some(ar) = &spec.stored_results.additional_r {
            add_additional(&mut plan, "r", ar);
        }
        plan.check_e_sample = spec.has_e_sample();
        plan.add_supplementary_keys(&spec.safe_name);
        plan.add_required_addons(&spec.safe_name);
        plan
    }

    /// Merge another plan into this one (used to compute the batch-level capture union).
    pub fn merge_from(&mut self, other: &Self) {
        self.scalar_keys.extend(other.scalar_keys.iter().cloned());
        self.matrix_keys.extend(other.matrix_keys.iter().cloned());
        self.check_e_sample |= other.check_e_sample;
        self.check_dataset |= other.check_dataset;
        self.required_addons
            .extend(other.required_addons.iter().cloned());
    }

    /// Add extra user scalar probe keys (e.g., `scalar(__fz_b1)`, `scalar(__fz_se1)`).
    pub fn add_user_scalar_probe(&mut self, name: &str) {
        self.scalar_keys.insert(format!("scalar({name})"));
    }

    fn add_supplementary_keys(&mut self, safe_name: &str) {
        match safe_name {
            "lpoly" => {
                for k in ["pwidth", "ngrid", "bwidth", "degree", "N", "kernel"] {
                    self.scalar_keys.insert(format!("r({k})"));
                }
            }
            "kdensity" => {
                for k in ["bwidth", "n", "scale", "kernel"] {
                    self.scalar_keys.insert(format!("r({k})"));
                }
            }
            "ivreg2" | "ivreghdfe" => {
                for k in [
                    "F", "Fp", "widstat", "cdf", "cd", "rkf", "idstat", "idp", "iddf", "j", "jp",
                    "jdf", "sargan", "sarganp", "sargandf", "chi2", "chi2p", "N_clust", "N_clust1",
                    "N_clust2",
                ] {
                    self.scalar_keys.insert(format!("e({k})"));
                }
            }
            "testparm" => {
                for k in ["p", "F", "df", "df_r", "chi2", "drop"] {
                    self.scalar_keys.insert(format!("r({k})"));
                }
            }
            "stset" => {
                self.check_dataset = true;
            }
            "merge" | "reshape" | "import_delimited" | "collapse" | "use" | "egen" | "by"
            | "predict" | "lowess" => {
                self.check_dataset = true;
            }
            _ => {}
        }
    }

    fn add_required_addons(&mut self, safe_name: &str) {
        match safe_name {
            "ivreg2" => {
                self.required_addons.insert("ivreg2".to_string());
                self.required_addons.insert("ranktest".to_string());
            }
            "ivreghdfe" => {
                for pkg in ["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"] {
                    self.required_addons.insert(pkg.to_string());
                }
            }
            "reghdfe" => {
                for pkg in ["reghdfe", "ftools"] {
                    self.required_addons.insert(pkg.to_string());
                }
            }
            "ppmlhdfe" => {
                for pkg in ["ppmlhdfe", "reghdfe", "ftools"] {
                    self.required_addons.insert(pkg.to_string());
                }
            }
            "binscatter" => {
                self.required_addons.insert("binscatter".to_string());
            }
            _ => {}
        }
    }
}

fn add_additional(plan: &mut OraclePlan, ns: &str, add: &AdditionalResults) {
    insert_expanded(&mut plan.scalar_keys, ns, &add.scalars);
    insert_expanded(&mut plan.scalar_keys, ns, &add.macros);
    insert_expanded(&mut plan.matrix_keys, ns, &add.matrices);
}

fn insert_expanded(target: &mut BTreeSet<String>, ns: &str, names: &[String]) {
    for name in names {
        if name.contains('#') {
            for idx in 1..=4 {
                let expanded = name.replace('#', &idx.to_string());
                if is_safe_ident(&expanded) {
                    target.insert(format!("{ns}({expanded})"));
                }
            }
        } else if is_safe_ident(name) {
            target.insert(format!("{ns}({name})"));
        }
    }
}

fn is_safe_ident(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// One typed cell inside a dataset column oracle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum OracleCell {
    Finite(f64),
    Missing(MissingTag),
    Str(String),
}

impl fmt::Display for OracleCell {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Finite(v) => write!(f, "{v}"),
            Self::Missing(tag) => write!(f, "{tag}"),
            Self::Str(s) => write!(f, "{s:?}"),
        }
    }
}

/// Column snapshot in the dataset oracle, carrying exact values and a missing-tag layout digest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ColumnOracle {
    pub name: String,
    pub is_string: bool,
    pub cells: Vec<OracleCell>,
    /// SHA-256 digest of missing-tag layout (`F` for finite/str, or exact `.`/`.a`..`.z` tags).
    pub missing_tag_digest: String,
}

impl ColumnOracle {
    /// Construct a `ColumnOracle` and compute its exact missing-tag digest.
    #[must_use]
    pub fn new(name: String, is_string: bool, cells: Vec<OracleCell>) -> Self {
        let missing_tag_digest = compute_missing_tag_digest(&cells);
        Self {
            name,
            is_string,
            cells,
            missing_tag_digest,
        }
    }
}

/// Compute a deterministic SHA-256 digest capturing exact missing-tag positions (`.`, `.a`..`.z`).
#[must_use]
pub fn compute_missing_tag_digest(cells: &[OracleCell]) -> String {
    let mut buf = String::with_capacity(cells.len() * 2);
    for (idx, cell) in cells.iter().enumerate() {
        if idx > 0 {
            buf.push('|');
        }
        match cell {
            OracleCell::Finite(_) => buf.push('N'),
            OracleCell::Str(_) => buf.push('S'),
            OracleCell::Missing(tag) => buf.push_str(tag.as_str()),
        }
    }
    sha256_hex(buf.as_bytes())
}

/// Full dataset & generated-variable snapshot captured for a case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DatasetOracleSummary {
    pub n_obs: usize,
    pub columns: Vec<ColumnOracle>,
}

impl DatasetOracleSummary {
    /// Project from a `rustata_stata_test::schema::DatasetSnapshot`, skipping `__fz_*` helpers.
    #[must_use]
    pub fn from_snapshot(ds: &DatasetSnapshot, filter_vars: &[String]) -> Self {
        let columns = ds
            .variables
            .iter()
            .filter(|v| !v.name.starts_with("__fz_"))
            .filter(|v| {
                filter_vars.is_empty()
                    || filter_vars
                        .iter()
                        .any(|keep| keep.eq_ignore_ascii_case(&v.name))
            })
            .map(|v| {
                let is_string = matches!(
                    v.storage_type,
                    crate::schema::StataStorageType::Str(_) | crate::schema::StataStorageType::StrL
                );
                let cells: Vec<OracleCell> = v
                    .values
                    .iter()
                    .map(|c| match c {
                        CellValue::Numeric(NumericCell::Finite(x)) => OracleCell::Finite(*x),
                        CellValue::Numeric(NumericCell::Missing(tag)) => OracleCell::Missing(*tag),
                        CellValue::Str(s) | CellValue::StrLText(s) => OracleCell::Str(s.clone()),
                        CellValue::StrBytes(b) | CellValue::StrLBinary(b) => {
                            OracleCell::Str(String::from_utf8_lossy(b).into_owned())
                        }
                    })
                    .collect();
                ColumnOracle::new(v.name.clone(), is_string, cells)
            })
            .collect();
        Self {
            n_obs: ds.n_obs,
            columns,
        }
    }

    /// Filter an already captured dataset summary down to `filter_vars` (if non-empty).
    #[must_use]
    pub fn filtered(&self, filter_vars: &[String]) -> Self {
        if filter_vars.is_empty() {
            return self.clone();
        }
        let columns = self
            .columns
            .iter()
            .filter(|c| {
                filter_vars
                    .iter()
                    .any(|keep| keep.eq_ignore_ascii_case(&c.name))
            })
            .cloned()
            .collect();
        Self {
            n_obs: self.n_obs,
            columns,
        }
    }
}

/// Complete engine observation for a single fuzz case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseObservation {
    pub observed_rc: i32,
    pub completed: bool,
    pub scalars: BTreeMap<String, ScalarValue>,
    pub matrices: BTreeMap<String, StripedMatrix>,
    pub sample: Option<Vec<bool>>,
    pub dataset: Option<DatasetOracleSummary>,
    #[serde(default)]
    pub follow_up: Option<Box<Self>>,
}

impl CaseObservation {
    /// Convert a `CapturedObservation` (from `rustata-cli __diff-capture`) into a `CaseObservation`,
    /// scoped to the case's [`OraclePlan`].
    #[must_use]
    pub fn from_captured(obs: &CapturedObservation, plan: &OraclePlan) -> Self {
        let scalars = obs
            .scalars
            .iter()
            .filter(|(k, _)| plan.scalar_keys.contains(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let matrices = obs
            .matrices
            .iter()
            .filter(|(k, _)| plan.matrix_keys.contains(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let sample = if plan.check_e_sample {
            obs.sample.clone()
        } else {
            None
        };
        let dataset = if plan.check_dataset {
            obs.dataset
                .as_ref()
                .map(|d| DatasetOracleSummary::from_snapshot(d, &plan.dataset_vars))
        } else {
            None
        };
        Self {
            observed_rc: obs.observed_rc,
            completed: obs.completed,
            scalars,
            matrices,
            sample,
            dataset,
            follow_up: None,
        }
    }

    /// Filter an observation's captured keys down to `plan` (used after batched Mata export).
    #[must_use]
    pub fn scoped_to_plan(&self, plan: &OraclePlan) -> Self {
        let scalars = self
            .scalars
            .iter()
            .filter(|(k, _)| plan.scalar_keys.contains(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let matrices = self
            .matrices
            .iter()
            .filter(|(k, _)| plan.matrix_keys.contains(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let sample = if plan.check_e_sample {
            self.sample.clone()
        } else {
            None
        };
        let dataset = if plan.check_dataset {
            self.dataset
                .as_ref()
                .map(|d| d.filtered(&plan.dataset_vars))
        } else {
            None
        };
        Self {
            observed_rc: self.observed_rc,
            completed: self.completed,
            scalars,
            matrices,
            sample,
            dataset,
            follow_up: self.follow_up.clone(),
        }
    }
}

/// Comparison policy for differential evaluation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompareOptions {
    pub rtol: f64,
    pub atol: f64,
    /// Only skip `candidate.observed_rc == 199` when explicitly opted in via `--ignore-unimplemented`.
    pub ignore_unimplemented: bool,
    /// When `true`, compare cosmetic display-only macros even in `--mode live`.
    pub strict_macros: bool,
    /// True in `--mode live` (Rustata vs Stata 19.5), false in `--mode diff` / `--mode mt`.
    pub is_live_mode: bool,
    /// Enabled per-case ONLY for autodetected `import delimited` over proven pure-ASCII fixture bytes.
    pub allow_ascii_encoding_equiv: bool,
}

impl CompareOptions {
    #[must_use]
    pub const fn live() -> Self {
        Self {
            rtol: DEFAULT_LIVE_RTOL,
            atol: DEFAULT_LIVE_ATOL,
            ignore_unimplemented: false,
            strict_macros: false,
            is_live_mode: true,
            allow_ascii_encoding_equiv: false,
        }
    }

    #[must_use]
    pub const fn equivalence() -> Self {
        Self {
            rtol: DEFAULT_EQUIV_RTOL,
            atol: DEFAULT_EQUIV_ATOL,
            ignore_unimplemented: false,
            strict_macros: true,
            is_live_mode: false,
            allow_ascii_encoding_equiv: false,
        }
    }
}

/// One atomic discrepancy detected between reference and candidate observations.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OracleDiff {
    pub category: String,
    pub key: String,
    pub reference: String,
    pub candidate: String,
    pub detail: String,
}

impl fmt::Display for OracleDiff {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{}] {}: ref={} cand={} ({})",
            self.category, self.key, self.reference, self.candidate, self.detail
        )
    }
}

/// Outcome of comparing one fuzz case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CaseOutcome {
    Pass,
    SkippedUnimplemented {
        ref_rc: i32,
        cand_rc: i32,
    },
    Fail {
        diffs: Vec<OracleDiff>,
        failure_signature: String,
    },
}

/// Compare two numeric floats with combined absolute + relative tolerance:
/// `|a - b| <= atol + rtol * max(|a|, |b|)`.
#[must_use]
pub fn floats_close(a: f64, b: f64, rtol: f64, atol: f64) -> bool {
    if a.is_nan() || b.is_nan() {
        return false;
    }
    if a.is_infinite() || b.is_infinite() {
        return a == b;
    }
    let diff = (a - b).abs();
    let scale = a.abs().max(b.abs());
    diff <= atol + rtol * scale
}

/// Compare reference and candidate [`CaseObservation`]s under `plan` and `opts`.
#[must_use]
pub fn compare_case_observations(
    reference: &CaseObservation,
    candidate: &CaseObservation,
    plan: &OraclePlan,
    opts: &CompareOptions,
) -> CaseOutcome {
    if opts.ignore_unimplemented && candidate.observed_rc == 199 && reference.observed_rc != 199 {
        return CaseOutcome::SkippedUnimplemented {
            ref_rc: reference.observed_rc,
            cand_rc: candidate.observed_rc,
        };
    }

    let mut diffs = Vec::new();
    compare_inner("", reference, candidate, plan, opts, &mut diffs);

    if diffs.is_empty() {
        CaseOutcome::Pass
    } else {
        let failure_signature = compute_failure_signature(&diffs, plan);
        CaseOutcome::Fail {
            diffs,
            failure_signature,
        }
    }
}

fn compare_inner(
    prefix: &str,
    reference: &CaseObservation,
    candidate: &CaseObservation,
    plan: &OraclePlan,
    opts: &CompareOptions,
    diffs: &mut Vec<OracleDiff>,
) {
    if reference.observed_rc != candidate.observed_rc {
        diffs.push(OracleDiff {
            category: "rc_mismatch".to_string(),
            key: format!("{prefix}rc"),
            reference: reference.observed_rc.to_string(),
            candidate: candidate.observed_rc.to_string(),
            detail: "return code mismatch".to_string(),
        });
        // When one side errored and the other succeeded, return-code mismatch is primary;
        // do not flood with dozens of cascading missing e() keys.
        return;
    }

    if reference.completed != candidate.completed {
        diffs.push(OracleDiff {
            category: "completion_mismatch".to_string(),
            key: format!("{prefix}completed"),
            reference: reference.completed.to_string(),
            candidate: candidate.completed.to_string(),
            detail: "checkpoint completion status mismatch".to_string(),
        });
    }

    let is_live_ml = opts.is_live_mode
        && !opts.strict_macros
        && matches!(
            reference.scalars.get("e(cmd)"),
            Some(ScalarValue::String(s)) if s == "ml"
        )
        && matches!(
            candidate.scalars.get("e(cmd)"),
            Some(ScalarValue::String(s)) if s == "ml"
        );
    let is_live_ml_num_hess = is_live_ml
        && matches!(
            reference.scalars.get("e(ml_method)"),
            Some(ScalarValue::String(m)) if matches!(m.as_str(), "lf" | "d0" | "lf0" | "gf0")
        );
    let both_converged = matches!(
        reference.scalars.get("e(converged)"),
        Some(ScalarValue::Float(v)) if *v == 1.0
    ) && matches!(
        candidate.scalars.get("e(converged)"),
        Some(ScalarValue::Float(v)) if *v == 1.0
    );

    // Compare scalars & macros.
    let all_scalar_keys: BTreeSet<&String> = reference
        .scalars
        .keys()
        .chain(candidate.scalars.keys())
        .collect();

    for key in all_scalar_keys {
        if opts.is_live_mode && !opts.strict_macros && LIVE_COSMETIC_MACROS.contains(&key.as_str())
        {
            continue;
        }
        // For programmable `ml` in live mode, iteration count `e(ic)` is solver-path-dependent
        // (Stata runs heuristic `ml search` before iter 0). Semantic results (`e(b)`, `e(ll)`,
        // `e(converged)`, `e(rank)`, etc.) remain strictly checked.
        if is_live_ml && key == "e(ic)" {
            continue;
        }
        let mut scalar_opts = *opts;
        if is_live_ml_num_hess && matches!(key.as_str(), "e(chi2)" | "e(p)") {
            // Stata's nested finite-difference `lf`/`d0` Hessian has ~2e-4 self-noise on VCE.
            scalar_opts.rtol = scalar_opts.rtol.max(5e-4);
            scalar_opts.atol = scalar_opts.atol.max(1e-5);
        }
        match (reference.scalars.get(key), candidate.scalars.get(key)) {
            (Some(rv), Some(cv)) => {
                compare_scalar_value(&format!("{prefix}{key}"), rv, cv, &scalar_opts, diffs);
            }
            (Some(rv), None) => {
                // In live mode, `r(table)` or optional missing-valued scalars omitted by one side
                // still count as a real presence diff so e(F)/e(Fp)/e(widstat) are never missed.
                diffs.push(OracleDiff {
                    category: "missing_scalar".to_string(),
                    key: format!("{prefix}{key}"),
                    reference: rv.to_string(),
                    candidate: "<absent>".to_string(),
                    detail: "key present in reference but absent in candidate".to_string(),
                });
            }
            (None, Some(cv)) => {
                diffs.push(OracleDiff {
                    category: "extra_scalar".to_string(),
                    key: format!("{prefix}{key}"),
                    reference: "<absent>".to_string(),
                    candidate: cv.to_string(),
                    detail: "key absent in reference but present in candidate".to_string(),
                });
            }
            (None, None) => {}
        }
    }

    // Compare matrices (dimensions, row/col stripes, cells & missing tags).
    let all_matrix_keys: BTreeSet<&String> = reference
        .matrices
        .keys()
        .chain(candidate.matrices.keys())
        .collect();
    for key in all_matrix_keys {
        if is_live_ml && key == "e(ilog)" {
            continue;
        }
        match (reference.matrices.get(key), candidate.matrices.get(key)) {
            (Some(rm), Some(cm)) => {
                if is_live_ml && both_converged && key == "e(gradient)" {
                    // At a converged optimum both gradients must be stationary (~0); do not fail
                    // when candidate converges closer to zero (1e-10) than Stata (1e-6).
                    let mut grad_opts = *opts;
                    grad_opts.atol = grad_opts.atol.max(1e-4);
                    compare_matrix(&format!("{prefix}{key}"), rm, cm, &grad_opts, diffs);
                } else if is_live_ml_num_hess && matches!(key.as_str(), "e(V)" | "e(V_modelbased)")
                {
                    let mut v_opts = *opts;
                    v_opts.rtol = v_opts.rtol.max(5e-4);
                    v_opts.atol = v_opts.atol.max(1e-5);
                    compare_matrix(&format!("{prefix}{key}"), rm, cm, &v_opts, diffs);
                } else {
                    compare_matrix(&format!("{prefix}{key}"), rm, cm, opts, diffs);
                }
            }
            (Some(rm), None) => {
                diffs.push(OracleDiff {
                    category: "missing_matrix".to_string(),
                    key: format!("{prefix}{key}"),
                    reference: format!("{}x{}", rm.rows, rm.cols),
                    candidate: "<absent>".to_string(),
                    detail: "matrix present in reference but absent in candidate".to_string(),
                });
            }
            (None, Some(cm)) => {
                diffs.push(OracleDiff {
                    category: "extra_matrix".to_string(),
                    key: format!("{prefix}{key}"),
                    reference: "<absent>".to_string(),
                    candidate: format!("{}x{}", cm.rows, cm.cols),
                    detail: "matrix absent in reference but present in candidate".to_string(),
                });
            }
            (None, None) => {}
        }
    }

    // Compare e(sample) when requested and command succeeded.
    if plan.check_e_sample && reference.observed_rc == 0 {
        match (&reference.sample, &candidate.sample) {
            (Some(rs), Some(cs)) => {
                if rs.len() != cs.len() {
                    diffs.push(OracleDiff {
                        category: "esample_len".to_string(),
                        key: format!("{prefix}e(sample)"),
                        reference: format!("len={}", rs.len()),
                        candidate: format!("len={}", cs.len()),
                        detail: "e(sample) length mismatch".to_string(),
                    });
                } else {
                    let mismatched: Vec<usize> = rs
                        .iter()
                        .zip(cs.iter())
                        .enumerate()
                        .filter_map(|(i, (a, b))| (a != b).then_some(i + 1))
                        .collect();
                    if !mismatched.is_empty() {
                        let ref_sum: usize = rs.iter().filter(|&&b| b).count();
                        let cand_sum: usize = cs.iter().filter(|&&b| b).count();
                        diffs.push(OracleDiff {
                            category: "esample_mismatch".to_string(),
                            key: format!("{prefix}e(sample)"),
                            reference: format!("sum={ref_sum}/{}", rs.len()),
                            candidate: format!("sum={cand_sum}/{}", cs.len()),
                            detail: format!(
                                "{} row(s) differ (first obs: {:?})",
                                mismatched.len(),
                                &mismatched[..mismatched.len().min(5)]
                            ),
                        });
                    }
                }
            }
            (Some(rs), None) => {
                diffs.push(OracleDiff {
                    category: "esample_missing".to_string(),
                    key: format!("{prefix}e(sample)"),
                    reference: format!("len={}", rs.len()),
                    candidate: "<absent>".to_string(),
                    detail: "e(sample) present in reference but absent in candidate".to_string(),
                });
            }
            (None, Some(cs)) => {
                diffs.push(OracleDiff {
                    category: "esample_extra".to_string(),
                    key: format!("{prefix}e(sample)"),
                    reference: "<absent>".to_string(),
                    candidate: format!("len={}", cs.len()),
                    detail: "e(sample) absent in reference but present in candidate".to_string(),
                });
            }
            (None, None) => {}
        }
    }

    // Compare dataset / generated variables when requested and command succeeded.
    if plan.check_dataset && reference.observed_rc == 0 {
        match (&reference.dataset, &candidate.dataset) {
            (Some(rd), Some(cd)) => compare_datasets(prefix, rd, cd, opts, diffs),
            (Some(rd), None) => {
                diffs.push(OracleDiff {
                    category: "dataset_missing".to_string(),
                    key: format!("{prefix}dataset"),
                    reference: format!("{} obs x {} vars", rd.n_obs, rd.columns.len()),
                    candidate: "<absent>".to_string(),
                    detail: "dataset snapshot missing in candidate".to_string(),
                });
            }
            (None, Some(cd)) => {
                diffs.push(OracleDiff {
                    category: "dataset_extra".to_string(),
                    key: format!("{prefix}dataset"),
                    reference: "<absent>".to_string(),
                    candidate: format!("{} obs x {} vars", cd.n_obs, cd.columns.len()),
                    detail: "dataset snapshot missing in reference".to_string(),
                });
            }
            (None, None) => {}
        }
    }

    // Compare follow-up checkpoint (e.g., savefirst restored estimates or _b/_se probes).
    match (&reference.follow_up, &candidate.follow_up) {
        (Some(rf), Some(cf)) => {
            let sub_prefix = if prefix.is_empty() {
                "followup:".to_string()
            } else {
                format!("{prefix}followup:")
            };
            compare_inner(&sub_prefix, rf, cf, plan, opts, diffs);
        }
        (Some(_), None) | (None, Some(_)) => {
            diffs.push(OracleDiff {
                category: "followup_presence".to_string(),
                key: format!("{prefix}followup"),
                reference: reference.follow_up.is_some().to_string(),
                candidate: candidate.follow_up.is_some().to_string(),
                detail: "follow-up checkpoint presence mismatch".to_string(),
            });
        }
        (None, None) => {}
    }
}

fn compare_scalar_value(
    key: &str,
    rv: &ScalarValue,
    cv: &ScalarValue,
    opts: &CompareOptions,
    diffs: &mut Vec<OracleDiff>,
) {
    match (rv, cv) {
        (ScalarValue::Float(a), ScalarValue::Float(b)) => {
            if !floats_close(*a, *b, opts.rtol, opts.atol) {
                let abs_err = (a - b).abs();
                let rel_err = abs_err / a.abs().max(b.abs()).max(1e-300);
                diffs.push(OracleDiff {
                    category: "scalar_value".to_string(),
                    key: key.to_string(),
                    reference: format!("{a}"),
                    candidate: format!("{b}"),
                    detail: format!("abs_err={abs_err:.3e} rel_err={rel_err:.3e}"),
                });
            }
        }
        (ScalarValue::Missing(a), ScalarValue::Missing(b)) => {
            if a != b {
                diffs.push(OracleDiff {
                    category: "scalar_missing_tag".to_string(),
                    key: key.to_string(),
                    reference: a.to_string(),
                    candidate: b.to_string(),
                    detail: "extended missing tag mismatch".to_string(),
                });
            }
        }
        (ScalarValue::String(a), ScalarValue::String(b)) => {
            let ascii_encoding_equiv = opts.allow_ascii_encoding_equiv
                && opts.is_live_mode
                && !opts.strict_macros
                && (key == "r(encoding)" || key.ends_with(":r(encoding)"))
                && is_ascii_compatible_encoding(a)
                && is_ascii_compatible_encoding(b);
            if a != b && !ascii_encoding_equiv {
                diffs.push(OracleDiff {
                    category: "macro_value".to_string(),
                    key: key.to_string(),
                    reference: format!("{a:?}"),
                    candidate: format!("{b:?}"),
                    detail: "string macro mismatch".to_string(),
                });
            }
        }
        _ => {
            diffs.push(OracleDiff {
                category: "scalar_kind".to_string(),
                key: key.to_string(),
                reference: rv.to_string(),
                candidate: cv.to_string(),
                detail: "scalar value kind mismatch".to_string(),
            });
        }
    }
}

fn is_ascii_compatible_encoding(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "utf-8"
            | "utf8"
            | "iso-8859-1"
            | "iso-8859-2"
            | "iso-8859-9"
            | "iso-8859-15"
            | "windows-1252"
            | "us-ascii"
            | "ascii"
    )
}

fn compare_matrix(
    key: &str,
    rm: &StripedMatrix,
    cm: &StripedMatrix,
    opts: &CompareOptions,
    diffs: &mut Vec<OracleDiff>,
) {
    if rm.rows != cm.rows || rm.cols != cm.cols {
        diffs.push(OracleDiff {
            category: "matrix_shape".to_string(),
            key: key.to_string(),
            reference: format!("{}x{}", rm.rows, rm.cols),
            candidate: format!("{}x{}", cm.rows, cm.cols),
            detail: "matrix dimensions differ".to_string(),
        });
        return;
    }
    if rm.col_stripes != cm.col_stripes {
        diffs.push(OracleDiff {
            category: "matrix_colstripes".to_string(),
            key: key.to_string(),
            reference: format!("{:?}", rm.col_stripes),
            candidate: format!("{:?}", cm.col_stripes),
            detail: "column stripe names differ".to_string(),
        });
    }
    if rm.row_stripes != cm.row_stripes {
        diffs.push(OracleDiff {
            category: "matrix_rowstripes".to_string(),
            key: key.to_string(),
            reference: format!("{:?}", rm.row_stripes),
            candidate: format!("{:?}", cm.row_stripes),
            detail: "row stripe names differ".to_string(),
        });
    }

    let mut worst_numeric: Option<(usize, usize, f64, f64, f64)> = None;
    let mut cell_mismatch_count = 0usize;
    let mut first_tag_mismatch: Option<(usize, usize, NumericCell, NumericCell)> = None;

    for r in 0..rm.rows {
        for c in 0..rm.cols {
            let idx = r * rm.cols + c;
            let rc_val = rm.values.get(idx).copied();
            let cc_val = cm.values.get(idx).copied();
            match (rc_val, cc_val) {
                (Some(NumericCell::Finite(a)), Some(NumericCell::Finite(b))) => {
                    if !floats_close(a, b, opts.rtol, opts.atol) {
                        cell_mismatch_count += 1;
                        let err = (a - b).abs();
                        if worst_numeric.is_none_or(|w| err > w.4) {
                            worst_numeric = Some((r, c, a, b, err));
                        }
                    }
                }
                (Some(NumericCell::Missing(a)), Some(NumericCell::Missing(b))) => {
                    if a != b {
                        cell_mismatch_count += 1;
                        if first_tag_mismatch.is_none() {
                            first_tag_mismatch =
                                Some((r, c, NumericCell::Missing(a), NumericCell::Missing(b)));
                        }
                    }
                }
                (Some(a), Some(b)) => {
                    cell_mismatch_count += 1;
                    if first_tag_mismatch.is_none() {
                        first_tag_mismatch = Some((r, c, a, b));
                    }
                }
                _ => {
                    cell_mismatch_count += 1;
                }
            }
        }
    }

    if let Some((r, c, a, b)) = first_tag_mismatch {
        diffs.push(OracleDiff {
            category: "matrix_missing_tag".to_string(),
            key: key.to_string(),
            reference: format!("[{r},{c}]={a}"),
            candidate: format!("[{r},{c}]={b}"),
            detail: format!("{cell_mismatch_count} mismatched cell(s)"),
        });
    }
    if let Some((r, c, a, b, abs_err)) = worst_numeric {
        let rel_err = abs_err / a.abs().max(b.abs()).max(1e-300);
        let col_label = rm
            .col_stripes
            .get(c)
            .map(|(eq, nm)| {
                if eq.is_empty() {
                    nm.clone()
                } else {
                    format!("{eq}:{nm}")
                }
            })
            .unwrap_or_else(|| format!("col{c}"));
        diffs.push(OracleDiff {
            category: "matrix_value".to_string(),
            key: key.to_string(),
            reference: format!("[{r},{col_label}]={a}"),
            candidate: format!("[{r},{col_label}]={b}"),
            detail: format!(
                "{cell_mismatch_count} cell(s) differ; worst abs_err={abs_err:.3e} rel_err={rel_err:.3e}"
            ),
        });
    }
}

fn compare_datasets(
    prefix: &str,
    rd: &DatasetOracleSummary,
    cd: &DatasetOracleSummary,
    opts: &CompareOptions,
    diffs: &mut Vec<OracleDiff>,
) {
    if rd.n_obs != cd.n_obs {
        diffs.push(OracleDiff {
            category: "dataset_nobs".to_string(),
            key: format!("{prefix}dataset.n_obs"),
            reference: rd.n_obs.to_string(),
            candidate: cd.n_obs.to_string(),
            detail: "observation count mismatch".to_string(),
        });
        return;
    }

    let r_cols: BTreeMap<&str, &ColumnOracle> =
        rd.columns.iter().map(|c| (c.name.as_str(), c)).collect();
    let c_cols: BTreeMap<&str, &ColumnOracle> =
        cd.columns.iter().map(|c| (c.name.as_str(), c)).collect();

    let all_names: BTreeSet<&str> = r_cols.keys().chain(c_cols.keys()).copied().collect();
    for name in all_names {
        match (r_cols.get(name), c_cols.get(name)) {
            (Some(rc), Some(cc)) => {
                if rc.is_string != cc.is_string {
                    diffs.push(OracleDiff {
                        category: "dataset_col_type".to_string(),
                        key: format!("{prefix}var:{name}"),
                        reference: if rc.is_string { "string" } else { "numeric" }.to_string(),
                        candidate: if cc.is_string { "string" } else { "numeric" }.to_string(),
                        detail: "column numeric/string kind mismatch".to_string(),
                    });
                    continue;
                }
                if rc.missing_tag_digest != cc.missing_tag_digest {
                    let first_row = rc.cells.iter().zip(cc.cells.iter()).enumerate().find(
                        |(_, (a, b))| match (a, b) {
                            (OracleCell::Finite(_), OracleCell::Finite(_))
                            | (OracleCell::Str(_), OracleCell::Str(_)) => false,
                            (OracleCell::Missing(ta), OracleCell::Missing(tb)) => ta != tb,
                            _ => true,
                        },
                    );
                    if let Some((row, (a, b))) = first_row {
                        diffs.push(OracleDiff {
                            category: "dataset_missing_tag".to_string(),
                            key: format!("{prefix}var:{name}"),
                            reference: format!("obs {} = {a}", row + 1),
                            candidate: format!("obs {} = {b}", row + 1),
                            detail: "missing value or extended missing tag (.a..z) mismatch"
                                .to_string(),
                        });
                    }
                    continue;
                }
                let mut mismatch_count = 0usize;
                let mut first_mismatch: Option<(usize, String, String)> = None;
                for (row, (a, b)) in rc.cells.iter().zip(cc.cells.iter()).enumerate() {
                    let ok = match (a, b) {
                        (OracleCell::Finite(x), OracleCell::Finite(y)) => {
                            floats_close(*x, *y, opts.rtol, opts.atol)
                        }
                        (OracleCell::Missing(x), OracleCell::Missing(y)) => x == y,
                        (OracleCell::Str(x), OracleCell::Str(y)) => x == y,
                        _ => false,
                    };
                    if !ok {
                        mismatch_count += 1;
                        if first_mismatch.is_none() {
                            first_mismatch = Some((row + 1, a.to_string(), b.to_string()));
                        }
                    }
                }
                if let Some((obs, rs, cs)) = first_mismatch {
                    diffs.push(OracleDiff {
                        category: "dataset_value".to_string(),
                        key: format!("{prefix}var:{name}"),
                        reference: format!("obs {obs} = {rs}"),
                        candidate: format!("obs {obs} = {cs}"),
                        detail: format!("{mismatch_count} obs differ"),
                    });
                }
            }
            (Some(_), None) => {
                diffs.push(OracleDiff {
                    category: "dataset_missing_var".to_string(),
                    key: format!("{prefix}var:{name}"),
                    reference: "present".to_string(),
                    candidate: "<absent>".to_string(),
                    detail: "variable present in reference dataset but absent in candidate"
                        .to_string(),
                });
            }
            (None, Some(_)) => {
                diffs.push(OracleDiff {
                    category: "dataset_extra_var".to_string(),
                    key: format!("{prefix}var:{name}"),
                    reference: "<absent>".to_string(),
                    candidate: "present".to_string(),
                    detail: "variable absent in reference dataset but present in candidate"
                        .to_string(),
                });
            }
            (None, None) => {}
        }
    }
}

/// Deterministic structural failure signature for clustering root causes across fuzz cases.
#[must_use]
pub fn compute_failure_signature(diffs: &[OracleDiff], plan: &OraclePlan) -> String {
    let Some(first) = diffs.first() else {
        return "none".to_string();
    };
    let tag = if plan.known_stata_ols_1e8_cancellation {
        "[known_stata_1e8_ols] "
    } else {
        ""
    };
    if first.category == "rc_mismatch" {
        return format!(
            "{tag}rc_mismatch:{}_vs_{}",
            first.reference, first.candidate
        );
    }
    let mut keys: Vec<String> = diffs
        .iter()
        .take(3)
        .map(|d| format!("{}:{}", d.category, d.key))
        .collect();
    keys.sort();
    keys.dedup();
    format!("{tag}{}", keys.join("+"))
}
