use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::Path;

use crate::schema::{
    CapturedObservation, CapturedRun, CellValue, DatasetSnapshot, DiffCase, NumericCell,
    OutputDecoder, ScalarValue, StripedMatrix, VariableSnapshot,
};

/// Single structured mismatch reported by the parity comparator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParityMismatch {
    pub path: String,
    pub message: String,
}

impl fmt::Display for ParityMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.message)
    }
}

/// Aggregated diff report returned when parity fails.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParityReport {
    pub case_id: String,
    pub mismatches: Vec<ParityMismatch>,
}

impl ParityReport {
    #[must_use]
    pub fn is_ok(&self) -> bool {
        self.mismatches.is_empty()
    }
}

impl fmt::Display for ParityReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "parity failed for case {:?} ({} mismatch{}):",
            self.case_id,
            self.mismatches.len(),
            if self.mismatches.len() == 1 { "" } else { "es" }
        )?;
        for m in &self.mismatches {
            writeln!(f, "  - {m}")?;
        }
        Ok(())
    }
}

impl std::error::Error for ParityReport {}

/// Strictly compare reference (`expected`) and candidate (`actual`) observations
/// against a `DiffCase`'s declared contract.
///
/// The full case contract is validated first (`DiffCase::validate`), and only a case with
/// EXACTLY one observation checkpoint can be compared here: a multi-checkpoint case, or any
/// script carrying more than one observation marker, is rejected even when handed two
/// identical observations (a single observation cannot satisfy several checkpoints plus the
/// EOF contract); use [`compare_runs`].
pub fn compare_observations(
    case: &DiffCase,
    reference: &CapturedObservation,
    candidate: &CapturedObservation,
) -> Result<(), ParityReport> {
    let reject = |path: &str, message: String| ParityReport {
        case_id: case.case_id.clone(),
        mismatches: vec![ParityMismatch {
            path: path.to_string(),
            message,
        }],
    };
    if let Err(err) = case.validate() {
        return Err(reject("case", format!("invalid differential case: {err}")));
    }
    if case.multi_checkpoint {
        return Err(reject(
            "case.multi_checkpoint",
            "multi-checkpoint case cannot be compared as a single observation; use compare_runs"
                .to_string(),
        ));
    }
    match case.expected_checkpoint_count() {
        Ok(1) => {}
        Ok(count) => {
            return Err(reject(
                "case.observation_marker",
                format!(
                    "single-observation comparison requires exactly one observation marker (found {count}); use compare_runs"
                ),
            ));
        }
        Err(err) => return Err(reject("case.observation_marker", err)),
    }
    // The single checkpoint's expected `_rc` is checkpoint 0's (a one-marker case declaring
    // `checkpoint_expected_rcs([198])` expects r(198), not the case-level default).
    let expected_rc = case.expected_rc_for_checkpoint(0);
    if expected_rc == case.expected_rc {
        compare_observation_contract(case, reference, candidate)
    } else {
        let mut view = case.comparator_view();
        view.expected_rc = expected_rc;
        compare_observation_contract(&view, reference, candidate)
    }
}

fn compare_observation_contract(
    case: &DiffCase,
    reference: &CapturedObservation,
    candidate: &CapturedObservation,
) -> Result<(), ParityReport> {
    let mut mismatches = Vec::new();

    if !reference.completed {
        mismatches.push(ParityMismatch {
            path: "reference.completed".to_string(),
            message: "reference observation did not record terminal completion marker".to_string(),
        });
    }
    if !candidate.completed {
        mismatches.push(ParityMismatch {
            path: "candidate.completed".to_string(),
            message: "candidate observation did not record terminal completion marker".to_string(),
        });
    }

    // Both engines MUST match `case.expected_rc` — never merely each other.
    if reference.observed_rc != case.expected_rc {
        mismatches.push(ParityMismatch {
            path: "reference.observed_rc".to_string(),
            message: format!(
                "expected_rc={} but reference observed_rc={}",
                case.expected_rc, reference.observed_rc
            ),
        });
    }
    if candidate.observed_rc != case.expected_rc {
        mismatches.push(ParityMismatch {
            path: "candidate.observed_rc".to_string(),
            message: format!(
                "expected_rc={} but candidate observed_rc={}",
                case.expected_rc, candidate.observed_rc
            ),
        });
    }
    if reference.observed_rc != candidate.observed_rc {
        mismatches.push(ParityMismatch {
            path: "observed_rc".to_string(),
            message: format!(
                "reference observed_rc={} != candidate observed_rc={}",
                reference.observed_rc, candidate.observed_rc
            ),
        });
    }

    compare_scalars(case, reference, candidate, &mut mismatches);
    compare_matrices(case, reference, candidate, &mut mismatches);

    // A row-order-invariant dataset pairs e(sample) with its row exactly like tie groups do.
    let joint_tie_sample = case.compare_dataset
        && (case.row_order_invariant_dataset
            || case
                .unordered_tie_keys
                .as_deref()
                .or_else(|| {
                    reference
                        .dataset
                        .as_ref()
                        .and_then(|d| d.unordered_tie_keys.as_deref())
                })
                .is_some());

    if !joint_tie_sample {
        compare_sample(case, reference, candidate, &mut mismatches);
    }

    if case.compare_dataset {
        compare_datasets(
            case,
            reference,
            candidate,
            joint_tie_sample,
            &mut mismatches,
        );
    }

    if case.compare_stdout {
        let ref_out = normalize_newlines(&reference.stdout);
        let cand_out = normalize_newlines(&candidate.stdout);
        if ref_out != cand_out {
            mismatches.push(ParityMismatch {
                path: "stdout".to_string(),
                message: format!(
                    "stdout mismatch:\n  reference: {ref_out:?}\n  candidate: {cand_out:?}"
                ),
            });
        }
    }

    compare_output_files(case, reference, candidate, &mut mismatches);

    if mismatches.is_empty() {
        Ok(())
    } else {
        Err(ParityReport {
            case_id: case.case_id.clone(),
            mismatches,
        })
    }
}

fn compare_scalars(
    case: &DiffCase,
    reference: &CapturedObservation,
    candidate: &CapturedObservation,
    mismatches: &mut Vec<ParityMismatch>,
) {
    let mut all_keys: BTreeSet<&str> = BTreeSet::new();
    for k in reference.scalars.keys() {
        all_keys.insert(k.as_str());
    }
    for k in candidate.scalars.keys() {
        all_keys.insert(k.as_str());
    }
    if case.enforces_required_observables() {
        for k in &case.required_scalars {
            all_keys.insert(k.as_str());
        }
    }

    for key in &case.absent_scalars {
        for (label, obs) in [("reference", reference), ("candidate", candidate)] {
            if let Some(value) = obs.scalars.get(key) {
                mismatches.push(ParityMismatch {
                    path: format!("scalars[{key}]"),
                    message: format!("declared absent but present in {label} ({value})"),
                });
            }
        }
    }

    for key in all_keys {
        if case.absent_scalars.iter().any(|k| k == key) {
            continue;
        }
        let ref_val = reference.scalars.get(key);
        let cand_val = candidate.scalars.get(key);
        let is_required =
            case.enforces_required_observables() && case.required_scalars.iter().any(|k| k == key);
        let path = format!("scalars[{key}]");

        match (ref_val, cand_val) {
            (None, None) => {
                if is_required {
                    mismatches.push(ParityMismatch {
                        path,
                        message: "required scalar absent in both reference and candidate"
                            .to_string(),
                    });
                }
            }
            (Some(r), None) => {
                mismatches.push(ParityMismatch {
                    path,
                    message: format!("present in reference ({r}) but absent in candidate"),
                });
            }
            (None, Some(c)) => {
                mismatches.push(ParityMismatch {
                    path,
                    message: format!("absent in reference but present in candidate ({c})"),
                });
            }
            (Some(r), Some(c)) => match (r, c) {
                (ScalarValue::Missing(rt), ScalarValue::Missing(ct)) => {
                    if rt != ct {
                        mismatches.push(ParityMismatch {
                            path,
                            message: format!(
                                "missing tag mismatch: reference={rt} vs candidate={ct}"
                            ),
                        });
                    }
                }
                (ScalarValue::String(rs), ScalarValue::String(cs)) => {
                    if rs != cs {
                        mismatches.push(ParityMismatch {
                            path,
                            message: format!(
                                "string mismatch: reference={rs:?} vs candidate={cs:?}"
                            ),
                        });
                    }
                }
                (ScalarValue::Float(rf), ScalarValue::Float(cf)) => {
                    if let Err(msg) = compare_finite_f64(*rf, *cf, case.abs_tol, case.rel_tol) {
                        mismatches.push(ParityMismatch { path, message: msg });
                    }
                }
                _ => {
                    mismatches.push(ParityMismatch {
                        path,
                        message: format!("value kind mismatch: reference={r} vs candidate={c}"),
                    });
                }
            },
        }
    }
}

fn compare_matrices(
    case: &DiffCase,
    reference: &CapturedObservation,
    candidate: &CapturedObservation,
    mismatches: &mut Vec<ParityMismatch>,
) {
    let mut all_names: BTreeSet<&str> = BTreeSet::new();
    for k in reference.matrices.keys() {
        all_names.insert(k.as_str());
    }
    for k in candidate.matrices.keys() {
        all_names.insert(k.as_str());
    }
    if case.enforces_required_observables() {
        for k in &case.required_matrices {
            all_names.insert(k.as_str());
        }
    }

    for name in &case.absent_matrices {
        for (label, obs) in [("reference", reference), ("candidate", candidate)] {
            if obs.matrices.contains_key(name) {
                mismatches.push(ParityMismatch {
                    path: format!("matrices[{name}]"),
                    message: format!("declared absent but present in {label}"),
                });
            }
        }
    }

    for name in all_names {
        if case.absent_matrices.iter().any(|k| k == name) {
            continue;
        }
        let ref_m = reference.matrices.get(name);
        let cand_m = candidate.matrices.get(name);
        let is_required = case.enforces_required_observables()
            && case.required_matrices.iter().any(|k| k == name);
        let path = format!("matrices[{name}]");

        match (ref_m, cand_m) {
            (None, None) => {
                if is_required {
                    mismatches.push(ParityMismatch {
                        path,
                        message: "required matrix absent in both reference and candidate"
                            .to_string(),
                    });
                }
            }
            (Some(_), None) => {
                mismatches.push(ParityMismatch {
                    path,
                    message: "present in reference but absent in candidate".to_string(),
                });
            }
            (None, Some(_)) => {
                mismatches.push(ParityMismatch {
                    path,
                    message: "absent in reference but present in candidate".to_string(),
                });
            }
            (Some(rm), Some(cm)) => {
                compare_striped_matrix(&path, rm, cm, case.abs_tol, case.rel_tol, mismatches);
            }
        }
    }
}

fn compare_striped_matrix(
    path: &str,
    rm: &StripedMatrix,
    cm: &StripedMatrix,
    abs_tol: f64,
    rel_tol: f64,
    mismatches: &mut Vec<ParityMismatch>,
) {
    if let Err(err) = rm.validate_shape() {
        mismatches.push(ParityMismatch {
            path: format!("{path}.reference_shape"),
            message: err,
        });
        return;
    }
    if let Err(err) = cm.validate_shape() {
        mismatches.push(ParityMismatch {
            path: format!("{path}.candidate_shape"),
            message: err,
        });
        return;
    }
    if rm.rows != cm.rows || rm.cols != cm.cols {
        mismatches.push(ParityMismatch {
            path: format!("{path}.dims"),
            message: format!(
                "dimension mismatch: reference={}x{} vs candidate={}x{}",
                rm.rows, rm.cols, cm.rows, cm.cols
            ),
        });
        return;
    }
    if rm.row_stripes != cm.row_stripes {
        mismatches.push(ParityMismatch {
            path: format!("{path}.row_stripes"),
            message: format!(
                "row stripe mismatch: reference={:?} vs candidate={:?}",
                rm.row_stripes, cm.row_stripes
            ),
        });
    }
    if rm.col_stripes != cm.col_stripes {
        mismatches.push(ParityMismatch {
            path: format!("{path}.col_stripes"),
            message: format!(
                "col stripe mismatch: reference={:?} vs candidate={:?}",
                rm.col_stripes, cm.col_stripes
            ),
        });
    }
    if rm.row_stripes != cm.row_stripes || rm.col_stripes != cm.col_stripes {
        return;
    }

    for r in 0..rm.rows {
        for c in 0..rm.cols {
            let idx = r * rm.cols + c;
            let rv = rm.values[idx];
            let cv = cm.values[idx];
            let row_stripe = format_stripe(&rm.row_stripes[r]);
            let col_stripe = format_stripe(&rm.col_stripes[c]);
            let cell_path = format!("{path}[{r}:{row_stripe}, {c}:{col_stripe}]");
            compare_numeric_cell(&cell_path, rv, cv, false, abs_tol, rel_tol, mismatches);
        }
    }
}

fn format_stripe(stripe: &(String, String)) -> String {
    if stripe.0.is_empty() {
        stripe.1.clone()
    } else {
        format!("{}:{}", stripe.0, stripe.1)
    }
}

fn compare_sample(
    case: &DiffCase,
    reference: &CapturedObservation,
    candidate: &CapturedObservation,
    mismatches: &mut Vec<ParityMismatch>,
) {
    match (&reference.sample, &candidate.sample) {
        (None, None) => {
            if case.require_sample && case.enforces_required_observables() {
                mismatches.push(ParityMismatch {
                    path: "e(sample)".to_string(),
                    message: "required e(sample) mask absent in both reference and candidate"
                        .to_string(),
                });
            }
        }
        (Some(_), None) => {
            mismatches.push(ParityMismatch {
                path: "e(sample)".to_string(),
                message: "present in reference but absent in candidate".to_string(),
            });
        }
        (None, Some(_)) => {
            mismatches.push(ParityMismatch {
                path: "e(sample)".to_string(),
                message: "absent in reference but present in candidate".to_string(),
            });
        }
        (Some(rs), Some(cs)) => {
            if rs.len() != cs.len() {
                mismatches.push(ParityMismatch {
                    path: "e(sample).len".to_string(),
                    message: format!(
                        "length mismatch: reference={} vs candidate={}",
                        rs.len(),
                        cs.len()
                    ),
                });
                return;
            }
            let diff_indices: Vec<usize> = rs
                .iter()
                .zip(cs.iter())
                .enumerate()
                .filter_map(|(i, (a, b))| if a != b { Some(i) } else { None })
                .collect();
            if !diff_indices.is_empty() {
                let preview: Vec<String> = diff_indices
                    .iter()
                    .take(8)
                    .map(|&i| format!("obs {}: ref={} vs cand={}", i + 1, rs[i], cs[i]))
                    .collect();
                mismatches.push(ParityMismatch {
                    path: "e(sample)".to_string(),
                    message: format!(
                        "{} observation(s) differ (first: {})",
                        diff_indices.len(),
                        preview.join(", ")
                    ),
                });
            }
        }
    }
}

fn compare_datasets(
    case: &DiffCase,
    reference: &CapturedObservation,
    candidate: &CapturedObservation,
    joint_tie_sample: bool,
    mismatches: &mut Vec<ParityMismatch>,
) {
    match (&reference.dataset, &candidate.dataset) {
        (None, None) => {
            if case.enforces_required_observables() {
                mismatches.push(ParityMismatch {
                    path: "dataset".to_string(),
                    message: "compare_dataset=true but dataset absent in both engines".to_string(),
                });
            }
            if joint_tie_sample {
                compare_sample(case, reference, candidate, mismatches);
            }
        }
        (Some(_), None) => {
            mismatches.push(ParityMismatch {
                path: "dataset".to_string(),
                message: "dataset present in reference but absent in candidate".to_string(),
            });
            if joint_tie_sample {
                compare_sample(case, reference, candidate, mismatches);
            }
        }
        (None, Some(_)) => {
            mismatches.push(ParityMismatch {
                path: "dataset".to_string(),
                message: "dataset absent in reference but present in candidate".to_string(),
            });
            if joint_tie_sample {
                compare_sample(case, reference, candidate, mismatches);
            }
        }
        (Some(rd), Some(cd)) => {
            let sample_pair = if joint_tie_sample {
                validate_joint_sample_presence(case, reference, candidate, rd.n_obs, mismatches)
            } else {
                None
            };
            compare_dataset_snapshots(
                case,
                rd,
                cd,
                sample_pair,
                case.row_order_invariant_dataset,
                mismatches,
            );
        }
    }
}

fn validate_joint_sample_presence<'a>(
    case: &DiffCase,
    reference: &'a CapturedObservation,
    candidate: &'a CapturedObservation,
    n_obs: usize,
    mismatches: &mut Vec<ParityMismatch>,
) -> Option<(&'a [bool], &'a [bool])> {
    match (&reference.sample, &candidate.sample) {
        (None, None) => {
            if case.require_sample && case.enforces_required_observables() {
                mismatches.push(ParityMismatch {
                    path: "e(sample)".to_string(),
                    message: "required e(sample) mask absent in both reference and candidate"
                        .to_string(),
                });
            }
            None
        }
        (Some(_), None) => {
            mismatches.push(ParityMismatch {
                path: "e(sample)".to_string(),
                message: "present in reference but absent in candidate".to_string(),
            });
            None
        }
        (None, Some(_)) => {
            mismatches.push(ParityMismatch {
                path: "e(sample)".to_string(),
                message: "absent in reference but present in candidate".to_string(),
            });
            None
        }
        (Some(rs), Some(cs)) => {
            if rs.len() != cs.len() {
                mismatches.push(ParityMismatch {
                    path: "e(sample).len".to_string(),
                    message: format!(
                        "length mismatch: reference={} vs candidate={}",
                        rs.len(),
                        cs.len()
                    ),
                });
                return None;
            }
            if rs.len() != n_obs {
                mismatches.push(ParityMismatch {
                    path: "e(sample).len".to_string(),
                    message: format!("e(sample) len {} != dataset n_obs {}", rs.len(), n_obs),
                });
                return None;
            }
            Some((rs.as_slice(), cs.as_slice()))
        }
    }
}

/// Compare two dataset snapshots: metadata (labels, value labels, characteristics, sort keys,
/// observation count, variable names / storage types / labels / formats in order) always
/// exactly; values row by row, by declared unordered tie groups, or — with `row_multiset` — as
/// a 1-to-1 multiset of whole rows (see [`match_row_multisets`]).
fn compare_dataset_snapshots(
    case: &DiffCase,
    rd: &DatasetSnapshot,
    cd: &DatasetSnapshot,
    sample_pair: Option<(&[bool], &[bool])>,
    row_multiset: bool,
    mismatches: &mut Vec<ParityMismatch>,
) {
    if rd.dataset_label != cd.dataset_label {
        mismatches.push(ParityMismatch {
            path: "dataset.dataset_label".to_string(),
            message: format!(
                "dataset label mismatch: reference={:?} vs candidate={:?}",
                rd.dataset_label, cd.dataset_label
            ),
        });
    }

    if rd.value_labels != cd.value_labels {
        mismatches.push(ParityMismatch {
            path: "dataset.value_labels".to_string(),
            message: format!(
                "value_labels mismatch: reference={:?} vs candidate={:?}",
                rd.value_labels, cd.value_labels
            ),
        });
    }

    compare_characteristics(&rd.characteristics, &cd.characteristics, mismatches);

    if rd.sort_keys != cd.sort_keys {
        mismatches.push(ParityMismatch {
            path: "dataset.sort_keys".to_string(),
            message: format!(
                "sort_keys mismatch: reference={:?} vs candidate={:?}",
                rd.sort_keys, cd.sort_keys
            ),
        });
    }

    if rd.n_obs != cd.n_obs {
        mismatches.push(ParityMismatch {
            path: "dataset.n_obs".to_string(),
            message: format!(
                "observation count mismatch: reference={} vs candidate={}",
                rd.n_obs, cd.n_obs
            ),
        });
    }

    if rd.variables.len() != cd.variables.len() {
        let r_names: Vec<&str> = rd.variables.iter().map(|v| v.name.as_str()).collect();
        let c_names: Vec<&str> = cd.variables.iter().map(|v| v.name.as_str()).collect();
        mismatches.push(ParityMismatch {
            path: "dataset.variables".to_string(),
            message: format!(
                "variable count mismatch: reference={r_names:?} vs candidate={c_names:?}"
            ),
        });
        return;
    }

    let mut schema_ok = rd.n_obs == cd.n_obs;
    for (col_idx, (rv, cv)) in rd.variables.iter().zip(cd.variables.iter()).enumerate() {
        let vpath = format!("dataset.variables[{col_idx}:{}]", rv.name);
        if rv.name != cv.name {
            mismatches.push(ParityMismatch {
                path: format!("{vpath}.name"),
                message: format!(
                    "variable name mismatch at position {col_idx}: reference={:?} vs candidate={:?}",
                    rv.name, cv.name
                ),
            });
            schema_ok = false;
        }
        if rv.storage_type != cv.storage_type {
            mismatches.push(ParityMismatch {
                path: format!("{vpath}.storage_type"),
                message: format!(
                    "storage type mismatch: reference={} vs candidate={}",
                    rv.storage_type, cv.storage_type
                ),
            });
            schema_ok = false;
        }
        if rv.label != cv.label {
            mismatches.push(ParityMismatch {
                path: format!("{vpath}.label"),
                message: format!(
                    "variable label mismatch: reference={:?} vs candidate={:?}",
                    rv.label, cv.label
                ),
            });
        }
        if rv.display_format != cv.display_format {
            mismatches.push(ParityMismatch {
                path: format!("{vpath}.display_format"),
                message: format!(
                    "display format mismatch: reference={:?} vs candidate={:?}",
                    rv.display_format, cv.display_format
                ),
            });
        }
        if rv.value_label_name != cv.value_label_name {
            mismatches.push(ParityMismatch {
                path: format!("{vpath}.value_label_name"),
                message: format!(
                    "value label attachment mismatch: reference={:?} vs candidate={:?}",
                    rv.value_label_name, cv.value_label_name
                ),
            });
        }
        if rv.values.len() != rd.n_obs {
            mismatches.push(ParityMismatch {
                path: format!("{vpath}.reference_len"),
                message: format!(
                    "reference values len {} != n_obs {}",
                    rv.values.len(),
                    rd.n_obs
                ),
            });
            schema_ok = false;
        }
        if cv.values.len() != cd.n_obs {
            mismatches.push(ParityMismatch {
                path: format!("{vpath}.candidate_len"),
                message: format!(
                    "candidate values len {} != n_obs {}",
                    cv.values.len(),
                    cd.n_obs
                ),
            });
            schema_ok = false;
        }
    }

    if !schema_ok {
        return;
    }

    let tie_keys = case
        .unordered_tie_keys
        .as_deref()
        .or(rd.unordered_tie_keys.as_deref());

    if row_multiset {
        compare_dataset_row_multiset(rd, cd, sample_pair, case, mismatches);
    } else if let Some(keys) = tie_keys {
        compare_dataset_rows_with_unordered_ties(
            rd,
            cd,
            keys,
            sample_pair,
            case.abs_tol,
            case.rel_tol,
            mismatches,
        );
    } else {
        for (rv, cv) in rd.variables.iter().zip(cd.variables.iter()) {
            compare_variable_values(rv, cv, case.abs_tol, case.rel_tol, mismatches);
        }
    }
}

fn compare_characteristics(
    r_chars: &std::collections::BTreeMap<(String, String), String>,
    c_chars: &std::collections::BTreeMap<(String, String), String>,
    mismatches: &mut Vec<ParityMismatch>,
) {
    let mut all_keys: BTreeSet<&(String, String)> = BTreeSet::new();
    for k in r_chars.keys() {
        all_keys.insert(k);
    }
    for k in c_chars.keys() {
        all_keys.insert(k);
    }

    for key in all_keys {
        let path = format!("dataset.characteristics[{}[{}]]", key.0, key.1);
        match (r_chars.get(key), c_chars.get(key)) {
            (Some(rv), Some(cv)) if rv == cv => {}
            (Some(rv), Some(cv)) => {
                mismatches.push(ParityMismatch {
                    path,
                    message: format!("value mismatch: reference={rv:?} vs candidate={cv:?}"),
                });
            }
            (Some(rv), None) => {
                mismatches.push(ParityMismatch {
                    path,
                    message: format!("present in reference ({rv:?}) but absent in candidate"),
                });
            }
            (None, Some(cv)) => {
                mismatches.push(ParityMismatch {
                    path,
                    message: format!("absent in reference but present in candidate ({cv:?})"),
                });
            }
            (None, None) => unreachable!(),
        }
    }
}

fn compare_variable_values(
    rv: &VariableSnapshot,
    cv: &VariableSnapshot,
    abs_tol: f64,
    rel_tol: f64,
    mismatches: &mut Vec<ParityMismatch>,
) {
    let exact_int = rv.storage_type.is_integer();
    for row in 0..rv.values.len() {
        let cell_path = format!("dataset.var[{}][obs {}]", rv.name, row + 1);
        compare_cell_value(
            &cell_path,
            &rv.values[row],
            &cv.values[row],
            exact_int,
            abs_tol,
            rel_tol,
            mismatches,
        );
    }
}

fn compare_dataset_rows_with_unordered_ties(
    rd: &DatasetSnapshot,
    cd: &DatasetSnapshot,
    keys: &[String],
    sample_pair: Option<(&[bool], &[bool])>,
    abs_tol: f64,
    rel_tol: f64,
    mismatches: &mut Vec<ParityMismatch>,
) {
    let mut key_cols = Vec::with_capacity(keys.len());
    for key in keys {
        match rd.variables.iter().position(|v| &v.name == key) {
            Some(idx) => key_cols.push(idx),
            None => {
                mismatches.push(ParityMismatch {
                    path: "dataset.unordered_tie_keys".to_string(),
                    message: format!("declared tie key variable {key:?} not found in dataset"),
                });
                return;
            }
        }
    }

    // 1. Key columns MUST agree at every row index.
    let mut key_mismatch = false;
    for &col in &key_cols {
        let rv = &rd.variables[col];
        let cv = &cd.variables[col];
        let before = mismatches.len();
        compare_variable_values(rv, cv, abs_tol, rel_tol, mismatches);
        if mismatches.len() > before {
            key_mismatch = true;
        }
    }
    if key_mismatch {
        return;
    }

    // 2. Partition rows into contiguous tie groups on `key_cols` and compare each tie group
    //    canonically sorted across all columns + paired e(sample) indicator.
    let n = rd.n_obs;
    let mut start = 0usize;
    while start < n {
        let mut end = start + 1;
        while end < n && rows_equal_on_cols(rd, start, end, &key_cols) {
            end += 1;
        }

        let mut r_indices: Vec<usize> = (start..end).collect();
        let mut c_indices: Vec<usize> = (start..end).collect();
        r_indices.sort_by(|&a, &b| {
            cmp_dataset_rows(rd, a, b).then_with(|| {
                sample_pair
                    .map(|(rs, _)| rs[a].cmp(&rs[b]))
                    .unwrap_or(Ordering::Equal)
            })
        });
        c_indices.sort_by(|&a, &b| {
            cmp_dataset_rows(cd, a, b).then_with(|| {
                sample_pair
                    .map(|(_, cs)| cs[a].cmp(&cs[b]))
                    .unwrap_or(Ordering::Equal)
            })
        });

        for (offset, (&ri, &ci)) in r_indices.iter().zip(c_indices.iter()).enumerate() {
            for (rv, cv) in rd.variables.iter().zip(cd.variables.iter()) {
                let exact_int = rv.storage_type.is_integer();
                let cell_path = format!(
                    "dataset.var[{}][tie_group {}..{}, member {}]",
                    rv.name,
                    start + 1,
                    end,
                    offset + 1
                );
                compare_cell_value(
                    &cell_path,
                    &rv.values[ri],
                    &cv.values[ci],
                    exact_int,
                    abs_tol,
                    rel_tol,
                    mismatches,
                );
            }
            if let Some((rs, cs)) = sample_pair
                && rs[ri] != cs[ci]
            {
                mismatches.push(ParityMismatch {
                    path: format!(
                        "e(sample)[tie_group {}..{}, member {}]",
                        start + 1,
                        end,
                        offset + 1
                    ),
                    message: format!(
                        "paired e(sample) mismatch on tied observation: reference={} vs candidate={}",
                        rs[ri], cs[ci]
                    ),
                });
            }
        }
        start = end;
    }
}

// ---------------------------------------------------------------------------------------------
// Row-order-invariant outputs: a 1-to-1 multiset match of whole rows
// ---------------------------------------------------------------------------------------------

/// One cell of a row prepared for the row multiset match.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum RowCell {
    /// Compared exactly: a kind byte plus the payload (strings, missing tags, integer-storage
    /// numbers, CSV text fields, the paired `e(sample)` indicator).
    Exact(Vec<u8>),
    /// A number compared within the tolerance: `order` is a total-order key of its `f64`
    /// (sorting only), `bits` the `f64` itself, and `literal` the written CSV literal (decided
    /// on its exact decimal, like [`compare_csv_bytes`]); `.dta` values carry no literal.
    Tolerant {
        order: u64,
        bits: u64,
        literal: Option<String>,
    },
}

impl RowCell {
    fn tolerant(value: f64, literal: Option<String>) -> Self {
        let value = if value == 0.0 { 0.0 } else { value };
        Self::Tolerant {
            order: f64_order_key(value),
            bits: value.to_bits(),
            literal,
        }
    }

    /// Whether the cell agrees with an exact copy of itself (a non-finite `.dta` float never
    /// agrees with anything, so a row holding one never pairs on exact equality).
    fn reflexive(&self) -> bool {
        match self {
            Self::Exact(_)
            | Self::Tolerant {
                literal: Some(_), ..
            } => true,
            Self::Tolerant {
                bits,
                literal: None,
                ..
            } => f64::from_bits(*bits).is_finite(),
        }
    }
}

/// Total-order key of an `f64` (`-inf < ... < -0 == +0 < ... < +inf`).
fn f64_order_key(value: f64) -> u64 {
    let bits = value.to_bits();
    if bits >> 63 == 1 {
        !bits
    } else {
        bits | (1 << 63)
    }
}

/// Whether two numeric CSV literals agree within `(abs_tol, rel_tol)` exactly as
/// [`compare_numeric_literals`] decides, with a sound `f64` fast rejection for clear drifts.
fn numeric_literals_within(
    a: f64,
    a_raw: &str,
    b: f64,
    b_raw: &str,
    abs_tol: f64,
    rel_tol: f64,
) -> bool {
    let scale = a.abs().max(b.abs());
    if a.is_finite() && b.is_finite() && scale > 1e-280 {
        let diff = (a - b).abs();
        let bound = abs_tol + rel_tol * scale;
        // Each parsed literal is within 2^-53 relative of its exact decimal, so a drift this far
        // past the bound is past it on the exact decimals too (the integer-literal and
        // zero-tolerance branches are only stricter).
        if diff.is_finite() && bound.is_finite() && diff > bound * (1.0 + 1e-9) + 1e-12 * scale {
            return false;
        }
    }
    compare_numeric_literals(a, a_raw, b, b_raw, abs_tol, rel_tol).is_ok()
}

/// Whether two cells of rows with EQUAL signatures agree (exact cells already equal).
fn row_cells_agree(a: &RowCell, b: &RowCell, abs_tol: f64, rel_tol: f64) -> bool {
    match (a, b) {
        (RowCell::Exact(x), RowCell::Exact(y)) => x == y,
        (
            RowCell::Tolerant {
                bits: ab,
                literal: Some(al),
                ..
            },
            RowCell::Tolerant {
                bits: bb,
                literal: Some(bl),
                ..
            },
        ) => numeric_literals_within(
            f64::from_bits(*ab),
            al,
            f64::from_bits(*bb),
            bl,
            abs_tol,
            rel_tol,
        ),
        (
            RowCell::Tolerant {
                bits: ab,
                literal: None,
                ..
            },
            RowCell::Tolerant {
                bits: bb,
                literal: None,
                ..
            },
        ) => finite_within(f64::from_bits(*ab), f64::from_bits(*bb), abs_tol, rel_tol),
        _ => false,
    }
}

fn rows_agree(a: &[RowCell], b: &[RowCell], abs_tol: f64, rel_tol: f64) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| row_cells_agree(x, y, abs_tol, rel_tol))
}

/// The exact (non-tolerant) part of a row: rows can only agree when their signatures are equal.
fn row_signature(row: &[RowCell]) -> Vec<Option<&[u8]>> {
    row.iter()
        .map(|cell| match cell {
            RowCell::Exact(payload) => Some(payload.as_slice()),
            RowCell::Tolerant { literal, .. } => {
                // CSV and `.dta` numbers never meet in one comparison; keep them apart anyway.
                if literal.is_some() {
                    Some(&b"#"[..])
                } else {
                    None
                }
            }
        })
        .collect()
}

/// Upper bound on row-pair evaluations of one multiset match (fails closed beyond it).
const ROW_MULTISET_PAIR_BUDGET: u64 = 50_000_000;

/// Outcome of [`match_row_multisets`]: rows (0-based) left without a partner by a MAXIMUM
/// 1-to-1 matching; both lists empty means the two row multisets agree.
#[derive(Debug, Default)]
struct RowMultisetOutcome {
    unmatched_reference: Vec<usize>,
    unmatched_candidate: Vec<usize>,
    budget_exhausted: bool,
}

/// Maximum 1-to-1 matching of reference rows to candidate rows where a pair matches when EVERY
/// cell agrees (exact cells equal, tolerant cells within `(abs_tol, rel_tol)`).
///
/// Rows are grouped by their exact signature; within a group, exact copies pair first, the
/// remaining rows pair along their sorted order where they agree, and the rest goes through
/// breadth-first augmenting paths over the agreement relation. Augmenting paths re-route earlier
/// pairs, so the result is a MAXIMUM matching whatever the seed pairing: tiny within-tolerance
/// differences that reorder near-equal rows can never misalign the match, and a changed,
/// duplicated or dropped row always leaves an unmatched row.
fn match_row_multisets(
    reference: &[Vec<RowCell>],
    candidate: &[Vec<RowCell>],
    abs_tol: f64,
    rel_tol: f64,
) -> RowMultisetOutcome {
    type Group = (Vec<usize>, Vec<usize>);
    let mut groups: std::collections::BTreeMap<Vec<Option<&[u8]>>, Group> =
        std::collections::BTreeMap::new();
    for (i, row) in reference.iter().enumerate() {
        groups.entry(row_signature(row)).or_default().0.push(i);
    }
    for (j, row) in candidate.iter().enumerate() {
        groups.entry(row_signature(row)).or_default().1.push(j);
    }
    let mut outcome = RowMultisetOutcome::default();
    let mut budget = ROW_MULTISET_PAIR_BUDGET;
    for (rs, cs) in groups.values() {
        if outcome.budget_exhausted {
            outcome.unmatched_reference.extend(rs);
            outcome.unmatched_candidate.extend(cs);
            continue;
        }
        let (free_r, free_c) = match_row_group(
            reference,
            candidate,
            rs,
            cs,
            (abs_tol, rel_tol),
            &mut budget,
            &mut outcome.budget_exhausted,
        );
        outcome.unmatched_reference.extend(free_r);
        outcome.unmatched_candidate.extend(free_c);
    }
    outcome.unmatched_reference.sort_unstable();
    outcome.unmatched_candidate.sort_unstable();
    outcome
}

/// Match one signature group; returns the unmatched reference / candidate rows (global indices).
fn match_row_group(
    reference: &[Vec<RowCell>],
    candidate: &[Vec<RowCell>],
    rs: &[usize],
    cs: &[usize],
    (abs_tol, rel_tol): (f64, f64),
    budget: &mut u64,
    exhausted: &mut bool,
) -> (Vec<usize>, Vec<usize>) {
    let r_row = |lr: usize| reference[rs[lr]].as_slice();
    let c_row = |lc: usize| candidate[cs[lc]].as_slice();
    let mut match_r: Vec<Option<usize>> = vec![None; rs.len()];
    let mut match_c: Vec<Option<usize>> = vec![None; cs.len()];
    fn pair(lr: usize, lc: usize, mr: &mut [Option<usize>], mc: &mut [Option<usize>]) {
        mr[lr] = Some(lc);
        mc[lc] = Some(lr);
    }

    // 1. Exact copies (a reflexive row agrees with its exact copy).
    let mut copies: std::collections::HashMap<&[RowCell], Vec<usize>> =
        std::collections::HashMap::new();
    for lc in (0..cs.len()).rev() {
        if c_row(lc).iter().all(RowCell::reflexive) {
            copies.entry(c_row(lc)).or_default().push(lc);
        }
    }
    for lr in 0..rs.len() {
        if let Some(stack) = copies.get_mut(r_row(lr))
            && let Some(lc) = stack.pop()
        {
            pair(lr, lc, &mut match_r, &mut match_c);
        }
    }

    // 2. The remaining rows along their sorted order, where they agree.
    let mut free_r: Vec<usize> = (0..rs.len()).filter(|&lr| match_r[lr].is_none()).collect();
    let mut free_c: Vec<usize> = (0..cs.len()).filter(|&lc| match_c[lc].is_none()).collect();
    free_r.sort_by(|&a, &b| r_row(a).cmp(r_row(b)).then(a.cmp(&b)));
    free_c.sort_by(|&a, &b| c_row(a).cmp(c_row(b)).then(a.cmp(&b)));
    for (&lr, &lc) in free_r.iter().zip(&free_c) {
        if *budget == 0 {
            *exhausted = true;
            break;
        }
        *budget -= 1;
        if rows_agree(r_row(lr), c_row(lc), abs_tol, rel_tol) {
            pair(lr, lc, &mut match_r, &mut match_c);
        }
    }

    // 3. Breadth-first augmenting paths from every still-unmatched reference row.
    let mut scan_order: Vec<usize> = (0..cs.len()).collect();
    scan_order.sort_by(|&a, &b| c_row(a).cmp(c_row(b)).then(a.cmp(&b)));
    let mut free_candidates = match_c.iter().filter(|m| m.is_none()).count();
    let mut stamp: Vec<u32> = vec![0; cs.len()];
    let mut parent: Vec<usize> = vec![usize::MAX; cs.len()];
    let mut generation = 0u32;
    for &root in &free_r {
        if *exhausted || free_candidates == 0 {
            break;
        }
        if match_r[root].is_some() {
            continue;
        }
        generation += 1;
        let mut queue = std::collections::VecDeque::from([root]);
        // Rows identical to an expanded row reach exactly the same candidates.
        let mut expanded: std::collections::HashSet<&[RowCell]> = std::collections::HashSet::new();
        let mut found = None;
        'bfs: while let Some(u) = queue.pop_front() {
            if !expanded.insert(r_row(u)) {
                continue;
            }
            for &lc in &scan_order {
                if stamp[lc] == generation {
                    continue;
                }
                if *budget == 0 {
                    *exhausted = true;
                    break 'bfs;
                }
                *budget -= 1;
                if !rows_agree(r_row(u), c_row(lc), abs_tol, rel_tol) {
                    continue;
                }
                stamp[lc] = generation;
                parent[lc] = u;
                match match_c[lc] {
                    None => {
                        found = Some(lc);
                        break 'bfs;
                    }
                    Some(next) => queue.push_back(next),
                }
            }
        }
        if let Some(mut lc) = found {
            free_candidates -= 1;
            loop {
                let u = parent[lc];
                let previous = match_r[u];
                pair(u, lc, &mut match_r, &mut match_c);
                match previous {
                    Some(p) => lc = p,
                    None => break,
                }
            }
        }
    }
    (
        (0..rs.len())
            .filter(|&lr| match_r[lr].is_none())
            .map(|lr| rs[lr])
            .collect(),
        (0..cs.len())
            .filter(|&lc| match_c[lc].is_none())
            .map(|lc| cs[lc])
            .collect(),
    )
}

/// Rows shown per side when a row multiset match fails.
const ROW_MULTISET_PREVIEW: usize = 3;
/// Characters shown per previewed row.
const ROW_MULTISET_PREVIEW_CHARS: usize = 240;

/// Report a failed row multiset match with a bounded preview of the unmatched rows.
#[allow(clippy::too_many_arguments)]
fn report_row_multiset(
    path: &str,
    what: &str,
    (n_reference, n_candidate): (usize, usize),
    outcome: &RowMultisetOutcome,
    (abs_tol, rel_tol): (f64, f64),
    render_reference: impl Fn(usize) -> String,
    render_candidate: impl Fn(usize) -> String,
    mismatches: &mut Vec<ParityMismatch>,
) {
    if outcome.budget_exhausted {
        mismatches.push(ParityMismatch {
            path: path.to_string(),
            message: format!(
                "{what} multiset match exceeded its budget of {ROW_MULTISET_PAIR_BUDGET} row comparisons (fail closed)"
            ),
        });
    }
    if outcome.unmatched_reference.is_empty() && outcome.unmatched_candidate.is_empty() {
        return;
    }
    let preview = |rows: &[usize], render: &dyn Fn(usize) -> String| -> String {
        let mut shown: Vec<String> = rows
            .iter()
            .take(ROW_MULTISET_PREVIEW)
            .map(|&i| {
                let text = render(i);
                if text.chars().count() > ROW_MULTISET_PREVIEW_CHARS {
                    let cut: String = text.chars().take(ROW_MULTISET_PREVIEW_CHARS).collect();
                    format!("{cut}…")
                } else {
                    text
                }
            })
            .collect();
        if rows.len() > ROW_MULTISET_PREVIEW {
            shown.push(format!("… {} more", rows.len() - ROW_MULTISET_PREVIEW));
        }
        format!("[{}]", shown.join("; "))
    };
    mismatches.push(ParityMismatch {
        path: path.to_string(),
        message: format!(
            "{what} multisets differ: {} of {n_reference} reference row(s) and {} of {n_candidate} candidate row(s) have no 1-to-1 partner agreeing on every cell (abs_tol {abs_tol:e}, rel_tol {rel_tol:e}); unmatched reference {}; unmatched candidate {}",
            outcome.unmatched_reference.len(),
            outcome.unmatched_candidate.len(),
            preview(&outcome.unmatched_reference, &render_reference),
            preview(&outcome.unmatched_candidate, &render_candidate),
        ),
    });
}

/// A `.dta` / dataset cell for the row multiset match (exactly the [`compare_cell_value`] rules:
/// strings, missing tags and integer storage exactly; other finite numbers within tolerance).
fn dataset_row_cell(cell: &CellValue, exact_int: bool) -> RowCell {
    let tagged = |kind: u8, payload: &[u8]| {
        let mut bytes = Vec::with_capacity(payload.len() + 1);
        bytes.push(kind);
        bytes.extend_from_slice(payload);
        RowCell::Exact(bytes)
    };
    match cell {
        CellValue::Numeric(NumericCell::Finite(v)) if exact_int && v.is_finite() => {
            let v = if *v == 0.0 { 0.0 } else { *v };
            tagged(b'I', &v.to_bits().to_be_bytes())
        }
        CellValue::Numeric(NumericCell::Finite(v)) => RowCell::tolerant(*v, None),
        CellValue::Numeric(NumericCell::Missing(tag)) => tagged(b'M', tag.to_string().as_bytes()),
        CellValue::Str(text) => tagged(b'S', text.as_bytes()),
        CellValue::StrBytes(raw) => tagged(b'B', raw),
        CellValue::StrLText(text) => tagged(b'L', text.as_bytes()),
        CellValue::StrLBinary(raw) => tagged(b'b', raw),
    }
}

/// The observations of a dataset as multiset rows (plus the paired `e(sample)` indicator).
fn dataset_multiset_rows(ds: &DatasetSnapshot, sample: Option<&[bool]>) -> Vec<Vec<RowCell>> {
    (0..ds.n_obs)
        .map(|row| {
            let mut cells: Vec<RowCell> = ds
                .variables
                .iter()
                .map(|var| dataset_row_cell(&var.values[row], var.storage_type.is_integer()))
                .collect();
            if let Some(sample) = sample {
                cells.push(RowCell::Exact(vec![b'e', u8::from(sample[row])]));
            }
            cells
        })
        .collect()
}

fn render_dataset_row(ds: &DatasetSnapshot, sample: Option<&[bool]>, row: usize) -> String {
    let mut cells: Vec<String> = ds
        .variables
        .iter()
        .map(|var| format!("{}={:?}", var.name, var.values[row]))
        .collect();
    if let Some(sample) = sample {
        cells.push(format!("e(sample)={}", sample[row]));
    }
    format!("obs {}: {}", row + 1, cells.join(", "))
}

/// Observations of two schema-identical snapshots as a 1-to-1 row multiset (every cell, plus
/// the paired `e(sample)` indicator when both engines report one).
fn compare_dataset_row_multiset(
    rd: &DatasetSnapshot,
    cd: &DatasetSnapshot,
    sample_pair: Option<(&[bool], &[bool])>,
    case: &DiffCase,
    mismatches: &mut Vec<ParityMismatch>,
) {
    let (rs, cs) = sample_pair.map_or((None, None), |(r, c)| (Some(r), Some(c)));
    let outcome = match_row_multisets(
        &dataset_multiset_rows(rd, rs),
        &dataset_multiset_rows(cd, cs),
        case.abs_tol,
        case.rel_tol,
    );
    report_row_multiset(
        "dataset.rows",
        "observation",
        (rd.n_obs, cd.n_obs),
        &outcome,
        (case.abs_tol, case.rel_tol),
        |i| render_dataset_row(rd, rs, i),
        |i| render_dataset_row(cd, cs, i),
        mismatches,
    );
}

/// A CSV row's fields for the row multiset match (preserving Excel `="..."` guard distinction).
fn csv_row_cells(row: &[CsvField]) -> Vec<RowCell> {
    row.iter()
        .map(|field| {
            let value = field.value.as_str();
            if field.excel_guarded {
                // Distinguish Excel-guarded fields from unguarded ones in row multisets.
                let mut bytes = Vec::with_capacity(value.len() + 1);
                bytes.push(b'G');
                bytes.extend_from_slice(value.as_bytes());
                return RowCell::Exact(bytes);
            }
            let value = strip_rfc4180_excel_guard(value);
            csv_numeric_field(value).map_or_else(
                || {
                    let mut bytes = Vec::with_capacity(value.len() + 1);
                    bytes.push(b'T');
                    bytes.extend_from_slice(value.as_bytes());
                    RowCell::Exact(bytes)
                },
                |number| RowCell::tolerant(number, Some(value.trim().to_string())),
            )
        })
        .collect()
}

fn rows_equal_on_cols(ds: &DatasetSnapshot, row_a: usize, row_b: usize, cols: &[usize]) -> bool {
    cols.iter().all(|&c| {
        cmp_cell_total(
            &ds.variables[c].values[row_a],
            &ds.variables[c].values[row_b],
        ) == Ordering::Equal
    })
}

fn cmp_dataset_rows(ds: &DatasetSnapshot, row_a: usize, row_b: usize) -> Ordering {
    for var in &ds.variables {
        let ord = cmp_cell_total(&var.values[row_a], &var.values[row_b]);
        if ord != Ordering::Equal {
            return ord;
        }
    }
    Ordering::Equal
}

/// Canonical total order matching Stata semantics: `finite < . < .a < ... < .z`.
fn cmp_cell_total(a: &CellValue, b: &CellValue) -> Ordering {
    match (a, b) {
        (CellValue::Numeric(na), CellValue::Numeric(nb)) => cmp_numeric_total(*na, *nb),
        (CellValue::Str(sa), CellValue::Str(sb)) => sa.as_bytes().cmp(sb.as_bytes()),
        (CellValue::StrBytes(ba), CellValue::StrBytes(bb)) => ba.cmp(bb),
        (CellValue::Str(sa), CellValue::StrBytes(bb)) => sa.as_bytes().cmp(bb.as_slice()),
        (CellValue::StrBytes(ba), CellValue::Str(sb)) => ba.as_slice().cmp(sb.as_bytes()),
        (CellValue::StrLText(sa), CellValue::StrLText(sb)) => sa.cmp(sb),
        (CellValue::StrLBinary(ba), CellValue::StrLBinary(bb)) => ba.cmp(bb),
        _ => cell_variant_rank(a).cmp(&cell_variant_rank(b)),
    }
}

fn cmp_numeric_total(a: NumericCell, b: NumericCell) -> Ordering {
    match (a, b) {
        (NumericCell::Finite(fa), NumericCell::Finite(fb)) => fa.total_cmp(&fb),
        (NumericCell::Finite(_), NumericCell::Missing(_)) => Ordering::Less,
        (NumericCell::Missing(_), NumericCell::Finite(_)) => Ordering::Greater,
        (NumericCell::Missing(ta), NumericCell::Missing(tb)) => ta.cmp(&tb),
    }
}

const fn cell_variant_rank(cell: &CellValue) -> u8 {
    match cell {
        CellValue::Numeric(_) => 0,
        CellValue::Str(_) | CellValue::StrBytes(_) => 1,
        CellValue::StrLText(_) => 2,
        CellValue::StrLBinary(_) => 3,
    }
}

fn compare_cell_value(
    path: &str,
    rv: &CellValue,
    cv: &CellValue,
    exact_int: bool,
    abs_tol: f64,
    rel_tol: f64,
    mismatches: &mut Vec<ParityMismatch>,
) {
    match (rv, cv) {
        (CellValue::Numeric(rn), CellValue::Numeric(cn)) => {
            compare_numeric_cell(path, *rn, *cn, exact_int, abs_tol, rel_tol, mismatches);
        }
        (CellValue::Str(rs), CellValue::Str(cs)) => {
            if rs != cs {
                mismatches.push(ParityMismatch {
                    path: path.to_string(),
                    message: format!("str mismatch: reference={rs:?} vs candidate={cs:?}"),
                });
            }
        }
        (CellValue::StrBytes(rb), CellValue::StrBytes(cb)) => {
            if rb != cb {
                mismatches.push(ParityMismatch {
                    path: path.to_string(),
                    message: format!(
                        "str raw-bytes mismatch: reference={rb:?} vs candidate={cb:?}"
                    ),
                });
            }
        }
        (CellValue::StrLText(rs), CellValue::StrLText(cs)) => {
            if rs != cs {
                mismatches.push(ParityMismatch {
                    path: path.to_string(),
                    message: format!("strL text mismatch: reference={rs:?} vs candidate={cs:?}"),
                });
            }
        }
        (CellValue::StrLBinary(rb), CellValue::StrLBinary(cb)) => {
            if rb != cb {
                mismatches.push(ParityMismatch {
                    path: path.to_string(),
                    message: format!(
                        "strL binary mismatch: reference len {} vs candidate len {}",
                        rb.len(),
                        cb.len()
                    ),
                });
            }
        }
        _ => {
            mismatches.push(ParityMismatch {
                path: path.to_string(),
                message: format!("cell kind mismatch: reference={rv:?} vs candidate={cv:?}"),
            });
        }
    }
}

fn compare_numeric_cell(
    path: &str,
    rv: NumericCell,
    cv: NumericCell,
    exact_int: bool,
    abs_tol: f64,
    rel_tol: f64,
    mismatches: &mut Vec<ParityMismatch>,
) {
    match (rv, cv) {
        (NumericCell::Missing(rt), NumericCell::Missing(ct)) => {
            if rt != ct {
                mismatches.push(ParityMismatch {
                    path: path.to_string(),
                    message: format!("missing tag mismatch: reference={rt} vs candidate={ct}"),
                });
            }
        }
        (NumericCell::Finite(rf), NumericCell::Finite(cf)) => {
            let (at, rt) = if exact_int {
                (0.0, 0.0)
            } else {
                (abs_tol, rel_tol)
            };
            if let Err(msg) = compare_finite_f64(rf, cf, at, rt) {
                mismatches.push(ParityMismatch {
                    path: path.to_string(),
                    message: msg,
                });
            }
        }
        _ => {
            mismatches.push(ParityMismatch {
                path: path.to_string(),
                message: format!("numeric mismatch: reference={rv} vs candidate={cv}"),
            });
        }
    }
}

fn compare_finite_f64(
    reference: f64,
    candidate: f64,
    abs_tol: f64,
    rel_tol: f64,
) -> Result<(), String> {
    if !reference.is_finite() || !candidate.is_finite() {
        return Err(format!(
            "non-finite float rejected: reference={reference} vs candidate={candidate}"
        ));
    }
    if finite_within(reference, candidate, abs_tol, rel_tol) {
        Ok(())
    } else {
        let diff = (reference - candidate).abs();
        let bound = abs_tol + rel_tol * reference.abs().max(candidate.abs());
        Err(format!(
            "numeric drift: reference={reference} vs candidate={candidate} (|diff|={diff:.3e} > bound={bound:.3e})"
        ))
    }
}

/// Whether two `f64`s agree within `|a - b| <= abs_tol + rel_tol * max(|a|, |b|)` (decided on
/// the EXACT values when the `f64` evaluation is not clear-cut); non-finite values never agree.
fn finite_within(reference: f64, candidate: f64, abs_tol: f64, rel_tol: f64) -> bool {
    if !reference.is_finite() || !candidate.is_finite() {
        return false;
    }
    if reference == candidate {
        return true;
    }
    let diff = (reference - candidate).abs();
    let bound = abs_tol + rel_tol * reference.abs().max(candidate.abs());
    // The f64 evaluation of `|a - b| <= abs + rel * max(|a|, |b|)` rounds (and can underflow
    // to zero or overflow to infinity); trust it only when both sides are comfortably normal
    // and separated by far more than the accumulated rounding, else decide on the EXACT
    // decimal values of the operands and tolerances.
    let clear = diff.is_finite()
        && bound.is_finite()
        && diff > 1e-290
        && bound > 1e-290
        && (diff - bound).abs() > 1e-9 * diff.max(bound);
    if clear {
        diff <= bound
    } else {
        match (
            ExactDecimal::from_f64(reference),
            ExactDecimal::from_f64(candidate),
        ) {
            (Some(a), Some(b)) => exact_within(&a, &b, abs_tol, rel_tol),
            _ => false,
        }
    }
}

fn compare_output_files(
    case: &DiffCase,
    reference: &CapturedObservation,
    candidate: &CapturedObservation,
    mismatches: &mut Vec<ParityMismatch>,
) {
    let mut all_files: BTreeSet<&str> = BTreeSet::new();
    for f in reference.output_files.keys() {
        all_files.insert(f.as_str());
    }
    for f in candidate.output_files.keys() {
        all_files.insert(f.as_str());
    }
    if case.enforces_required_observables() {
        for f in &case.capture_output_files {
            all_files.insert(f.as_str());
        }
    }

    for file in all_files {
        let path = format!("output_files[{file}]");
        let is_required = case.enforces_required_observables()
            && case.capture_output_files.iter().any(|f| f == file);
        match (
            reference.output_files.get(file),
            candidate.output_files.get(file),
        ) {
            (None, None) => {
                if is_required {
                    mismatches.push(ParityMismatch {
                        path,
                        message: "required output file absent in both engines".to_string(),
                    });
                }
            }
            (Some(_), None) => {
                mismatches.push(ParityMismatch {
                    path,
                    message: "present in reference but absent in candidate".to_string(),
                });
            }
            (None, Some(_)) => {
                mismatches.push(ParityMismatch {
                    path,
                    message: "absent in reference but present in candidate".to_string(),
                });
            }
            (Some(rb), Some(cb)) => {
                compare_output_file_bytes(case, file, &path, rb, cb, mismatches);
            }
        }
    }
}

/// Compare one captured output file with its configured decoder (`Bytes` by default).
fn compare_output_file_bytes(
    case: &DiffCase,
    file: &str,
    path: &str,
    rb: &[u8],
    cb: &[u8],
    mismatches: &mut Vec<ParityMismatch>,
) {
    let decoder = case.output_decoder(file);
    // Each output is compared with its OWN tolerance (never a case-wide maximum).
    let (abs_tol, rel_tol) = case.output_tolerance(file);
    let tolerance_view;
    let case = if abs_tol.to_bits() == case.abs_tol.to_bits()
        && rel_tol.to_bits() == case.rel_tol.to_bits()
    {
        case
    } else {
        let mut view = case.comparator_view();
        view.abs_tol = abs_tol;
        view.rel_tol = rel_tol;
        tolerance_view = view;
        &tolerance_view
    };
    let row_multiset = case.output_row_order_invariant(file);
    let result = match decoder {
        OutputDecoder::Dta if row_multiset => {
            compare_dta_row_multiset_bytes(case, path, rb, cb, mismatches)
        }
        OutputDecoder::CsvTable if row_multiset => {
            compare_csv_row_multiset_bytes(case, path, rb, cb, mismatches)
        }
        OutputDecoder::Bytes => {
            if rb != cb {
                mismatches.push(ParityMismatch {
                    path: path.to_string(),
                    message: format!(
                        "output file bytes differ: reference len {} vs candidate len {}",
                        rb.len(),
                        cb.len()
                    ),
                });
            }
            Ok(())
        }
        OutputDecoder::Dta => compare_dta_bytes(case, path, rb, cb, mismatches),
        OutputDecoder::Xlsx => compare_xlsx_bytes(case, path, rb, cb, mismatches),
        OutputDecoder::TextTable | OutputDecoder::LatexTable => {
            compare_text_table_bytes(case, path, rb, cb, decoder, mismatches)
        }
        OutputDecoder::CsvTable => compare_csv_bytes(case, path, rb, cb, mismatches),
    };
    if let Err(message) = result {
        mismatches.push(ParityMismatch {
            path: path.to_string(),
            message: format!("{decoder:?} decoder failed: {message}"),
        });
    }
}

/// Decode two `.dta` payloads and compare them as dataset snapshots (header timestamps and
/// other encoding details are ignored; values, missing tags, labels, formats, notes are not).
pub fn compare_dta_bytes(
    case: &DiffCase,
    path: &str,
    reference: &[u8],
    candidate: &[u8],
    mismatches: &mut Vec<ParityMismatch>,
) -> Result<(), String> {
    compare_dta_bytes_with(case, path, reference, candidate, false, mismatches)
}

/// [`compare_dta_bytes`] for a ROW-ORDER-INVARIANT output: every piece of metadata (variable
/// names, storage types, labels, formats and value labels in exact order; dataset label;
/// characteristics; sort keys; observation count) is compared exactly, and the observations as
/// a 1-to-1 multiset of whole rows (every cell of every row, strings / missing tags / integer
/// storage exactly, other numbers within the case tolerance).
pub fn compare_dta_row_multiset_bytes(
    case: &DiffCase,
    path: &str,
    reference: &[u8],
    candidate: &[u8],
    mismatches: &mut Vec<ParityMismatch>,
) -> Result<(), String> {
    compare_dta_bytes_with(case, path, reference, candidate, true, mismatches)
}

fn compare_dta_bytes_with(
    case: &DiffCase,
    path: &str,
    reference: &[u8],
    candidate: &[u8],
    row_multiset: bool,
    mismatches: &mut Vec<ParityMismatch>,
) -> Result<(), String> {
    let write_tmp = |bytes: &[u8]| -> Result<tempfile::NamedTempFile, String> {
        let tmp = tempfile::Builder::new()
            .prefix("rustata-decoded-")
            .suffix(".dta")
            .tempfile()
            .map_err(|err| format!("temp file: {err}"))?;
        std::fs::write(tmp.path(), bytes).map_err(|err| format!("temp write: {err}"))?;
        Ok(tmp)
    };
    let r_tmp = write_tmp(reference)?;
    let c_tmp = write_tmp(candidate)?;
    let mut local = Vec::new();
    match (
        crate::dta_snapshot::read_dta_snapshot(r_tmp.path()),
        crate::dta_snapshot::read_dta_snapshot(c_tmp.path()),
    ) {
        (Ok(rd), Ok(cd)) => {
            compare_dataset_snapshots(case, &rd, &cd, None, row_multiset, &mut local);
        }
        (r_res, c_res) => {
            // `dta 0.6` rejects valid V117/V118 `.dta` files when `<value_labels>` or
            // `<characteristics>` carry raw non-UTF-8 (e.g. legacy CP1252) bytes. Handle ONLY
            // encoding errors inside `<value_labels>` or `<characteristics>` via a standalone,
            // non-circular raw-byte extractor (NEVER calling `rustata_kernel` and NEVER masking
            // `<header>`, `<map>`, `<schema>`, `<data>`, or `<strls>`):
            //   1. Strictly validate `<map>` monotonicity on both sides (rejects zeroed slots).
            //   2. Extract exact raw byte maps for `<characteristics>` and `<value_labels>`.
            //   3. Empty ONLY those two sections on temp copies so independent `dta 0.6` still
            //      decodes header, schema, records, and `<strls>` at full strictness.
            //   4. Compare both the `dta 0.6` snapshots AND the raw byte maps byte-for-byte
            //      (raw `0xE9` vs UTF-8 `0xC3 0xA9` fails).
            let is_metadata_encoding_err =
                |res: &Result<DatasetSnapshot, crate::DifferentialError>| {
                    matches!(
                        res,
                        Err(err) if {
                            let msg = err.to_string().to_ascii_lowercase();
                            let is_meta_section = msg.contains("value labels")
                                || msg.contains("value-label")
                                || msg.contains("characteristic")
                                || msg.contains("dataset label")
                                || msg.contains("variable label")
                                || msg.contains("failed to read .dta header")
                                || msg.contains("failed to read .dta schema");
                            let is_encoding = msg.contains("invalid string encoding")
                                || msg.contains("invalid utf-8")
                                || msg.contains("invalid encoding");
                            is_meta_section && is_encoding
                        }
                    )
                };
            if is_metadata_encoding_err(&r_res) || is_metadata_encoding_err(&c_res) {
                let r_meta = extract_and_mask_v117_metadata(reference)
                    .map_err(|err| format!("reference .dta decode: {err}"))?;
                let c_meta = extract_and_mask_v117_metadata(candidate)
                    .map_err(|err| format!("candidate .dta decode: {err}"))?;
                let rm_tmp = write_tmp(&r_meta.masked_bytes)?;
                let cm_tmp = write_tmp(&c_meta.masked_bytes)?;
                let rd = crate::dta_snapshot::read_dta_snapshot(rm_tmp.path())
                    .map_err(|err| format!("reference .dta decode: {err}"))?;
                let cd = crate::dta_snapshot::read_dta_snapshot(cm_tmp.path())
                    .map_err(|err| format!("candidate .dta decode: {err}"))?;
                compare_dataset_snapshots(case, &rd, &cd, None, row_multiset, &mut local);
                compare_raw_dta_metadata(&r_meta, &c_meta, &mut local);
            } else {
                let rd = r_res.map_err(|err| format!("reference .dta decode: {err}"))?;
                let cd = c_res.map_err(|err| format!("candidate .dta decode: {err}"))?;
                compare_dataset_snapshots(case, &rd, &cd, None, row_multiset, &mut local);
            }
        }
    }
    prefix_mismatches(path, local, mismatches);
    Ok(())
}

type RawCharMap = BTreeMap<(Vec<u8>, Vec<u8>), Vec<u8>>;
type RawVlabMap = BTreeMap<Vec<u8>, BTreeMap<i32, Vec<u8>>>;

struct MaskedV117Metadata {
    masked_bytes: Vec<u8>,
    dataset_label: Vec<u8>,
    variable_labels: Vec<Vec<u8>>,
    characteristics: RawCharMap,
    value_labels: RawVlabMap,
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn strip_nul_raw(slice: &[u8]) -> Vec<u8> {
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    slice[..end].to_vec()
}

fn read_u32_ord(bytes: &[u8], off: usize, le: bool) -> Result<u32, String> {
    let arr: [u8; 4] = bytes
        .get(off..off + 4)
        .ok_or_else(|| "truncated u32 in .dta metadata".to_string())?
        .try_into()
        .map_err(|_| "u32 slice".to_string())?;
    Ok(if le {
        u32::from_le_bytes(arr)
    } else {
        u32::from_be_bytes(arr)
    })
}

fn read_i32_ord(bytes: &[u8], off: usize, le: bool) -> Result<i32, String> {
    let arr: [u8; 4] = bytes
        .get(off..off + 4)
        .ok_or_else(|| "truncated i32 in .dta metadata".to_string())?
        .try_into()
        .map_err(|_| "i32 slice".to_string())?;
    Ok(if le {
        i32::from_le_bytes(arr)
    } else {
        i32::from_be_bytes(arr)
    })
}

fn read_u64_ord(bytes: &[u8], off: usize, le: bool) -> Result<u64, String> {
    let arr: [u8; 8] = bytes
        .get(off..off + 8)
        .ok_or_else(|| "truncated u64 in .dta <map>".to_string())?
        .try_into()
        .map_err(|_| "u64 slice".to_string())?;
    Ok(if le {
        u64::from_le_bytes(arr)
    } else {
        u64::from_be_bytes(arr)
    })
}

fn write_u64_ord(dst: &mut [u8], off: usize, val: u64, le: bool) {
    let enc = if le {
        val.to_le_bytes()
    } else {
        val.to_be_bytes()
    };
    dst[off..off + 8].copy_from_slice(&enc);
}

/// Standalone, non-circular V117/V118/V119 `<characteristics>` + `<value_labels>` raw-byte
/// extractor and section masker for `compare_dta_bytes_with`.
///
/// Enforces strict `<map>` monotonicity (no slot recovery) and leaves `<header>`, `<map>`,
/// schema sections, `<data>`, and `<strls>` completely intact for independent `dta 0.6` decoding.
fn extract_and_mask_v117_metadata(bytes: &[u8]) -> Result<MaskedV117Metadata, String> {
    let rel_rest = bytes
        .strip_prefix(b"<stata_dta><header><release>")
        .ok_or_else(|| "not a V117+ XML .dta file".to_string())?;
    let rel_str = std::str::from_utf8(
        rel_rest
            .get(..3)
            .ok_or_else(|| "truncated <release>".to_string())?,
    )
    .map_err(|_| "non-ASCII <release>".to_string())?;
    let (name_slot, var_lbl_slot, hdr_lbl_len_bytes): (usize, usize, usize) = match rel_str {
        "117" => (33, 81, 1),
        "118" | "119" => (129, 321, 2),
        other => return Err(format!("unsupported .dta release {other} for raw metadata")),
    };
    let bo_tag = b"<byteorder>";
    let bo_pos = find_bytes(bytes, bo_tag).ok_or_else(|| "missing <byteorder>".to_string())?;
    let bo = bytes
        .get(bo_pos + bo_tag.len()..bo_pos + bo_tag.len() + 3)
        .ok_or_else(|| "truncated <byteorder>".to_string())?;
    let le = match bo {
        b"LSF" => true,
        b"MSF" => false,
        _ => return Err("unknown <byteorder>".to_string()),
    };

    let map_hdr =
        find_bytes(bytes, b"</header><map>").ok_or_else(|| "missing </header><map>".to_string())?;
    let map_tag_pos = map_hdr + b"</header>".len();
    let table_start = map_tag_pos + b"<map>".len();
    if table_start + 14 * 8 > bytes.len() {
        return Err("truncated <map> section".to_string());
    }
    let mut slots = [0u64; 14];
    for (idx, slot) in slots.iter_mut().enumerate() {
        *slot = read_u64_ord(bytes, table_start + idx * 8, le)?;
    }
    if slots[0] != 0 || slots[1] as usize != map_tag_pos {
        return Err("invalid <map> preamble offsets".to_string());
    }
    for idx in 0..13 {
        if slots[idx] >= slots[idx + 1] {
            return Err(format!(
                "non-monotonic <map> slot {} ({} >= {})",
                idx + 1,
                slots[idx],
                slots[idx + 1]
            ));
        }
    }
    if slots[13] as usize > bytes.len() {
        return Err("truncated .dta file past <map> EOF".to_string());
    }

    let s7 = slots[7] as usize;
    let s8 = slots[8] as usize;
    let s9 = slots[9] as usize;
    let s11 = slots[11] as usize;
    let s12 = slots[12] as usize;

    // Extract exact raw `<header><label>` payload (same-length in-place mask if non-UTF-8).
    let header_slice = &bytes[..map_hdr];
    let open_dl = b"<label>";
    let close_dl = b"</label>";
    let dl_open_pos = find_bytes(header_slice, open_dl)
        .ok_or_else(|| "missing <label> in <header>".to_string())?;
    let dl_len_pos = dl_open_pos + open_dl.len();
    let dl_len: usize = if hdr_lbl_len_bytes == 1 {
        *header_slice
            .get(dl_len_pos)
            .ok_or_else(|| "truncated V117 <label> length".to_string())? as usize
    } else {
        let arr: [u8; 2] = header_slice
            .get(dl_len_pos..dl_len_pos + 2)
            .ok_or_else(|| "truncated V118 <label> length".to_string())?
            .try_into()
            .map_err(|_| "u16 slice".to_string())?;
        if le {
            u16::from_le_bytes(arr) as usize
        } else {
            u16::from_be_bytes(arr) as usize
        }
    };
    let dl_body_start = dl_len_pos + hdr_lbl_len_bytes;
    let dl_body_end = dl_body_start
        .checked_add(dl_len)
        .ok_or_else(|| "dataset label length overflow".to_string())?;
    if !header_slice
        .get(dl_body_end..)
        .is_some_and(|rest| rest.starts_with(close_dl))
    {
        return Err("malformed <header><label> framing".to_string());
    }
    let dataset_label = strip_nul_raw(&bytes[dl_body_start..dl_body_end]);

    // Extract exact raw `<variable_labels>` slots (same-length in-place mask if non-UTF-8).
    let open_varl = b"<variable_labels>";
    let close_varl = b"</variable_labels>";
    if !bytes[s7..].starts_with(open_varl)
        || s8 < s7 + open_varl.len() + close_varl.len()
        || &bytes[s8 - close_varl.len()..s8] != close_varl
    {
        return Err("malformed <variable_labels> section framing".to_string());
    }
    let varl_body_start = s7 + open_varl.len();
    let varl_body_end = s8 - close_varl.len();
    if !(varl_body_end - varl_body_start).is_multiple_of(var_lbl_slot) {
        return Err("malformed <variable_labels> slot alignment".to_string());
    }
    let mut variable_labels: Vec<Vec<u8>> =
        Vec::with_capacity((varl_body_end - varl_body_start) / var_lbl_slot);
    for slot in bytes[varl_body_start..varl_body_end].chunks_exact(var_lbl_slot) {
        variable_labels.push(strip_nul_raw(slot));
    }

    let open_ch = b"<characteristics>";
    let close_ch = b"</characteristics>";
    if !bytes[s8..].starts_with(open_ch)
        || s9 < s8 + open_ch.len() + close_ch.len()
        || &bytes[s9 - close_ch.len()..s9] != close_ch
    {
        return Err("malformed <characteristics> section framing".to_string());
    }
    let char_body_start = s8 + open_ch.len();
    let char_body_end = s9 - close_ch.len();

    let open_vl = b"<value_labels>";
    let close_vl = b"</value_labels>";
    if !bytes[s11..].starts_with(open_vl)
        || s12 < s11 + open_vl.len() + close_vl.len()
        || &bytes[s12 - close_vl.len()..s12] != close_vl
    {
        return Err("malformed <value_labels> section framing".to_string());
    }
    let vlab_body_start = s11 + open_vl.len();
    let vlab_body_end = s12 - close_vl.len();

    // Parse exact raw `<characteristics>` entries.
    let mut characteristics: RawCharMap = BTreeMap::new();
    let mut pos = char_body_start;
    while pos < char_body_end {
        if !bytes[pos..char_body_end].starts_with(b"<ch>") {
            return Err("expected <ch> inside <characteristics>".to_string());
        }
        pos += 4;
        let ch_len = read_u32_ord(bytes, pos, le)? as usize;
        pos += 4;
        if pos + ch_len + 5 > char_body_end {
            return Err("truncated <ch> payload".to_string());
        }
        if ch_len < 2 * name_slot {
            return Err("undersized <ch> payload".to_string());
        }
        let target = strip_nul_raw(&bytes[pos..pos + name_slot]);
        let cname = strip_nul_raw(&bytes[pos + name_slot..pos + 2 * name_slot]);
        let val = strip_nul_raw(&bytes[pos + 2 * name_slot..pos + ch_len]);
        pos += ch_len;
        if &bytes[pos..pos + 5] != b"</ch>" {
            return Err("expected </ch> closing tag".to_string());
        }
        pos += 5;
        characteristics.insert((target, cname), val);
    }

    // Parse exact raw `<value_labels>` tables.
    // DTA 117/118/119 layout per `<lbl>...</lbl>` entry:
    //   `<lbl>` + `len: u32` (byte length of `value_label_table`) + `labname: [u8; name_slot]`
    //   + `padding: [u8; 3]` + `value_label_table[len]` + `</lbl>`.
    let mut value_labels: RawVlabMap = BTreeMap::new();
    let mut vpos = vlab_body_start;
    let hdr_len = 4 + name_slot + 3;
    while vpos < vlab_body_end {
        if !bytes[vpos..vlab_body_end].starts_with(b"<lbl>") {
            return Err("expected <lbl> inside <value_labels>".to_string());
        }
        vpos += 5;
        if vpos + hdr_len > vlab_body_end {
            return Err("truncated <lbl> header".to_string());
        }
        let table_len = read_u32_ord(bytes, vpos, le)? as usize;
        let labname = strip_nul_raw(&bytes[vpos + 4..vpos + 4 + name_slot]);
        let tbl_start = vpos + hdr_len;
        let tbl_end = tbl_start
            .checked_add(table_len)
            .ok_or_else(|| "value_label_table length overflow".to_string())?;
        if tbl_end + 6 > vlab_body_end {
            return Err("truncated <lbl> payload".to_string());
        }
        let tbl = &bytes[tbl_start..tbl_end];
        if &bytes[tbl_end..tbl_end + 6] != b"</lbl>" {
            return Err("expected </lbl> closing tag".to_string());
        }
        vpos = tbl_end + 6;
        if tbl.len() < 8 {
            return Err("undersized value_label_table".to_string());
        }
        let n = read_u32_ord(tbl, 0, le)? as usize;
        let txtlen = read_u32_ord(tbl, 4, le)? as usize;
        let off_start = 8usize;
        let val_start = off_start
            .checked_add(n.checked_mul(4).ok_or_else(|| "n overflow".to_string())?)
            .ok_or_else(|| "offset overflow".to_string())?;
        let txt_start = val_start
            .checked_add(n.checked_mul(4).ok_or_else(|| "n overflow".to_string())?)
            .ok_or_else(|| "val overflow".to_string())?;
        if txt_start + txtlen != tbl.len() {
            return Err("mismatched value_label_table length".to_string());
        }
        let txt = &tbl[txt_start..];
        let mut entries = BTreeMap::new();
        for idx in 0..n {
            let off = read_u32_ord(tbl, off_start + idx * 4, le)? as usize;
            let code = read_i32_ord(tbl, val_start + idx * 4, le)?;
            if off > txt.len() {
                return Err("value label text offset out of bounds".to_string());
            }
            entries.insert(code, strip_nul_raw(&txt[off..]));
        }
        value_labels.insert(labname, entries);
    }

    // Build masked copy with in-place ASCII `?` substitution for any non-UTF-8 bytes in
    // `<header><label>` or `<variable_labels>` (preserving exact byte lengths) and empty
    // `<characteristics></characteristics>` / `<value_labels></value_labels>` (shifting `<map>`
    // slots 9..=13 by exact removed deltas).
    let char_removed = (char_body_end - char_body_start) as u64;
    let vlab_removed = (vlab_body_end - vlab_body_start) as u64;
    let mut masked = Vec::with_capacity(bytes.len() - (char_removed + vlab_removed) as usize);
    masked.extend_from_slice(&bytes[..char_body_start]);
    masked.extend_from_slice(&bytes[char_body_end..vlab_body_start]);
    masked.extend_from_slice(&bytes[vlab_body_end..]);
    if std::str::from_utf8(&bytes[dl_body_start..dl_body_end]).is_err() {
        for b in &mut masked[dl_body_start..dl_body_end] {
            if *b != 0 {
                *b = b'?';
            }
        }
    }
    for (idx, raw) in variable_labels.iter().enumerate() {
        if std::str::from_utf8(raw).is_err() {
            let slot_start = varl_body_start + idx * var_lbl_slot;
            masked[slot_start..slot_start + var_lbl_slot].fill(0);
            masked[slot_start..slot_start + raw.len()].fill(b'?');
        }
    }
    for (idx, &slot_val) in slots.iter().enumerate().take(12).skip(9) {
        write_u64_ord(
            &mut masked,
            table_start + idx * 8,
            slot_val - char_removed,
            le,
        );
    }
    for (idx, &slot_val) in slots.iter().enumerate().skip(12) {
        write_u64_ord(
            &mut masked,
            table_start + idx * 8,
            slot_val - char_removed - vlab_removed,
            le,
        );
    }

    Ok(MaskedV117Metadata {
        masked_bytes: masked,
        dataset_label,
        variable_labels,
        characteristics,
        value_labels,
    })
}

fn compare_raw_dta_metadata(
    r: &MaskedV117Metadata,
    c: &MaskedV117Metadata,
    mismatches: &mut Vec<ParityMismatch>,
) {
    if r.dataset_label != c.dataset_label {
        mismatches.push(ParityMismatch {
            path: "dataset_label".to_string(),
            message: format!(
                "raw dataset label bytes differ: reference={:?} vs candidate={:?}",
                r.dataset_label, c.dataset_label
            ),
        });
    }
    if r.variable_labels.len() != c.variable_labels.len() {
        mismatches.push(ParityMismatch {
            path: "variable_labels".to_string(),
            message: format!(
                "variable label count differs: reference={} vs candidate={}",
                r.variable_labels.len(),
                c.variable_labels.len()
            ),
        });
    } else {
        for (idx, (rv, cv)) in r
            .variable_labels
            .iter()
            .zip(c.variable_labels.iter())
            .enumerate()
        {
            if rv != cv {
                mismatches.push(ParityMismatch {
                    path: format!("variable_labels[{idx}]"),
                    message: format!(
                        "raw variable label bytes differ: reference={rv:?} vs candidate={cv:?}"
                    ),
                });
            }
        }
    }
    let mut char_keys: BTreeSet<&(Vec<u8>, Vec<u8>)> = BTreeSet::new();
    char_keys.extend(r.characteristics.keys());
    char_keys.extend(c.characteristics.keys());
    for key in char_keys {
        let label = format!(
            "{}[{}]",
            String::from_utf8_lossy(&key.0),
            String::from_utf8_lossy(&key.1)
        );
        match (r.characteristics.get(key), c.characteristics.get(key)) {
            (Some(rv), Some(cv)) if rv == cv => {}
            (Some(rv), Some(cv)) => mismatches.push(ParityMismatch {
                path: format!("characteristics.{label}"),
                message: format!(
                    "raw characteristic bytes differ: reference={rv:?} vs candidate={cv:?}"
                ),
            }),
            (Some(rv), None) => mismatches.push(ParityMismatch {
                path: format!("characteristics.{label}"),
                message: format!(
                    "characteristic present in reference ({rv:?}) but absent in candidate"
                ),
            }),
            (None, Some(cv)) => mismatches.push(ParityMismatch {
                path: format!("characteristics.{label}"),
                message: format!(
                    "characteristic absent in reference but present in candidate ({cv:?})"
                ),
            }),
            (None, None) => {}
        }
    }

    let mut vlab_keys: BTreeSet<&Vec<u8>> = BTreeSet::new();
    vlab_keys.extend(r.value_labels.keys());
    vlab_keys.extend(c.value_labels.keys());
    for key in vlab_keys {
        let label = String::from_utf8_lossy(key);
        match (r.value_labels.get(key), c.value_labels.get(key)) {
            (Some(rm), Some(cm)) if rm == cm => {}
            (Some(rm), Some(cm)) => mismatches.push(ParityMismatch {
                path: format!("value_labels.{label}"),
                message: format!(
                    "raw value label bytes differ: reference={rm:?} vs candidate={cm:?}"
                ),
            }),
            (Some(_), None) => mismatches.push(ParityMismatch {
                path: format!("value_labels.{label}"),
                message: "value label table present in reference but absent in candidate".into(),
            }),
            (None, Some(_)) => mismatches.push(ParityMismatch {
                path: format!("value_labels.{label}"),
                message: "value label table absent in reference but present in candidate".into(),
            }),
            (None, None) => {}
        }
    }
}

/// Structural block extracted from an OOXML WordprocessingML `word/document.xml` part.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DocxBlock {
    TableRow(Vec<String>),
    Paragraph(String),
    Media(String),
}

struct DocxDocument {
    blocks: Vec<DocxBlock>,
    /// Sorted list of lowercase media extensions present under `word/media/` in the ZIP archive.
    media_entries: Vec<String>,
}

/// Decode two `.docx` ZIP payloads by strictly parsing `word/document.xml` (failing closed on
/// truncated or malformed XML, preserving nested tables and `<w:txbxContent>` text boxes, and
/// comparing embedded drawings/pictures + `word/media/*` archive entries) with tokenized numeric
/// tolerance on text content.
pub fn compare_docx_bytes(
    case: &DiffCase,
    path: &str,
    reference: &[u8],
    candidate: &[u8],
    mismatches: &mut Vec<ParityMismatch>,
) -> Result<(), String> {
    let rdoc = decode_docx_document(reference).map_err(|err| format!("reference: {err}"))?;
    let cdoc = decode_docx_document(candidate).map_err(|err| format!("candidate: {err}"))?;
    if rdoc.media_entries != cdoc.media_entries {
        mismatches.push(ParityMismatch {
            path: format!("{path}.media"),
            message: format!(
                "docx embedded media differs: reference={:?} vs candidate={:?}",
                rdoc.media_entries, cdoc.media_entries
            ),
        });
    }
    let rblocks = &rdoc.blocks;
    let cblocks = &cdoc.blocks;
    if rblocks.len() != cblocks.len() {
        mismatches.push(ParityMismatch {
            path: path.to_string(),
            message: format!(
                "docx block count differs: reference={} vs candidate={}",
                rblocks.len(),
                cblocks.len()
            ),
        });
    }
    for (idx, (rb, cb)) in rblocks.iter().zip(cblocks).enumerate() {
        match (rb, cb) {
            (DocxBlock::TableRow(rrow), DocxBlock::TableRow(crow)) => {
                if rrow.len() != crow.len() {
                    mismatches.push(ParityMismatch {
                        path: format!("{path}.row[{}]", idx + 1),
                        message: format!(
                            "docx table column count differs: reference={} vs candidate={}",
                            rrow.len(),
                            crow.len()
                        ),
                    });
                    continue;
                }
                for (ci, (rc, cc)) in rrow.iter().zip(crow).enumerate() {
                    compare_token_lists(
                        case,
                        &format!("{path}.row[{}].cell[{}]", idx + 1, ci + 1),
                        &tokenize_table_text(rc),
                        &tokenize_table_text(cc),
                        mismatches,
                    );
                }
            }
            (DocxBlock::Paragraph(rp), DocxBlock::Paragraph(cp)) => {
                compare_token_lists(
                    case,
                    &format!("{path}.p[{}]", idx + 1),
                    &tokenize_table_text(rp),
                    &tokenize_table_text(cp),
                    mismatches,
                );
            }
            (DocxBlock::Media(rm), DocxBlock::Media(cm)) => {
                if rm != cm {
                    mismatches.push(ParityMismatch {
                        path: format!("{path}.media[{}]", idx + 1),
                        message: format!(
                            "docx embedded media kind mismatch: reference={rm:?} vs candidate={cm:?}"
                        ),
                    });
                }
            }
            (rb, cb) => {
                mismatches.push(ParityMismatch {
                    path: format!("{path}.block[{}]", idx + 1),
                    message: format!(
                        "docx block kind mismatch: reference={rb:?} vs candidate={cb:?}"
                    ),
                });
            }
        }
    }
    Ok(())
}

fn decode_docx_document(bytes: &[u8]) -> Result<DocxDocument, String> {
    use std::io::Read;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|err| format!("not a docx archive: {err}"))?;
    let mut media_entries = Vec::new();
    for idx in 0..archive.len() {
        let f = archive
            .by_index(idx)
            .map_err(|err| format!("corrupt zip entry {idx}: {err}"))?;
        let name = f
            .name()
            .map_err(|err| format!("corrupt zip entry name {idx}: {err}"))?
            .into_owned();
        if let Some(rest) = name.strip_prefix("word/media/")
            && !rest.is_empty()
            && !name.ends_with('/')
        {
            let ext = Path::new(rest)
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            media_entries.push(ext);
        }
    }
    media_entries.sort();
    let mut entry = archive
        .by_name("word/document.xml")
        .map_err(|err| format!("missing word/document.xml: {err}"))?;
    let mut xml = String::new();
    entry
        .read_to_string(&mut xml)
        .map_err(|err| format!("word/document.xml: {err}"))?;
    let blocks = parse_docx_document_xml(&xml)?;
    Ok(DocxDocument {
        blocks,
        media_entries,
    })
}

enum DocxFrame {
    Table,
    Row(Vec<String>),
    Cell(Vec<String>),
    Para(String),
    TextBox(Vec<String>),
}

fn push_text_to_docx_stack(stack: &mut [DocxFrame], blocks: &mut Vec<DocxBlock>, text: String) {
    if text.is_empty() {
        return;
    }
    for frame in stack.iter_mut().rev() {
        match frame {
            DocxFrame::Para(buf) => {
                if !buf.is_empty() {
                    buf.push(' ');
                }
                buf.push_str(&text);
                return;
            }
            DocxFrame::Cell(parts) | DocxFrame::TextBox(parts) => {
                parts.push(text);
                return;
            }
            DocxFrame::Row(_) | DocxFrame::Table => {}
        }
    }
    blocks.push(DocxBlock::Paragraph(text));
}

fn parse_docx_document_xml(xml: &str) -> Result<Vec<DocxBlock>, String> {
    let bytes = xml.as_bytes();
    let mut blocks: Vec<DocxBlock> = Vec::new();
    let mut open_tags: Vec<String> = Vec::new();
    let mut seen_root = false;
    let mut stack: Vec<DocxFrame> = Vec::new();
    let mut text_depth = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let Some(rel) = xml[i..].find('<') else {
            let tail = &xml[i..];
            if text_depth > 0 {
                let decoded = decode_xml_references(tail)?;
                if let Some(DocxFrame::Para(buf)) = stack
                    .iter_mut()
                    .rev()
                    .find(|f| matches!(f, DocxFrame::Para(_)))
                {
                    buf.push_str(&decoded);
                }
            } else if !tail.trim().is_empty() && open_tags.is_empty() {
                return Err("unexpected non-whitespace text outside root XML element".to_string());
            }
            break;
        };
        let start = i + rel;
        if start > i {
            let chunk = &xml[i..start];
            if text_depth > 0 {
                let decoded = decode_xml_references(chunk)?;
                if let Some(DocxFrame::Para(buf)) = stack
                    .iter_mut()
                    .rev()
                    .find(|f| matches!(f, DocxFrame::Para(_)))
                {
                    buf.push_str(&decoded);
                }
            } else if !chunk.trim().is_empty() && open_tags.is_empty() {
                return Err("unexpected non-whitespace text outside root XML element".to_string());
            }
        }
        let rest = &xml[start..];
        if rest.starts_with("<!--") {
            let end = rest
                .find("-->")
                .ok_or_else(|| "unterminated XML comment".to_string())?;
            i = start + end + 3;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let end = rest
                .find("]]>")
                .ok_or_else(|| "unterminated CDATA section".to_string())?;
            if text_depth > 0
                && let Some(DocxFrame::Para(buf)) = stack
                    .iter_mut()
                    .rev()
                    .find(|f| matches!(f, DocxFrame::Para(_)))
            {
                buf.push_str(&rest[9..end]);
            }
            i = start + end + 3;
            continue;
        }
        if rest.starts_with("<?") {
            let end = rest
                .find("?>")
                .ok_or_else(|| "unterminated processing instruction".to_string())?;
            i = start + end + 2;
            continue;
        }
        if rest.starts_with("<!") {
            return Err("word/document.xml carries a document type declaration".to_string());
        }
        if let Some(closing) = rest.strip_prefix("</") {
            let end = closing
                .find('>')
                .ok_or_else(|| "unterminated XML end tag".to_string())?;
            let tag = closing[..end].trim();
            if tag.is_empty() || tag.chars().any(char::is_whitespace) {
                return Err(format!("malformed XML end tag </{tag}>"));
            }
            let expected = open_tags
                .pop()
                .ok_or_else(|| format!("unexpected closing tag </{tag}> with no open element"))?;
            if expected != tag {
                return Err(format!(
                    "mismatched XML closing tag </{tag}> (expected </{expected}>)"
                ));
            }
            let local = tag.rsplit_once(':').map_or(tag, |(_, l)| l);
            match local {
                "t" => {
                    text_depth = text_depth.saturating_sub(1);
                }
                "p" => {
                    if let Some(DocxFrame::Para(buf)) = stack.pop() {
                        let text = buf.trim().to_string();
                        push_text_to_docx_stack(&mut stack, &mut blocks, text);
                    }
                }
                "tc" => {
                    if let Some(DocxFrame::Cell(parts)) = stack.pop() {
                        let cell_text = parts.join(" ");
                        if let Some(DocxFrame::Row(row)) = stack.last_mut() {
                            row.push(cell_text);
                        } else {
                            push_text_to_docx_stack(&mut stack, &mut blocks, cell_text);
                        }
                    }
                }
                "tr" => {
                    if let Some(DocxFrame::Row(row)) = stack.pop() {
                        // A top-level table row emits a `DocxBlock::TableRow`; a row inside a
                        // nested table (enclosed by an outer `Cell` or `TextBox`) folds its
                        // cells into the enclosing cell so outer row alignment is preserved while
                        // every nested cell value is still compared.
                        let nested_in_cell_or_box = stack
                            .iter()
                            .any(|f| matches!(f, DocxFrame::Cell(_) | DocxFrame::TextBox(_)));
                        if nested_in_cell_or_box {
                            let joined = row
                                .into_iter()
                                .filter(|c| !c.is_empty())
                                .collect::<Vec<_>>()
                                .join(" | ");
                            push_text_to_docx_stack(&mut stack, &mut blocks, joined);
                        } else {
                            blocks.push(DocxBlock::TableRow(row));
                        }
                    }
                }
                "tbl" => {
                    if matches!(stack.last(), Some(DocxFrame::Table)) {
                        stack.pop();
                    }
                }
                "txbxContent" => {
                    if let Some(DocxFrame::TextBox(parts)) = stack.pop() {
                        let joined = parts.join(" ");
                        push_text_to_docx_stack(&mut stack, &mut blocks, joined);
                    }
                }
                _ => {}
            }
            i = start + 2 + end + 1;
            continue;
        }

        // Start or self-closing tag (skip quoted attribute values that may contain `>`).
        let mut j = start + 1;
        while j < bytes.len() && !bytes[j].is_ascii_whitespace() && !matches!(bytes[j], b'>' | b'/')
        {
            j += 1;
        }
        let tag = &xml[start + 1..j];
        if tag.is_empty() {
            return Err("empty XML start tag".to_string());
        }
        let local = tag.rsplit_once(':').map_or(tag, |(_, l)| l);
        let mut in_quote: Option<u8> = None;
        let mut self_closing = false;
        let mut closed = false;
        while j < bytes.len() {
            let b = bytes[j];
            if let Some(q) = in_quote {
                if b == q {
                    in_quote = None;
                }
            } else if b == b'"' || b == b'\'' {
                in_quote = Some(b);
            } else if b == b'>' {
                self_closing = j > start + 1 && bytes[j - 1] == b'/';
                j += 1;
                closed = true;
                break;
            }
            j += 1;
        }
        if in_quote.is_some() {
            return Err(format!("unterminated attribute in <{tag}>"));
        }
        if !closed {
            return Err(format!("unterminated XML start tag <{tag}>"));
        }
        if open_tags.is_empty() {
            if seen_root {
                return Err(format!("multiple root XML elements (<{tag}>)"));
            }
            seen_root = true;
        }
        if !self_closing {
            open_tags.push(tag.to_string());
        }
        match local {
            "tbl" if !self_closing => stack.push(DocxFrame::Table),
            "tr" if !self_closing => stack.push(DocxFrame::Row(Vec::new())),
            "tc" => {
                if self_closing {
                    if let Some(DocxFrame::Row(row)) = stack.last_mut() {
                        row.push(String::new());
                    }
                } else {
                    stack.push(DocxFrame::Cell(Vec::new()));
                }
            }
            "p" if !self_closing => stack.push(DocxFrame::Para(String::new())),
            "txbxContent" if !self_closing => stack.push(DocxFrame::TextBox(Vec::new())),
            "t" if !self_closing => text_depth += 1,
            "drawing" | "pict" | "object" => {
                blocks.push(DocxBlock::Media(local.to_string()));
            }
            "tab" => {
                if let Some(DocxFrame::Para(buf)) = stack
                    .iter_mut()
                    .rev()
                    .find(|f| matches!(f, DocxFrame::Para(_)))
                {
                    buf.push('\t');
                }
            }
            "br" | "cr" => {
                if let Some(DocxFrame::Para(buf)) = stack
                    .iter_mut()
                    .rev()
                    .find(|f| matches!(f, DocxFrame::Para(_)))
                {
                    buf.push(' ');
                }
            }
            _ => {}
        }
        i = j;
    }

    if !seen_root {
        return Err("empty word/document.xml".to_string());
    }
    if !open_tags.is_empty() {
        return Err(format!(
            "truncated word/document.xml: unclosed XML elements {:?}",
            open_tags
        ));
    }
    Ok(blocks)
}

/// Decode two `.xlsx` payloads with calamine and compare sheet names, used ranges, and cells
/// (numbers with `case` tolerances, strings exactly; workbook metadata/timestamps ignored).
pub fn compare_xlsx_bytes(
    case: &DiffCase,
    path: &str,
    reference: &[u8],
    candidate: &[u8],
    mismatches: &mut Vec<ParityMismatch>,
) -> Result<(), String> {
    let rsheets = decode_xlsx(reference).map_err(|err| format!("reference: {err}"))?;
    let csheets = decode_xlsx(candidate).map_err(|err| format!("candidate: {err}"))?;
    compare_spreadsheet_sheets(case, path, &rsheets, &csheets, mismatches);
    Ok(())
}

/// Compare two legacy OLE2 BIFF8 `.xls` workbooks sheet-by-sheet and cell-by-cell with the exact
/// same numeric/date tolerances as [`compare_xlsx_bytes`], failing closed on malformed BIFF8.
pub fn compare_xls_bytes(
    case: &DiffCase,
    path: &str,
    reference: &[u8],
    candidate: &[u8],
    mismatches: &mut Vec<ParityMismatch>,
) -> Result<(), String> {
    let rsheets = decode_xls(reference).map_err(|err| format!("reference: {err}"))?;
    let csheets = decode_xls(candidate).map_err(|err| format!("candidate: {err}"))?;
    compare_spreadsheet_sheets(case, path, &rsheets, &csheets, mismatches);
    Ok(())
}

fn compare_spreadsheet_sheets(
    case: &DiffCase,
    path: &str,
    rsheets: &[(String, XlsxGrid)],
    csheets: &[(String, XlsxGrid)],
    mismatches: &mut Vec<ParityMismatch>,
) {
    let rnames: Vec<&str> = rsheets.iter().map(|(n, _)| n.as_str()).collect();
    let cnames: Vec<&str> = csheets.iter().map(|(n, _)| n.as_str()).collect();
    if rnames != cnames {
        mismatches.push(ParityMismatch {
            path: format!("{path}.sheets"),
            message: format!("sheet names differ: reference={rnames:?} vs candidate={cnames:?}"),
        });
        return;
    }
    for ((name, rgrid), (_, cgrid)) in rsheets.iter().zip(csheets) {
        let sheet_path = format!("{path}.sheet[{name}]");
        let rows = rgrid.len().max(cgrid.len());
        for r in 0..rows {
            let rrow = rgrid.get(r).map_or(&[][..], Vec::as_slice);
            let crow = cgrid.get(r).map_or(&[][..], Vec::as_slice);
            let cols = rrow.len().max(crow.len());
            for c in 0..cols {
                let rv = rrow.get(c).unwrap_or(&XlsxCell::Empty);
                let cv = crow.get(c).unwrap_or(&XlsxCell::Empty);
                let cell_path = format!("{sheet_path}.{}", excel_cell_name(r, c));
                compare_xlsx_cell(case, &cell_path, rv, cv, mismatches);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum XlsxCell {
    Empty,
    Number(f64),
    /// Date/time serial normalized to days since 1899-12-30 (1900 leap-year bug and the
    /// 1904 epoch removed), so equal instants compare equal across date systems.
    DateTime(f64),
    /// Duration in days.
    Duration(f64),
    Text(String),
    DateTimeIso(String),
    DurationIso(String),
    Bool(bool),
    Error(String),
}

/// Days between the 1900 and 1904 Excel epochs.
pub const EXCEL_1904_OFFSET_DAYS: f64 = 1462.0;

/// Normalize an Excel date serial to days since 1899-12-30. In the 1900 system serials
/// below 60 (Jan 1 - Feb 28 1900) are shifted by the fictitious 1900-02-29 (serial 60); in the
/// 1904 system the epoch offset of 1462 days is added.
#[must_use]
pub fn normalize_excel_serial(serial: f64, date1904: bool) -> f64 {
    if date1904 {
        serial + EXCEL_1904_OFFSET_DAYS
    } else if serial < 60.0 {
        serial + 1.0
    } else {
        serial
    }
}

/// `true` when the workbook declares the 1904 date system (`<workbookPr date1904="1"/>`).
pub fn xlsx_uses_1904(bytes: &[u8]) -> Result<bool, String> {
    use std::io::Read;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|err| format!("not an xlsx archive: {err}"))?;
    let Ok(mut entry) = archive.by_name("xl/workbook.xml") else {
        return Ok(false);
    };
    let mut xml = String::new();
    entry
        .read_to_string(&mut xml)
        .map_err(|err| format!("xl/workbook.xml: {err}"))?;
    workbook_xml_uses_1904(&xml)
}

/// SpreadsheetML main namespaces (ECMA-376 transitional and ISO strict).
pub const SPREADSHEETML_NAMESPACES: [&str; 2] = [
    "http://schemas.openxmlformats.org/spreadsheetml/2006/main",
    "http://purl.oclc.org/ooxml/spreadsheetml/main",
];

/// Decode the XML predefined entities (`&amp;` `&lt;` `&gt;` `&quot;` `&apos;`) and character
/// references (`&#49;`, `&#x31;`) of an attribute value; any other reference is malformed.
fn decode_xml_references(raw: &str) -> Result<String, String> {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let semi = after
            .find(';')
            .ok_or_else(|| format!("unterminated XML reference in {raw:?}"))?;
        let name = &after[..semi];
        let decoded = match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let code = if let Some(hex) = name.strip_prefix("#x") {
                    (!hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()))
                        .then(|| u32::from_str_radix(hex, 16).ok())
                        .flatten()
                } else if let Some(dec) = name.strip_prefix('#') {
                    (!dec.is_empty() && dec.bytes().all(|b| b.is_ascii_digit()))
                        .then(|| dec.parse::<u32>().ok())
                        .flatten()
                } else {
                    None
                };
                code.and_then(char::from_u32)
                    .ok_or_else(|| format!("invalid XML reference &{name}; in {raw:?}"))?
            }
        };
        out.push(decoded);
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Namespace URI bound to `prefix` (`""` = the default namespace) by the innermost declaration
/// in `frame` (the current element) or `scopes` (its open ancestors, outermost first).
fn lookup_xml_namespace<'s>(
    prefix: &str,
    frame: &'s [(String, String)],
    scopes: &'s [Vec<(String, String)>],
) -> Option<&'s str> {
    if prefix == "xml" {
        return Some("http://www.w3.org/XML/1998/namespace");
    }
    std::iter::once(frame)
        .chain(scopes.iter().rev().map(Vec::as_slice))
        .find_map(|decls| {
            decls
                .iter()
                .rev()
                .find(|(p, _)| p == prefix)
                .map(|(_, uri)| uri.as_str())
        })
        .filter(|uri| !uri.is_empty())
}

/// Parse `xl/workbook.xml` and report whether its SpreadsheetML `<workbookPr>` element sets the
/// UNPREFIXED `date1904` attribute to a true XML boolean (`1` / `true`, after XML entity and
/// character-reference decoding: `&#49;`, `&#x31;`, `&#x74;rue`).
///
/// Namespace-aware: the element counts only when its namespace is a SpreadsheetML main
/// namespace ([`SPREADSHEETML_NAMESPACES`], default or prefixed), or when it is unprefixed and no
/// default namespace is in scope. A `<vendor:workbookPr xmlns:vendor="urn:other">` is not the
/// workbook properties element, and a prefixed attribute (`x14:date1904`, `vendor:date1904`)
/// is never the SpreadsheetML `date1904`. Depth-aware: only a `<workbookPr>` that is a DIRECT
/// child (depth 1) of a SpreadsheetML `<workbook>` document element counts; one nested in an
/// `<extLst><ext>` payload or any other element is ignored. Real tag/attribute parsing:
/// arbitrary whitespace around `=`, single or double quotes, and comments / CDATA / processing
/// instructions / other elements are skipped; an unbound element prefix, a duplicate attribute,
/// a malformed reference, a mis-nested end tag, a second document element or a document type
/// declaration is an error.
pub fn workbook_xml_uses_1904(xml: &str) -> Result<bool, String> {
    let bytes = xml.as_bytes();
    let mut i = 0usize;
    // Namespace declarations and names of every open element (outermost first).
    let mut scopes: Vec<Vec<(String, String)>> = Vec::new();
    let mut open: Vec<String> = Vec::new();
    let mut root_is_workbook: Option<bool> = None;
    while let Some(rel) = xml[i..].find('<') {
        let start = i + rel;
        let rest = &xml[start..];
        if rest.starts_with("<!--") {
            let end = rest
                .find("-->")
                .ok_or_else(|| "unterminated XML comment".to_string())?;
            i = start + end + 3;
            continue;
        }
        if rest.starts_with("<![CDATA[") {
            let end = rest
                .find("]]>")
                .ok_or_else(|| "unterminated CDATA section".to_string())?;
            i = start + end + 3;
            continue;
        }
        if rest.starts_with("<?") {
            let end = rest
                .find("?>")
                .ok_or_else(|| "unterminated processing instruction".to_string())?;
            i = start + end + 2;
            continue;
        }
        if let Some(closing) = rest.strip_prefix("</") {
            let end = closing
                .find('>')
                .ok_or_else(|| "unterminated XML end tag".to_string())?;
            let closing = closing[..end].trim_end();
            // End tag: it must close the innermost open element, whose namespace
            // declarations then go out of scope.
            if open.pop().as_deref() != Some(closing) {
                return Err(format!("mis-nested end tag </{closing}>"));
            }
            scopes.pop();
            i = start + 2 + end + 1;
            continue;
        }
        if rest.starts_with("<!") {
            // A document type declaration (OOXML parts may not carry one; its internal subset
            // could also hide markup from a `>`-terminated skip).
            return Err("workbook.xml carries a document type declaration".to_string());
        }
        // Start tag: name, then attributes up to `>` / `/>` (quoted values may contain `>`).
        let mut j = start + 1;
        while j < bytes.len() && !bytes[j].is_ascii_whitespace() && !matches!(bytes[j], b'>' | b'/')
        {
            j += 1;
        }
        let name = &xml[start + 1..j];
        let (prefix, local) = name.split_once(':').unwrap_or(("", name));
        let mut attrs: Vec<(&str, String)> = Vec::new();
        let mut self_closing = false;
        loop {
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= bytes.len() {
                return Err(format!("unterminated <{name}> tag"));
            }
            if bytes[j] == b'>' {
                j += 1;
                break;
            }
            if bytes[j] == b'/' {
                self_closing = true;
                j += 1;
                continue;
            }
            let attr_start = j;
            while j < bytes.len()
                && !bytes[j].is_ascii_whitespace()
                && !matches!(bytes[j], b'=' | b'>' | b'/')
            {
                j += 1;
            }
            let attr_name = &xml[attr_start..j];
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= bytes.len() || bytes[j] != b'=' {
                return Err(format!("attribute {attr_name:?} of <{name}> has no value"));
            }
            j += 1;
            while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                j += 1;
            }
            let quote = *bytes
                .get(j)
                .ok_or_else(|| format!("attribute {attr_name:?} of <{name}> has no value"))?;
            if quote != b'"' && quote != b'\'' {
                return Err(format!("attribute {attr_name:?} of <{name}> is not quoted"));
            }
            let value_start = j + 1;
            let value_len = xml[value_start..]
                .find(char::from(quote))
                .ok_or_else(|| format!("unterminated attribute {attr_name:?} of <{name}>"))?;
            if attrs.iter().any(|(seen, _)| *seen == attr_name) {
                return Err(format!("duplicate attribute {attr_name:?} on <{name}>"));
            }
            attrs.push((
                attr_name,
                xml[value_start..value_start + value_len].to_string(),
            ));
            j = value_start + value_len + 1;
        }
        // Namespace declarations made on this element.
        let mut frame: Vec<(String, String)> = Vec::new();
        for (attr, raw) in &attrs {
            if *attr == "xmlns" {
                frame.push((String::new(), decode_xml_references(raw)?));
            } else if let Some(declared) = attr.strip_prefix("xmlns:") {
                frame.push((declared.to_string(), decode_xml_references(raw)?));
            }
        }
        let namespace = lookup_xml_namespace(prefix, &frame, &scopes);
        if !prefix.is_empty() && namespace.is_none() {
            return Err(format!("element <{name}> uses an unbound namespace prefix"));
        }
        let spreadsheetml = match namespace {
            Some(uri) => SPREADSHEETML_NAMESPACES.contains(&uri),
            None => prefix.is_empty(),
        };
        // Depth-aware: the document element must be the SpreadsheetML `<workbook>`, and only
        // its DIRECT child `<workbookPr>` (depth 1) is the workbook properties element; a copy
        // nested deeper (an `<extLst><ext>` payload, any other element) never counts.
        match open.len() {
            0 => {
                if root_is_workbook.is_some() {
                    return Err("workbook.xml has more than one document element".to_string());
                }
                root_is_workbook = Some(local == "workbook" && spreadsheetml);
            }
            1 if root_is_workbook == Some(true) && local == "workbookPr" && spreadsheetml => {
                for (attr, raw) in &attrs {
                    if *attr == "date1904" {
                        let value = decode_xml_references(raw)?;
                        return Ok(matches!(value.trim(), "1" | "true"));
                    }
                }
                return Ok(false);
            }
            _ => {}
        }
        if !self_closing {
            scopes.push(frame);
            open.push(name.to_string());
        }
        i = j;
    }
    Ok(false)
}

type XlsxGrid = Vec<Vec<XlsxCell>>;

fn decode_calamine_range(range: &calamine::Range<calamine::Data>, date1904: bool) -> XlsxGrid {
    use calamine::Data;
    // Anchor the grid at A1 so a shifted used range is reported as a cell drift.
    let mut grid: XlsxGrid = Vec::new();
    if let Some((r0, c0)) = range.start() {
        for (ri, row) in range.rows().enumerate() {
            let abs_r = r0 as usize + ri;
            if grid.len() <= abs_r {
                grid.resize_with(abs_r + 1, Vec::new);
            }
            let mut cells = vec![XlsxCell::Empty; c0 as usize];
            cells.extend(row.iter().map(|cell| match cell {
                Data::Empty => XlsxCell::Empty,
                Data::Int(v) => XlsxCell::Number(*v as f64),
                Data::Float(v) => XlsxCell::Number(*v),
                Data::DateTime(dt) if dt.is_duration() => XlsxCell::Duration(dt.as_f64()),
                Data::DateTime(dt) => {
                    XlsxCell::DateTime(normalize_excel_serial(dt.as_f64(), date1904))
                }
                Data::String(s) => XlsxCell::Text(s.clone()),
                Data::DateTimeIso(s) => XlsxCell::DateTimeIso(s.clone()),
                Data::DurationIso(s) => XlsxCell::DurationIso(s.clone()),
                Data::Bool(b) => XlsxCell::Bool(*b),
                Data::Error(e) => XlsxCell::Error(e.to_string()),
            }));
            while cells.last() == Some(&XlsxCell::Empty) {
                cells.pop();
            }
            grid[abs_r] = cells;
        }
    }
    while grid.last().is_some_and(Vec::is_empty) {
        grid.pop();
    }
    grid
}

fn decode_xlsx(bytes: &[u8]) -> Result<Vec<(String, XlsxGrid)>, String> {
    use calamine::{Reader, Xlsx};
    let date1904 = xlsx_uses_1904(bytes)?;
    let cursor = std::io::Cursor::new(bytes.to_vec());
    let mut workbook: Xlsx<_> = Xlsx::new(cursor).map_err(|err| err.to_string())?;
    let mut out = Vec::new();
    for name in workbook.sheet_names() {
        let range = workbook
            .worksheet_range(&name)
            .map_err(|err| format!("sheet {name:?}: {err}"))?;
        out.push((name, decode_calamine_range(&range, date1904)));
    }
    Ok(out)
}

fn decode_xls(bytes: &[u8]) -> Result<Vec<(String, XlsxGrid)>, String> {
    use calamine::{Reader, Xls};
    const OLE2_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    if !bytes.starts_with(&OLE2_MAGIC) {
        return Err("not an OLE2 BIFF8 .xls workbook".to_string());
    }
    let cursor = std::io::Cursor::new(bytes.to_vec());
    let mut workbook: Xls<_> = Xls::new(cursor).map_err(|err| err.to_string())?;
    let date1904 = workbook.has_1904_epoch();
    let names = workbook.sheet_names();
    if names.is_empty() {
        return Err("BIFF8 workbook contains no worksheets".to_string());
    }
    let mut out = Vec::new();
    for name in names {
        let range = workbook
            .worksheet_range(&name)
            .map_err(|err| format!("sheet {name:?}: {err}"))?;
        out.push((name, decode_calamine_range(&range, date1904)));
    }
    Ok(out)
}

fn compare_xlsx_cell(
    case: &DiffCase,
    path: &str,
    rv: &XlsxCell,
    cv: &XlsxCell,
    mismatches: &mut Vec<ParityMismatch>,
) {
    match (rv, cv) {
        (XlsxCell::Number(a), XlsxCell::Number(b))
        | (XlsxCell::DateTime(a), XlsxCell::DateTime(b))
        | (XlsxCell::Duration(a), XlsxCell::Duration(b)) => {
            if let Err(message) = compare_finite_f64(*a, *b, case.abs_tol, case.rel_tol) {
                mismatches.push(ParityMismatch {
                    path: path.to_string(),
                    message,
                });
            }
        }
        _ if rv == cv => {}
        _ => mismatches.push(ParityMismatch {
            path: path.to_string(),
            message: format!("cell mismatch: reference={rv:?} vs candidate={cv:?}"),
        }),
    }
}

fn excel_cell_name(row: usize, col: usize) -> String {
    let mut letters = Vec::new();
    let mut n = col + 1;
    while n > 0 {
        let rem = (n - 1) % 26;
        letters.push(char::from(b'A' + rem as u8));
        n = (n - 1) / 26;
    }
    letters.reverse();
    format!("{}{}", letters.into_iter().collect::<String>(), row + 1)
}

/// Token of a table cell/line: maximal numeric literals (value + verbatim literal) vs.
/// everything else.
#[derive(Debug, Clone, PartialEq)]
enum TableToken {
    Num(f64, String),
    Text(String),
}

/// 2^53: integers at or beyond it are no longer all exactly representable as f64.
const MAX_EXACT_F64_INTEGER: f64 = 9_007_199_254_740_992.0;

/// A signed arbitrary-precision integer: the decimal exponent of an [`ExactDecimal`] (a literal
/// such as `1e-99999999999999999999` has an exponent no machine integer holds).
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub struct ExpInt {
    negative: bool,
    /// Magnitude digits, most significant first, without leading zeros (zero: empty, never
    /// negative).
    mag: Vec<u8>,
}

impl ExpInt {
    #[must_use]
    pub fn from_i64(value: i64) -> Self {
        let mag = value
            .unsigned_abs()
            .to_string()
            .bytes()
            .map(|b| b - b'0')
            .collect();
        Self::normalized(value < 0, mag)
    }

    /// Parse `[+-]digits` of any length.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let (negative, digits) = match text.as_bytes().first() {
            Some(b'-') => (true, &text[1..]),
            Some(b'+') => (false, &text[1..]),
            _ => (false, text),
        };
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        Some(Self::normalized(
            negative,
            digits.bytes().map(|b| b - b'0').collect(),
        ))
    }

    fn normalized(negative: bool, mut mag: Vec<u8>) -> Self {
        let lead = mag.iter().position(|d| *d != 0).unwrap_or(mag.len());
        mag.drain(..lead);
        Self {
            negative: negative && !mag.is_empty(),
            mag,
        }
    }

    #[must_use]
    pub fn is_zero(&self) -> bool {
        self.mag.is_empty()
    }

    #[must_use]
    pub const fn is_negative(&self) -> bool {
        self.negative
    }

    #[must_use]
    pub fn is_positive(&self) -> bool {
        !self.negative && !self.mag.is_empty()
    }

    #[must_use]
    pub fn negated(&self) -> Self {
        Self::normalized(!self.negative, self.mag.clone())
    }

    #[must_use]
    pub fn plus(&self, other: &Self) -> Self {
        if self.negative == other.negative {
            return Self::normalized(self.negative, big_add(&self.mag, &other.mag));
        }
        match big_cmp(&self.mag, &other.mag) {
            Ordering::Equal => Self::default(),
            Ordering::Greater => Self::normalized(self.negative, big_sub(&self.mag, &other.mag)),
            Ordering::Less => Self::normalized(other.negative, big_sub(&other.mag, &self.mag)),
        }
    }

    #[must_use]
    pub fn minus(&self, other: &Self) -> Self {
        self.plus(&other.negated())
    }

    /// The value as `usize` when it is non-negative and fits.
    fn to_usize(&self) -> Option<usize> {
        if self.negative {
            return None;
        }
        self.mag.iter().try_fold(0usize, |acc, d| {
            acc.checked_mul(10)?.checked_add(usize::from(*d))
        })
    }

    fn from_usize(value: usize) -> Self {
        Self::normalized(false, value.to_string().bytes().map(|b| b - b'0').collect())
    }
}

impl Ord for ExpInt {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self.negative, other.negative) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => big_cmp(&self.mag, &other.mag),
            (true, true) => big_cmp(&other.mag, &self.mag),
        }
    }
}

impl PartialOrd for ExpInt {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Display for ExpInt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.mag.is_empty() {
            return f.write_str("0");
        }
        if self.negative {
            f.write_str("-")?;
        }
        for d in &self.mag {
            write!(f, "{d}")?;
        }
        Ok(())
    }
}

/// An exact arbitrary-precision decimal: `(-1)^negative * digits * 10^exp`, `digits` without
/// leading or trailing zeros (zero is `digits == ""`, never negative) and an ARBITRARY-LENGTH
/// exponent ([`ExpInt`]), so two values are the same number exactly when they are equal
/// (`9007199254740992.0` == `9.007199254740992e15` == `+9007199254740992`, `-0.00` == `0`,
/// `1e-99999999999999999999` != `2e-99999999999999999999`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExactDecimal {
    pub negative: bool,
    pub digits: String,
    /// Decimal exponent of the LAST significant digit.
    pub exp: ExpInt,
}

impl ExactDecimal {
    /// The number zero.
    #[must_use]
    pub fn zero() -> Self {
        Self {
            negative: false,
            digits: String::new(),
            exp: ExpInt::default(),
        }
    }

    /// Parse `[+-]digits[.digits][(e|E)[+-]digits]` (also `.5`, `5.`; the exponent may have any
    /// number of digits), or `None`.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        Self::parse_with_precision(raw).map(|(value, _)| value)
    }

    /// [`Self::parse`] plus the decimal exponent of the least significant WRITTEN digit
    /// (`9.007199254740992e15` -> 0, `9007199254740992.0` -> -1, `1.5e20` -> 19): the literal
    /// spells its value to unit precision when that exponent is `<= 0`.
    #[must_use]
    pub fn parse_with_precision(raw: &str) -> Option<(Self, ExpInt)> {
        let raw = raw.trim();
        let (negative, body) = match raw.as_bytes().first() {
            Some(b'-') => (true, &raw[1..]),
            Some(b'+') => (false, &raw[1..]),
            _ => (false, raw),
        };
        let (mantissa, exponent) = match body.find(['e', 'E']) {
            Some(idx) => (&body[..idx], Some(&body[idx + 1..])),
            None => (body, None),
        };
        let (int_part, frac_part) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        if (int_part.is_empty() && frac_part.is_empty())
            || !int_part.bytes().all(|b| b.is_ascii_digit())
            || !frac_part.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let written_exp = match exponent {
            None => ExpInt::default(),
            Some(text) => ExpInt::parse(text)?,
        };
        let written = written_exp.minus(&ExpInt::from_usize(frac_part.len()));
        let joined = format!("{int_part}{frac_part}");
        let trimmed = joined.trim_start_matches('0');
        let significant = trimmed.trim_end_matches('0');
        if significant.is_empty() {
            return Some((Self::zero(), written));
        }
        let exp = written.plus(&ExpInt::from_usize(trimmed.len() - significant.len()));
        Some((
            Self {
                negative,
                digits: significant.to_string(),
                exp,
            },
            written,
        ))
    }

    /// The EXACT decimal value of a finite `f64` (its binary expansion, `mantissa * 2^e`
    /// written out: `f64::from_bits(1)` is exactly
    /// `4.94065645841246544176568792868221372365059802...e-324` to all 751 digits), or `None`
    /// for a non-finite value.
    #[must_use]
    pub fn from_f64(value: f64) -> Option<Self> {
        if !value.is_finite() {
            return None;
        }
        if value == 0.0 {
            return Some(Self::zero());
        }
        let bits = value.to_bits();
        let negative = bits >> 63 == 1;
        let biased = i64::try_from((bits >> 52) & 0x7ff).unwrap_or(0);
        let fraction = bits & ((1u64 << 52) - 1);
        let (mantissa, e2) = if biased == 0 {
            (fraction, -1074i64)
        } else {
            (fraction | (1u64 << 52), biased - 1075)
        };
        let mut digits: Vec<u8> = mantissa.to_string().bytes().map(|b| b - b'0').collect();
        let exp10 = if e2 >= 0 {
            let mut left = e2;
            while left > 0 {
                let k = left.min(60);
                digits = mul_small(&digits, 1u64 << k);
                left -= k;
            }
            0
        } else {
            // m * 2^e2 = m * 5^(-e2) * 10^e2.
            let mut left = -e2;
            while left > 0 {
                let k = left.min(27);
                digits = mul_small(&digits, 5u64.pow(u32::try_from(k).unwrap_or(0)));
                left -= k;
            }
            e2
        };
        Some(Self::from_digits(negative, digits, ExpInt::from_i64(exp10)))
    }

    /// Normalize `(-1)^negative * digits * 10^exp` (digits most significant first).
    fn from_digits(negative: bool, digits: Vec<u8>, exp: ExpInt) -> Self {
        let lead = digits.iter().position(|d| *d != 0).unwrap_or(digits.len());
        let digits = &digits[lead..];
        let Some(last) = digits.iter().rposition(|d| *d != 0) else {
            return Self::zero();
        };
        let trailing = digits.len() - 1 - last;
        Self {
            negative,
            digits: digits[..=last]
                .iter()
                .map(|d| char::from(b'0' + d))
                .collect(),
            exp: exp.plus(&ExpInt::from_usize(trailing)),
        }
    }

    /// Canonical exact spelling: every zero is `0`; any other value is
    /// `[-]d0[.d1...dk]e<exp>` with one non-zero leading digit, no trailing zeros and an
    /// arbitrary-length exponent (`9007199254740993` -> `9.007199254740993e15`, `1.50` ->
    /// `1.5e0`, `-0.00` -> `0`). Two values are the same number exactly when their canonical
    /// spellings are equal.
    #[must_use]
    pub fn canonical(&self) -> String {
        if self.digits.is_empty() {
            return "0".to_string();
        }
        let scientific = self.exp.plus(&ExpInt::from_usize(self.digits.len() - 1));
        let (lead, rest) = self.digits.split_at(1);
        format!(
            "{}{lead}{}{rest}e{scientific}",
            if self.negative { "-" } else { "" },
            if rest.is_empty() { "" } else { "." },
        )
    }

    /// The value is an integer (no fractional digits).
    #[must_use]
    pub fn is_integer(&self) -> bool {
        !self.exp.is_negative()
    }

    #[must_use]
    pub fn abs(&self) -> Self {
        Self {
            negative: false,
            ..self.clone()
        }
    }

    /// The EXACT order of two decimals (no rounding through `f64`, any exponent).
    #[must_use]
    pub fn cmp_exact(&self, other: &Self) -> Ordering {
        sign_of_sum(
            [self.term(false), other.term(true)]
                .into_iter()
                .flatten()
                .collect(),
        )
    }

    /// `|self| > f64::MAX`, decided EXACTLY against the full 309-digit decimal value of
    /// `f64::MAX` (`1.7976931348623157081452742373170435679807...e308`). A literal such as
    /// `1.7976931348623158e308` lies above it although parsing it as an `f64` rounds DOWN to
    /// `f64::MAX`, so an `f64::is_finite` test cannot see that it is out of range.
    #[must_use]
    pub fn exceeds_f64_range(&self) -> bool {
        static EXACT_F64_MAX: std::sync::OnceLock<ExactDecimal> = std::sync::OnceLock::new();
        let max =
            EXACT_F64_MAX.get_or_init(|| Self::from_f64(f64::MAX).expect("f64::MAX is finite"));
        self.abs().cmp_exact(max) == Ordering::Greater
    }

    /// The exact product.
    #[must_use]
    pub fn times(&self, other: &Self) -> Self {
        if self.digits.is_empty() || other.digits.is_empty() {
            return Self::zero();
        }
        let a: Vec<u8> = self.digits.bytes().map(|b| b - b'0').collect();
        let b: Vec<u8> = other.digits.bytes().map(|b| b - b'0').collect();
        Self::from_digits(
            self.negative != other.negative,
            mul_digits(&a, &b),
            self.exp.plus(&other.exp),
        )
    }

    /// This value (negated when `negate`) as a signed term of an exact sum; `None` for zero.
    fn term(&self, negate: bool) -> Option<Term> {
        (!self.digits.is_empty()).then(|| Term {
            negative: self.negative != negate,
            digits: self.digits.bytes().map(|b| b - b'0').collect(),
            exp: self.exp.clone(),
        })
    }
}

/// One non-zero signed term `(-1)^negative * digits * 10^exp` of an exact sum.
struct Term {
    negative: bool,
    digits: Vec<u8>,
    exp: ExpInt,
}

impl Term {
    /// `10^top` is a strict upper bound of the term's magnitude.
    fn top(&self) -> ExpInt {
        self.exp.plus(&ExpInt::from_usize(self.digits.len()))
    }
}

/// The EXACT sign of a sum of at most nine decimal terms, whatever their exponents: terms are
/// taken in decreasing magnitude and grouped into clusters whose digit ranges overlap or touch;
/// a cluster's exact sum (aligned only across the cluster's own bounded digit span) is a
/// multiple of `10^low` of its lowest digit, so when non-zero it is at least `10^low` while all
/// remaining terms, each below `10^(low - 1)`, sum to less than it: its sign is the sign of the
/// whole sum. A zero cluster passes the decision to the next cluster. No alignment ever spans an
/// exponent gap (`1` vs `1e-99999999999999999999` costs a handful of digits).
fn sign_of_sum(mut terms: Vec<Term>) -> Ordering {
    debug_assert!(
        terms.len() <= 9,
        "the dominance bound needs fewer than ten terms"
    );
    terms.sort_by_key(|t| std::cmp::Reverse(t.top()));
    let one = ExpInt::from_i64(1);
    let mut i = 0usize;
    while i < terms.len() {
        let mut low = terms[i].exp.clone();
        let mut j = i + 1;
        while j < terms.len() && terms[j].top().plus(&one) > low {
            if terms[j].exp < low {
                low = terms[j].exp.clone();
            }
            j += 1;
        }
        let mut positive = vec![0u8];
        let mut negative = vec![0u8];
        for term in &terms[i..j] {
            let shift = term
                .exp
                .minus(&low)
                .to_usize()
                .expect("a cluster spans at most the sum of its terms' digit counts");
            let mut aligned = term.digits.clone();
            aligned.extend(std::iter::repeat_n(0u8, shift));
            if term.negative {
                negative = big_add(&negative, &aligned);
            } else {
                positive = big_add(&positive, &aligned);
            }
        }
        match big_cmp(&positive, &negative) {
            Ordering::Equal => i = j,
            decided => return decided,
        }
    }
    Ordering::Equal
}

/// `|a - b| <= abs_tol + rel_tol * max(|a|, |b|)` decided EXACTLY: the operands are exact
/// decimals and both tolerances are converted from `f64` exactly ([`ExactDecimal::from_f64`]:
/// `f64::from_bits(1)` is its full 751-digit value, never a rounded `4.9e-324`); no quantity is
/// ever rounded to an `f64` that could underflow or overflow (`1e-400` vs `2e-400`,
/// `1e-99999999999999999999`, `1` vs `1 + 1e-323`). An infinite tolerance admits everything; a
/// NaN tolerance nothing (unless the operands are equal).
#[must_use]
pub fn exact_within(a: &ExactDecimal, b: &ExactDecimal, abs_tol: f64, rel_tol: f64) -> bool {
    let terms = |list: &[(&ExactDecimal, bool)]| -> Vec<Term> {
        list.iter()
            .filter_map(|(d, negate)| d.term(*negate))
            .collect()
    };
    let difference = sign_of_sum(terms(&[(a, false), (b, true)]));
    if difference == Ordering::Equal {
        return true;
    }
    if abs_tol == f64::INFINITY || rel_tol == f64::INFINITY {
        return true;
    }
    let (Some(abs), Some(rel)) = (
        ExactDecimal::from_f64(abs_tol),
        ExactDecimal::from_f64(rel_tol),
    ) else {
        return false;
    };
    let (a_abs, b_abs) = (a.abs(), b.abs());
    let larger = if sign_of_sum(terms(&[(&a_abs, false), (&b_abs, true)])) == Ordering::Less {
        b_abs
    } else {
        a_abs
    };
    let relative = rel.times(&larger);
    // abs + rel * max - |a - b| >= 0, with |a - b| = a - b when a > b, else b - a.
    let a_greater = difference == Ordering::Greater;
    sign_of_sum(terms(&[
        (&abs, false),
        (&relative, false),
        (a, a_greater),
        (b, !a_greater),
    ])) != Ordering::Less
}

/// `digits * factor` (digits most significant first).
fn mul_small(digits: &[u8], factor: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(digits.len() + 20);
    let mut carry: u128 = 0;
    for &d in digits.iter().rev() {
        let v = u128::from(d) * u128::from(factor) + carry;
        out.push(u8::try_from(v % 10).unwrap_or(0));
        carry = v / 10;
    }
    while carry > 0 {
        out.push(u8::try_from(carry % 10).unwrap_or(0));
        carry /= 10;
    }
    out.reverse();
    out
}

/// Schoolbook product of two digit strings (most significant first).
fn mul_digits(a: &[u8], b: &[u8]) -> Vec<u8> {
    let mut acc = vec![0u64; a.len() + b.len()];
    for (i, &x) in a.iter().enumerate() {
        if x == 0 {
            continue;
        }
        for (j, &y) in b.iter().enumerate() {
            acc[i + j + 1] += u64::from(x) * u64::from(y);
        }
    }
    let mut carry = 0u64;
    for slot in acc.iter_mut().rev() {
        let v = *slot + carry;
        *slot = v % 10;
        carry = v / 10;
    }
    acc.into_iter()
        .map(|d| u8::try_from(d).unwrap_or(0))
        .collect()
}

fn big_cmp(a: &[u8], b: &[u8]) -> Ordering {
    let a = &a[a.iter().position(|d| *d != 0).unwrap_or(a.len())..];
    let b = &b[b.iter().position(|d| *d != 0).unwrap_or(b.len())..];
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

/// `|a - b|` of two non-negative big integers (most significant digit first).
fn big_sub(a: &[u8], b: &[u8]) -> Vec<u8> {
    let (hi, lo) = if big_cmp(a, b) == Ordering::Less {
        (b, a)
    } else {
        (a, b)
    };
    let mut out = vec![0u8; hi.len()];
    let mut borrow = 0i16;
    for i in 0..hi.len() {
        let x = i16::from(hi[hi.len() - 1 - i]);
        let y = if i < lo.len() {
            i16::from(lo[lo.len() - 1 - i])
        } else {
            0
        };
        let mut d = x - y - borrow;
        borrow = 0;
        if d < 0 {
            d += 10;
            borrow = 1;
        }
        out[hi.len() - 1 - i] = u8::try_from(d).unwrap_or(0);
    }
    out
}

fn big_add(a: &[u8], b: &[u8]) -> Vec<u8> {
    let n = a.len().max(b.len());
    let mut out = vec![0u8; n + 1];
    let mut carry = 0u8;
    for i in 0..n {
        let x = if i < a.len() { a[a.len() - 1 - i] } else { 0 };
        let y = if i < b.len() { b[b.len() - 1 - i] } else { 0 };
        let s = x + y + carry;
        out[n - i] = s % 10;
        carry = s / 10;
    }
    out[0] = carry;
    out
}

/// Compare two numeric literals EXACTLY before any f64 rounding: both are canonicalized to
/// exact decimals ([`ExactDecimal`], arbitrary-length exponents), so
/// - integral values at or beyond 2^53 that both literals spell to unit precision (in ANY
///   spelling: `9007199254740992.0`, `9.007199254740992e15`, `+9007199254740993.00`) must be
///   the same integer exactly (a rounded display such as `1.5e20` keeps the tolerance);
/// - at zero tolerance the two decimals must be exactly equal (`9007199254740993` never equals
///   `9007199254740992.0`, which both round to the same f64; `-0.00` equals `0`);
/// - otherwise `|a - b| <= abs_tol + rel_tol * max(|a|, |b|)` is decided exactly
///   ([`exact_within`]), so literals beyond the f64 range (`1e-400` vs `2e-400`, both `0.0` as
///   f64; `1e400`, `inf` as f64; `1e-99999999999999999999`) and differences below the f64
///   resolution (`1` vs `1.000...0001`) are compared on their exact values.
fn compare_numeric_literals(
    a: f64,
    a_raw: &str,
    b: f64,
    b_raw: &str,
    abs_tol: f64,
    rel_tol: f64,
) -> Result<(), String> {
    let (Some((ad, a_written)), Some((bd, b_written))) = (
        ExactDecimal::parse_with_precision(a_raw),
        ExactDecimal::parse_with_precision(b_raw),
    ) else {
        return compare_finite_f64(a, b, abs_tol, rel_tol);
    };
    let beyond_exact = a.abs() >= MAX_EXACT_F64_INTEGER || b.abs() >= MAX_EXACT_F64_INTEGER;
    if beyond_exact
        && ad.is_integer()
        && bd.is_integer()
        && !a_written.is_positive()
        && !b_written.is_positive()
    {
        return if ad == bd {
            Ok(())
        } else {
            Err(format!(
                "integer literal mismatch beyond 2^53: reference={a_raw} vs candidate={b_raw}"
            ))
        };
    }
    if abs_tol == 0.0 && rel_tol == 0.0 {
        return if ad == bd {
            Ok(())
        } else {
            Err(format!(
                "exact decimal mismatch at zero tolerance: reference={a_raw} vs candidate={b_raw}"
            ))
        };
    }
    if exact_within(&ad, &bd, abs_tol, rel_tol) {
        Ok(())
    } else {
        Err(format!(
            "numeric drift: reference={a_raw} vs candidate={b_raw} (exact |diff| > abs_tol {abs_tol:e} + rel_tol {rel_tol:e} * max(|a|, |b|))"
        ))
    }
}

/// Public entry for exact numeric-literal parity at `(abs_tol, rel_tol)` (CSV / table cells).
pub fn compare_numeric_literal_strings(
    reference: &str,
    candidate: &str,
    abs_tol: f64,
    rel_tol: f64,
) -> Result<(), String> {
    let parse = |raw: &str| -> Result<f64, String> {
        raw.trim()
            .parse::<f64>()
            .map_err(|_| format!("{raw:?} is not a numeric literal"))
    };
    compare_numeric_literals(
        parse(reference)?,
        reference.trim(),
        parse(candidate)?,
        candidate.trim(),
        abs_tol,
        rel_tol,
    )
}

fn tokenize_table_text(input: &str) -> Vec<TableToken> {
    let collapsed = input.split_whitespace().collect::<Vec<_>>().join(" ");
    let bytes = collapsed.as_bytes();
    let mut tokens = Vec::new();
    let mut text = String::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(len) = numeric_literal_len(&bytes[i..], i == 0 || !is_ident_byte(bytes[i - 1]))
            && let Ok(value) = collapsed[i..i + len].parse::<f64>()
        {
            if !text.is_empty() {
                tokens.push(TableToken::Text(std::mem::take(&mut text)));
            }
            tokens.push(TableToken::Num(value, collapsed[i..i + len].to_string()));
            i += len;
            continue;
        }
        let ch = collapsed[i..].chars().next().expect("char boundary");
        text.push(ch);
        i += ch.len_utf8();
    }
    if !text.is_empty() {
        tokens.push(TableToken::Text(text));
    }
    // Alignment whitespace is not semantic in rendered tables, but whitespace BETWEEN two word
    // characters is (`New York` != `NewYork`): such runs collapse to one space; whitespace next
    // to punctuation / markup or at a token edge is dropped.
    tokens
        .into_iter()
        .filter_map(|token| match token {
            TableToken::Text(t) => {
                let normalized = normalize_table_text(&t);
                (!normalized.is_empty()).then_some(TableToken::Text(normalized))
            }
            num => Some(num),
        })
        .collect()
}

/// Keep one space only where whitespace separates two alphanumeric characters.
fn normalize_table_text(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            let start = i;
            while i < chars.len() && chars[i].is_whitespace() {
                i += 1;
            }
            let before = start.checked_sub(1).map(|j| chars[j]);
            let after = chars.get(i).copied();
            if before.is_some_and(char::is_alphanumeric) && after.is_some_and(char::is_alphanumeric)
            {
                out.push(' ');
            }
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

const fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Length of a numeric literal (`-1`, `0.25`, `.5`, `1e-05`) at the start of `bytes`.
fn numeric_literal_len(bytes: &[u8], at_boundary: bool) -> Option<usize> {
    if !at_boundary {
        return None;
    }
    let mut i = 0usize;
    if matches!(bytes.first(), Some(b'-' | b'+')) {
        i += 1;
    }
    let int_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    let mut digits = i - int_start;
    if i < bytes.len() && bytes[i] == b'.' {
        let frac_start = i + 1;
        let mut j = frac_start;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j > frac_start || digits > 0 {
            digits += j - frac_start;
            i = j;
        }
    }
    if digits == 0 {
        return None;
    }
    if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
        let mut j = i + 1;
        if j < bytes.len() && matches!(bytes[j], b'-' | b'+') {
            j += 1;
        }
        let exp_start = j;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j > exp_start {
            i = j;
        }
    }
    Some(i)
}

fn compare_token_lists(
    case: &DiffCase,
    path: &str,
    reference: &[TableToken],
    candidate: &[TableToken],
    mismatches: &mut Vec<ParityMismatch>,
) {
    if reference.len() != candidate.len() {
        mismatches.push(ParityMismatch {
            path: path.to_string(),
            message: format!(
                "token count differs: reference={reference:?} vs candidate={candidate:?}"
            ),
        });
        return;
    }
    for (idx, (rt, ct)) in reference.iter().zip(candidate).enumerate() {
        match (rt, ct) {
            (TableToken::Num(a, a_raw), TableToken::Num(b, b_raw)) => {
                if let Err(message) =
                    compare_numeric_literals(*a, a_raw, *b, b_raw, case.abs_tol, case.rel_tol)
                {
                    mismatches.push(ParityMismatch {
                        path: format!("{path}.token[{idx}]"),
                        message,
                    });
                }
            }
            (TableToken::Text(a), TableToken::Text(b)) if a == b => {}
            _ => mismatches.push(ParityMismatch {
                path: format!("{path}.token[{idx}]"),
                message: format!("token mismatch: reference={rt:?} vs candidate={ct:?}"),
            }),
        }
    }
}

/// `line` without its LaTeX comment (from the first `%` not escaped as `\%` to end of line).
#[must_use]
pub fn strip_latex_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'%' => return &line[..i],
            _ => i += 1,
        }
    }
    line
}

/// Strip wall-clock creation timestamp inside an RTF `{\creatim\yr...\mo...\dy...\hr...\min...}`
/// metadata group while keeping all surrounding RTF metadata and table text intact.
fn normalize_rtf_creatim(line: &str) -> std::borrow::Cow<'_, str> {
    let marker = "{\\creatim\\yr";
    let Some(start) = line.find(marker) else {
        return std::borrow::Cow::Borrowed(line);
    };
    let after = &line[start + marker.len()..];
    let Some(rel_end) = after.find('}') else {
        return std::borrow::Cow::Borrowed(line);
    };
    let payload = &after[..rel_end];
    // Require strictly RTF timestamp fields (`\yr`, `\mo`, `\dy`, `\hr`, `\min`, digits).
    let valid_ts = payload.bytes().all(|b| {
        b.is_ascii_digit()
            || b == b'\\'
            || matches!(b, b'y' | b'r' | b'm' | b'o' | b'd' | b'h' | b'i' | b'n')
    });
    if !valid_ts {
        return std::borrow::Cow::Borrowed(line);
    }
    let mut out = String::with_capacity(line.len());
    out.push_str(&line[..start]);
    out.push_str("{\\creatim}");
    out.push_str(&after[rel_end + 1..]);
    std::borrow::Cow::Owned(out)
}

fn table_lines(text: &str, decoder: OutputDecoder) -> Vec<String> {
    let normalized = text.replace("\r\n", "\n");
    let is_rtf = normalized.trim_start().starts_with("{\\rtf");
    let mut lines: Vec<String> = Vec::new();
    for raw in normalized.lines() {
        if decoder == OutputDecoder::LatexTable {
            // `%` comments are not table content (writers stamp dates / times / paths there);
            // a comment-only line is dropped entirely.
            let code = strip_latex_comment(raw);
            if code.trim().is_empty() && !raw.trim().is_empty() {
                continue;
            }
            // Normalize cell boundaries so column padding never matters.
            let cells: Vec<&str> = code.split('&').map(str::trim).collect();
            lines.push(cells.join(" & "));
        } else if is_rtf {
            lines.push(normalize_rtf_creatim(raw.trim_end()).into_owned());
        } else {
            lines.push(raw.trim_end().to_string());
        }
    }
    while lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    lines
}

/// Compare text or LaTeX tables line-by-line with tokenized numeric tolerance.
pub fn compare_text_table_bytes(
    case: &DiffCase,
    path: &str,
    reference: &[u8],
    candidate: &[u8],
    decoder: OutputDecoder,
    mismatches: &mut Vec<ParityMismatch>,
) -> Result<(), String> {
    let rtext = std::str::from_utf8(reference).map_err(|_| "reference is not UTF-8".to_string())?;
    let ctext = std::str::from_utf8(candidate).map_err(|_| "candidate is not UTF-8".to_string())?;
    let rlines = table_lines(rtext, decoder);
    let clines = table_lines(ctext, decoder);
    if rlines.len() != clines.len() {
        mismatches.push(ParityMismatch {
            path: path.to_string(),
            message: format!(
                "table line count differs: reference={} vs candidate={}",
                rlines.len(),
                clines.len()
            ),
        });
    }
    for (idx, (rl, cl)) in rlines.iter().zip(&clines).enumerate() {
        compare_token_lists(
            case,
            &format!("{path}.line[{}]", idx + 1),
            &tokenize_table_text(rl),
            &tokenize_table_text(cl),
            mismatches,
        );
    }
    Ok(())
}

/// Compare CSV tables cell-by-cell (`="..."` Excel guards stripped, numeric tolerance).
pub fn compare_csv_bytes(
    case: &DiffCase,
    path: &str,
    reference: &[u8],
    candidate: &[u8],
    mismatches: &mut Vec<ParityMismatch>,
) -> Result<(), String> {
    let rtext = std::str::from_utf8(reference).map_err(|_| "reference is not UTF-8".to_string())?;
    let ctext = std::str::from_utf8(candidate).map_err(|_| "candidate is not UTF-8".to_string())?;
    let rrows = parse_csv(rtext)?;
    let crows = parse_csv(ctext)?;
    if rrows.len() != crows.len() {
        mismatches.push(ParityMismatch {
            path: path.to_string(),
            message: format!(
                "CSV row count differs: reference={} vs candidate={}",
                rrows.len(),
                crows.len()
            ),
        });
    }
    for (ri, (rrow, crow)) in rrows.iter().zip(&crows).enumerate() {
        compare_csv_row(case, path, ri, rrow, crow, mismatches);
    }
    Ok(())
}

/// True iff `s` is an exact `esttab, csv page` wall-clock timestamp comment:
/// `% DD Mon YYYY HH:MM:SS` (e.g. `% 16 Dec 2026 09:47:06`).
fn is_esttab_csv_page_timestamp(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("% ") else {
        return false;
    };
    let parts: Vec<&str> = rest.split_whitespace().collect();
    if parts.len() != 4 {
        return false;
    }
    let day_ok = matches!(parts[0].len(), 1 | 2)
        && parts[0].bytes().all(|b| b.is_ascii_digit())
        && parts[0].parse::<u8>().is_ok_and(|d| (1..=31).contains(&d));
    let mon_ok = matches!(
        parts[1],
        "Jan"
            | "Feb"
            | "Mar"
            | "Apr"
            | "May"
            | "Jun"
            | "Jul"
            | "Aug"
            | "Sep"
            | "Oct"
            | "Nov"
            | "Dec"
    );
    let year_ok = parts[2].len() == 4 && parts[2].bytes().all(|b| b.is_ascii_digit());
    let time_parts: Vec<&str> = parts[3].split(':').collect();
    let time_ok = time_parts.len() == 3
        && time_parts
            .iter()
            .all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_digit()))
        && time_parts[0].parse::<u8>().is_ok_and(|h| h <= 23)
        && time_parts[1].parse::<u8>().is_ok_and(|m| m <= 59)
        && time_parts[2].parse::<u8>().is_ok_and(|sec| sec <= 59);
    day_ok && mon_ok && year_ok && time_ok
}

/// Compare CSV row `ri` (0-based) of both engines in place: field count, then every field
/// (numeric literals within the case tolerance on their exact decimals, text verbatim, and
/// Excel-guard `="..."` presence matched strictly).
fn compare_csv_row(
    case: &DiffCase,
    path: &str,
    ri: usize,
    rrow: &[CsvField],
    crow: &[CsvField],
    mismatches: &mut Vec<ParityMismatch>,
) {
    if rrow.len() != crow.len() {
        mismatches.push(ParityMismatch {
            path: format!("{path}.row[{}]", ri + 1),
            message: format!(
                "CSV field count differs: reference={} vs candidate={}",
                rrow.len(),
                crow.len()
            ),
        });
        return;
    }
    if ri == 0
        && rrow.len() == 1
        && rrow[0].excel_guarded == crow[0].excel_guarded
        && is_esttab_csv_page_timestamp(&rrow[0].value)
        && is_esttab_csv_page_timestamp(&crow[0].value)
    {
        return;
    }
    for (ci, (rf, cf)) in rrow.iter().zip(crow).enumerate() {
        let cell_path = format!("{path}.row[{}].col[{}]", ri + 1, ci + 1);
        if rf.excel_guarded != cf.excel_guarded {
            mismatches.push(ParityMismatch {
                path: cell_path,
                message: format!(
                    "CSV Excel-guard mismatch: reference={} vs candidate={}",
                    rf.display_for_err(),
                    cf.display_for_err()
                ),
            });
            continue;
        }
        let (rv, cv) = if rf.excel_guarded {
            (rf.value.as_str(), cf.value.as_str())
        } else {
            (
                strip_rfc4180_excel_guard(&rf.value),
                strip_rfc4180_excel_guard(&cf.value),
            )
        };
        match (csv_numeric_field(rv), csv_numeric_field(cv)) {
            (Some(a), Some(b)) => {
                if let Err(message) =
                    compare_numeric_literals(a, rv.trim(), b, cv.trim(), case.abs_tol, case.rel_tol)
                {
                    mismatches.push(ParityMismatch {
                        path: cell_path,
                        message,
                    });
                }
            }
            // Text fields are compared verbatim (no whitespace squeezing or tokenizing).
            _ if rv == cv => {}
            _ => mismatches.push(ParityMismatch {
                path: cell_path,
                message: format!(
                    "CSV field mismatch: reference={} vs candidate={}",
                    rf.display_for_err(),
                    cf.display_for_err()
                ),
            }),
        }
    }
}

/// [`compare_csv_bytes`] for a ROW-ORDER-INVARIANT output (written by an unstable sort): the
/// header row (row 1: the column names, in exact order) is compared in place, and the data rows
/// as a 1-to-1 multiset of whole rows (every field of every row: text verbatim, numeric
/// literals within the case tolerance on their exact decimals; see [`match_row_multisets`]).
pub fn compare_csv_row_multiset_bytes(
    case: &DiffCase,
    path: &str,
    reference: &[u8],
    candidate: &[u8],
    mismatches: &mut Vec<ParityMismatch>,
) -> Result<(), String> {
    let rtext = std::str::from_utf8(reference).map_err(|_| "reference is not UTF-8".to_string())?;
    let ctext = std::str::from_utf8(candidate).map_err(|_| "candidate is not UTF-8".to_string())?;
    let rrows = parse_csv(rtext)?;
    let crows = parse_csv(ctext)?;
    if rrows.len() != crows.len() {
        mismatches.push(ParityMismatch {
            path: path.to_string(),
            message: format!(
                "CSV row count differs: reference={} vs candidate={}",
                rrows.len(),
                crows.len()
            ),
        });
    }
    let (Some((rheader, rdata)), Some((cheader, cdata))) =
        (rrows.split_first(), crows.split_first())
    else {
        return Ok(());
    };
    compare_csv_row(case, path, 0, rheader, cheader, mismatches);
    let cells = |rows: &[Vec<CsvField>]| -> Vec<Vec<RowCell>> {
        rows.iter().map(|row| csv_row_cells(row)).collect()
    };
    let outcome = match_row_multisets(&cells(rdata), &cells(cdata), case.abs_tol, case.rel_tol);
    let render = |rows: &[Vec<CsvField>], i: usize| -> String {
        let joined = rows[i]
            .iter()
            .map(|f| f.value.as_str())
            .collect::<Vec<_>>()
            .join(",");
        format!("row {}: {joined}", i + 2)
    };
    report_row_multiset(
        &format!("{path}.rows"),
        "CSV data row",
        (rdata.len(), cdata.len()),
        &outcome,
        (case.abs_tol, case.rel_tol),
        |i| render(rdata, i),
        |i| render(cdata, i),
        mismatches,
    );
    Ok(())
}

/// The `f64` value of a CSV field that is exactly ONE numeric literal (surrounding spaces
/// allowed). Numeric-ness is decided on the EXACT decimal ([`ExactDecimal::parse`]), never on
/// the `f64`: a literal beyond the `f64` range (`1e400`, `-1.0000001e400`, whose `f64` is
/// `±inf`) is still a number, so [`compare_csv_bytes`] routes it through the exact
/// arbitrary-precision comparator and semantic references count and digest it, instead of
/// treating it as verbatim text.
fn csv_numeric_field(field: &str) -> Option<f64> {
    let trimmed = field.trim();
    let len = numeric_literal_len(trimmed.as_bytes(), true)?;
    if len != trimmed.len() {
        return None;
    }
    ExactDecimal::parse(trimmed)?;
    trimmed.parse::<f64>().ok()
}

/// One parsed CSV cell, preserving whether it was wrapped in an Excel formula guard `="..."`
/// (as emitted by `esttab, csv`) so numeric tolerance applies ONLY to genuinely Excel-guarded
/// fields and guarded vs unguarded fields are never treated as equal.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CsvField {
    value: String,
    excel_guarded: bool,
}

impl CsvField {
    fn display_for_err(&self) -> String {
        if self.excel_guarded {
            format!("{:?}", format!("={}", self.value))
        } else {
            format!("{:?}", self.value)
        }
    }
}

fn parse_csv(text: &str) -> Result<Vec<Vec<CsvField>>, String> {
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut excel_guarded = false;
    let mut guard_closed = false;
    let mut chars = text.chars().peekable();
    let mut row_has_content = false;
    let flush_field = |row: &mut Vec<CsvField>,
                       field: &mut String,
                       excel_guarded: &mut bool,
                       guard_closed: &mut bool| {
        let guarded = *excel_guarded && *guard_closed;
        let value = std::mem::take(field);
        row.push(CsvField {
            value,
            excel_guarded: guarded,
        });
        *excel_guarded = false;
        *guard_closed = false;
    };
    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if chars.peek() == Some(&'"') {
                    field.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                    if excel_guarded {
                        guard_closed = true;
                    }
                }
            } else {
                field.push(ch);
            }
            continue;
        }
        // If an `="..."` field has unexpected trailing characters before the delimiter/newline,
        // demote it back to a plain unguarded literal so it cannot falsely match `="..."`.
        if guard_closed && !matches!(ch, ',' | '\r' | '\n') {
            let inner = std::mem::take(&mut field);
            field.push_str("=\"");
            field.push_str(&inner);
            field.push('"');
            excel_guarded = false;
            guard_closed = false;
        }
        match ch {
            '=' if field.is_empty() && !excel_guarded && chars.peek() == Some(&'"') => {
                chars.next(); // consume opening `"`
                in_quotes = true;
                excel_guarded = true;
                row_has_content = true;
            }
            '"' => {
                in_quotes = true;
                row_has_content = true;
            }
            ',' => {
                flush_field(&mut row, &mut field, &mut excel_guarded, &mut guard_closed);
                row_has_content = true;
            }
            '\r' => {}
            '\n' => {
                if row_has_content || !field.is_empty() || excel_guarded {
                    flush_field(&mut row, &mut field, &mut excel_guarded, &mut guard_closed);
                    rows.push(std::mem::take(&mut row));
                }
                row_has_content = false;
            }
            _ => {
                field.push(ch);
                row_has_content = true;
            }
        }
    }
    if in_quotes {
        return Err("unterminated quoted CSV field".to_string());
    }
    if row_has_content || !field.is_empty() || excel_guarded {
        flush_field(&mut row, &mut field, &mut excel_guarded, &mut guard_closed);
        rows.push(row);
    }
    Ok(rows)
}

/// Unwrap an RFC-4180 quoted Excel formula guard (`"=""0.5"""` -> decoded `="0.5"` -> `0.5`).
fn strip_rfc4180_excel_guard(field: &str) -> &str {
    field
        .strip_prefix("=\"")
        .and_then(|rest| rest.strip_suffix('"'))
        .unwrap_or(field)
}

/// CSV rows (Excel `="..."` guards stripped) for semantic references.
pub(crate) fn csv_rows_for_reference(text: &str) -> Result<Vec<Vec<String>>, String> {
    Ok(parse_csv(text)?
        .into_iter()
        .map(|row| row.into_iter().map(|field| field.value).collect())
        .collect())
}

/// Numeric value of a CSV field that is exactly one numeric literal.
pub(crate) fn csv_field_number(field: &str) -> Option<f64> {
    csv_numeric_field(field)
}

/// Per-line table tokens `(Some(value), literal)` / `(None, text)` for semantic references.
pub(crate) fn table_line_tokens(
    text: &str,
    decoder: OutputDecoder,
) -> Vec<Vec<(Option<f64>, String)>> {
    table_lines(text, decoder)
        .iter()
        .map(|line| {
            tokenize_table_text(line)
                .into_iter()
                .map(|token| match token {
                    TableToken::Num(v, raw) => (Some(v), raw),
                    TableToken::Text(t) => (None, t),
                })
                .collect()
        })
        .filter(|tokens: &Vec<(Option<f64>, String)>| !tokens.is_empty())
        .collect()
}

/// Decoded xlsx cells `(kind, numeric value, text)` per sheet for semantic references.
pub(crate) type XlsxReferenceSheet = (String, Vec<Vec<(String, Option<f64>, String)>>);

pub(crate) fn xlsx_cells_for_reference(bytes: &[u8]) -> Result<Vec<XlsxReferenceSheet>, String> {
    Ok(decode_xlsx(bytes)?
        .into_iter()
        .map(|(name, grid)| {
            let rows = grid
                .into_iter()
                .map(|row| {
                    row.into_iter()
                        .map(|cell| match cell {
                            XlsxCell::Empty => ("empty".to_string(), None, String::new()),
                            XlsxCell::Number(v) => ("number".to_string(), Some(v), String::new()),
                            XlsxCell::DateTime(v) => {
                                ("datetime".to_string(), Some(v), String::new())
                            }
                            XlsxCell::Duration(v) => {
                                ("duration".to_string(), Some(v), String::new())
                            }
                            XlsxCell::Text(t) => ("text".to_string(), None, t),
                            XlsxCell::DateTimeIso(t) => ("datetime_iso".to_string(), None, t),
                            XlsxCell::DurationIso(t) => ("duration_iso".to_string(), None, t),
                            XlsxCell::Bool(b) => ("bool".to_string(), None, b.to_string()),
                            XlsxCell::Error(e) => ("error".to_string(), None, e),
                        })
                        .collect()
                })
                .collect();
            (name, rows)
        })
        .collect())
}

fn prefix_mismatches(prefix: &str, local: Vec<ParityMismatch>, out: &mut Vec<ParityMismatch>) {
    out.extend(local.into_iter().map(|m| ParityMismatch {
        path: format!("{prefix}.{}", m.path),
        message: m.message,
    }));
}

/// Compare whole (possibly multi-checkpoint) runs: every checkpoint with
/// [`compare_observations`] (expected `_rc` per `DiffCase::expected_rc_for_checkpoint`), then
/// the EOF contract (`eof_completed`, `eof_rc`, `require_eof_completion`, `expected_eof_rc`).
/// A script without any marker line is refused: results are read at the markers, so such a case
/// would pass while comparing none of them.
pub fn compare_runs(
    case: &DiffCase,
    reference: &CapturedRun,
    candidate: &CapturedRun,
) -> Result<(), ParityReport> {
    let mut mismatches = Vec::new();
    match case.expected_checkpoint_count() {
        Ok(0) => mismatches.push(ParityMismatch {
            path: "case.checkpoints".to_string(),
            message: format!(
                "the script has no standalone {:?} line, so none of the results is compared",
                case.observation_marker.trim()
            ),
        }),
        Ok(expected) => {
            for (label, run) in [("reference", reference), ("candidate", candidate)] {
                if run.checkpoints.len() != expected {
                    mismatches.push(ParityMismatch {
                        path: format!("{label}.checkpoints.len"),
                        message: format!(
                            "{label} captured {} checkpoint(s) but the case declares exactly {expected}",
                            run.checkpoints.len()
                        ),
                    });
                }
            }
        }
        Err(message) => mismatches.push(ParityMismatch {
            path: "case.checkpoints".to_string(),
            message: format!("cannot derive the expected checkpoint count: {message}"),
        }),
    }
    if reference.checkpoints.len() != candidate.checkpoints.len() {
        mismatches.push(ParityMismatch {
            path: "checkpoints.len".to_string(),
            message: format!(
                "checkpoint count differs: reference={} vs candidate={}",
                reference.checkpoints.len(),
                candidate.checkpoints.len()
            ),
        });
    }
    let mut view = case.comparator_view();
    for (k, (r, c)) in reference
        .checkpoints
        .iter()
        .zip(&candidate.checkpoints)
        .enumerate()
    {
        view.expected_rc = case.expected_rc_for_checkpoint(k);
        if let Err(report) = compare_observation_contract(&view, r, c) {
            prefix_mismatches(
                &format!("checkpoints[{k}]"),
                report.mismatches,
                &mut mismatches,
            );
        }
    }

    for (label, run) in [("reference", reference), ("candidate", candidate)] {
        if case.require_eof_completion && !run.eof_completed {
            mismatches.push(ParityMismatch {
                path: format!("{label}.eof_completed"),
                message: format!(
                    "{label} did not run to end-of-file (eof_rc={}, diagnostic={:?})",
                    run.eof_rc, run.eof_diagnostic
                ),
            });
        }
        if let Some(expected) = case.expected_eof_rc
            && run.eof_rc != expected
        {
            mismatches.push(ParityMismatch {
                path: format!("{label}.eof_rc"),
                message: format!(
                    "expected_eof_rc={expected} but {label} eof_rc={}",
                    run.eof_rc
                ),
            });
        }
    }
    if reference.eof_completed != candidate.eof_completed {
        mismatches.push(ParityMismatch {
            path: "eof_completed".to_string(),
            message: format!(
                "reference eof_completed={} != candidate eof_completed={}",
                reference.eof_completed, candidate.eof_completed
            ),
        });
    }
    if reference.eof_rc != candidate.eof_rc {
        mismatches.push(ParityMismatch {
            path: "eof_rc".to_string(),
            message: format!(
                "reference eof_rc={} != candidate eof_rc={}",
                reference.eof_rc, candidate.eof_rc
            ),
        });
    }

    if mismatches.is_empty() {
        Ok(())
    } else {
        Err(ParityReport {
            case_id: case.case_id.clone(),
            mismatches,
        })
    }
}

fn normalize_newlines(s: &str) -> String {
    s.replace("\r\n", "\n")
}

#[cfg(test)]
mod exact_tolerance_tests {
    use super::{ExactDecimal, ExpInt, compare_finite_f64, exact_within};

    #[test]
    fn from_f64_is_the_exact_binary_expansion() {
        let cases: [(f64, &str); 7] = [
            (0.5, "5e-1"),
            (
                0.1,
                "1.000000000000000055511151231257827021181583404541015625e-1",
            ),
            (-3.0, "-3e0"),
            (9_007_199_254_740_992.0, "9.007199254740992e15"),
            (2f64.powi(70), "1.180591620717411303424e21"),
            (0.0, "0"),
            (-0.0, "0"),
        ];
        for (value, canonical) in cases {
            assert_eq!(
                ExactDecimal::from_f64(value).unwrap().canonical(),
                canonical,
                "{value:e}"
            );
        }
        assert!(ExactDecimal::from_f64(f64::INFINITY).is_none());
        assert!(ExactDecimal::from_f64(f64::NAN).is_none());
        // f64::MAX = (2^53 - 1) * 2^971: 309 integer digits.
        let max = ExactDecimal::from_f64(f64::MAX).unwrap();
        assert!(max.is_integer());
        assert!(max.canonical().starts_with("1.7976931348623157081"));
        assert!(max.canonical().ends_with("e308"));
    }

    #[test]
    fn exponents_have_arbitrary_length() {
        let big = ExpInt::parse("-99999999999999999999").unwrap();
        assert!(big < ExpInt::from_i64(i64::MIN));
        assert_eq!(
            big.plus(&ExpInt::from_i64(1)).to_string(),
            "-99999999999999999998"
        );
        assert_eq!(big.minus(&big).to_string(), "0");
        assert_eq!(ExpInt::parse("-0").unwrap(), ExpInt::from_i64(0));
        assert_eq!(
            ExactDecimal::parse("123.4500e-99999999999999999999")
                .unwrap()
                .canonical(),
            "1.2345e-99999999999999999997"
        );
        assert_eq!(ExactDecimal::parse("-000.000e5").unwrap().canonical(), "0");
        assert!(ExactDecimal::parse("1e").is_none());
        assert!(ExactDecimal::parse(".").is_none());
        assert!(ExactDecimal::parse("1e+-5").is_none());
    }

    #[test]
    fn f64_tolerance_check_falls_back_to_exact_arithmetic() {
        let min_subnormal = f64::from_bits(1);
        // Subnormal differences the f64 path cannot be trusted with.
        assert!(compare_finite_f64(5e-324, 1e-323, min_subnormal, 0.0).is_ok());
        assert!(compare_finite_f64(5e-324, 1.5e-323, min_subnormal, 0.0).is_err());
        // Exact boundary: 1 vs 1 + 2^-52 at abs = 2^-52 passes, at the next smaller f64 fails.
        let ulp = f64::EPSILON;
        let next = 1.0 + ulp;
        assert!(compare_finite_f64(1.0, next, ulp, 0.0).is_ok());
        assert!(compare_finite_f64(1.0, next, f64::from_bits(ulp.to_bits() - 1), 0.0).is_err());
        // `|a - b|` and the bound overflow in f64 but are decided exactly.
        assert!(compare_finite_f64(1e308, -1e308, 0.0, 1.0).is_err());
        assert!(compare_finite_f64(1e308, -1e308, 0.0, 2.0).is_ok());
        assert!(compare_finite_f64(f64::MAX, -f64::MAX, f64::MAX, 1.0).is_ok());
        // The relative bound underflows in f64 (1e-6 * 2e-310 is below the subnormal range).
        assert!(compare_finite_f64(1e-310, 2e-310, 0.0, 1e-6).is_err());
        assert!(compare_finite_f64(1e-310, 1e-310 + min_subnormal, 0.0, 1.0).is_ok());
        // Ordinary values keep the f64 decision.
        assert!(compare_finite_f64(1.0, 1.000_000_1, 0.0, 1e-6).is_ok());
        assert!(compare_finite_f64(1.0, 1.001, 0.0, 1e-6).is_err());
        assert!(compare_finite_f64(f64::NAN, 1.0, 1.0, 1.0).is_err());
        assert!(compare_finite_f64(1.0, 2.0, f64::NAN, 0.0).is_err());
        assert!(compare_finite_f64(1.0, 1e300, f64::INFINITY, 0.0).is_ok());
        let one = ExactDecimal::from_f64(1.0).unwrap();
        assert!(exact_within(&one, &one, 0.0, 0.0));
    }
}
