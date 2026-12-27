//! Read-only dataset diagnostic helpers for workbench inspection without mutating `r()`, `e()`,
//! sort order, or execution history.
//!
//! - [`merge_column_counts`]: single-pass tally of observed merge indicator codes (`1..=5`,
//!   other finite numbers, and missing) with the 1-based first observation of each bucket and the
//!   column's attached value labels.
//! - [`panel_declaration`]: currently valid `xtset` / `tsset` declaration (`panel_var`,
//!   `time_var`, `delta`).
//! - [`first_panel_gap`]: read-only linear search over sorted declared panel/time keys returning
//!   the first observation whose consecutive finite time step exceeds the declared `delta`.

use serde::{Deserialize, Serialize};

use crate::dataset::{StataDataset, StataNum, ts_ops};
use crate::session::SessionError;

/// Bucket kind inside [`MergeCountEntry`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MergeCountKind {
    /// Exact integer code in `1..=5`.
    Code,
    /// Any other finite numeric value outside `1..=5` or non-integer.
    Other,
    /// Any numeric missing value (`.` or `.a`..`.z`).
    Missing,
}

/// One observed category of a merge indicator column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeCountEntry {
    pub kind: MergeCountKind,
    /// Integer code `1..=5` when `kind == MergeCountKind::Code`, else `None`.
    pub code: Option<i32>,
    /// Value label attached to `code` from the dataset's label map, if any.
    pub label: Option<String>,
    pub count: u64,
    /// 1-based observation number of the first row in this bucket.
    pub first_obs: u64,
}

/// Result of [`merge_column_counts`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeCounts {
    pub var: String,
    pub label: Option<String>,
    pub value_label: Option<String>,
    pub total_obs: u64,
    pub counts: Vec<MergeCountEntry>,
}

/// Valid declared `xtset` / `tsset` panel-time metadata on the active dataset.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PanelDeclaration {
    pub panel_var: Option<String>,
    pub time_var: String,
    pub delta: f64,
}

/// Result of [`first_panel_gap`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PanelGap {
    pub panel_var: Option<String>,
    pub time_var: String,
    pub delta: f64,
    pub found: bool,
    /// 1-based observation number of the first row immediately after the gap.
    pub row_1based: Option<u64>,
    pub panel_value: Option<f64>,
    pub panel_label: Option<String>,
    pub prev_time: Option<f64>,
    pub next_time: Option<f64>,
}

/// Return the declared `xtset` / `tsset` panel-time layout when the declared time variable (and
/// optional panel variable) still exist as numeric columns in `dataset`.
#[must_use]
pub fn panel_declaration(dataset: &StataDataset) -> Option<PanelDeclaration> {
    let time_var = dataset.ts_var()?;
    let tvar = dataset.variable(time_var)?;
    if !tvar.storage_type().is_numeric() {
        return None;
    }
    let panel_var = match dataset.ts_panel() {
        Some(p) => {
            let pvar = dataset.variable(p)?;
            if !pvar.storage_type().is_numeric() {
                return None;
            }
            Some(p.to_string())
        }
        None => None,
    };
    Some(PanelDeclaration {
        panel_var,
        time_var: time_var.to_string(),
        delta: ts_ops::ts_delta(dataset),
    })
}

/// Tally observed merge indicator codes (`1..=5`, other finite values, missing) in a single
/// read-only scan of `var_name`.
pub fn merge_column_counts(
    dataset: &StataDataset,
    var_name: &str,
) -> Result<MergeCounts, SessionError> {
    let var = dataset
        .variable(var_name)
        .ok_or_else(|| SessionError::runtime(111, format!("variable {var_name} not found")))?;
    if !var.storage_type().is_numeric() {
        return Err(SessionError::type_mismatch(format!(
            "variable {var_name} must be numeric"
        )));
    }
    let data = var.data();
    let mut code_counts = [0u64; 5];
    let mut code_first: [Option<u64>; 5] = [None; 5];
    let mut other_count = 0u64;
    let mut other_first: Option<u64> = None;
    let mut missing_count = 0u64;
    let mut missing_first: Option<u64> = None;

    let n_obs = dataset.n_obs();
    for row in 0..n_obs {
        let obs_1based = (row + 1) as u64;
        match data.get_num(row) {
            Some(StataNum::Finite(v)) if v.fract() == 0.0 && (1.0..=5.0).contains(&v) => {
                let idx = (v as usize) - 1;
                code_counts[idx] += 1;
                if code_first[idx].is_none() {
                    code_first[idx] = Some(obs_1based);
                }
            }
            Some(StataNum::Finite(_)) => {
                other_count += 1;
                if other_first.is_none() {
                    other_first = Some(obs_1based);
                }
            }
            Some(StataNum::Missing(_)) | None => {
                missing_count += 1;
                if missing_first.is_none() {
                    missing_first = Some(obs_1based);
                }
            }
        }
    }

    let label_map = var
        .value_label_name
        .as_deref()
        .and_then(|name| dataset.value_labels().get(name));

    let mut counts = Vec::with_capacity(7);
    for idx in 0..5 {
        if code_counts[idx] > 0 {
            let code = (idx + 1) as i32;
            counts.push(MergeCountEntry {
                kind: MergeCountKind::Code,
                code: Some(code),
                label: label_map.and_then(|m| m.get(&code).cloned()),
                count: code_counts[idx],
                first_obs: code_first[idx].expect("first_obs set when count > 0"),
            });
        }
    }
    if other_count > 0 {
        counts.push(MergeCountEntry {
            kind: MergeCountKind::Other,
            code: None,
            label: None,
            count: other_count,
            first_obs: other_first.expect("other_first set when other_count > 0"),
        });
    }
    if missing_count > 0 {
        counts.push(MergeCountEntry {
            kind: MergeCountKind::Missing,
            code: None,
            label: None,
            count: missing_count,
            first_obs: missing_first.expect("missing_first set when missing_count > 0"),
        });
    }

    Ok(MergeCounts {
        var: var.name.clone(),
        label: var.label.clone().filter(|s| !s.is_empty()),
        value_label: var.value_label_name.clone(),
        total_obs: n_obs as u64,
        counts,
    })
}

/// Find the first time gap in the active dataset's declared, sorted `xtset` / `tsset` panel.
///
/// Skips rows with missing time or panel keys, resets when the panel changes (so short panels
/// alone never report a gap), and flags the first consecutive finite pair within a panel where
/// `next_time - prev_time > delta + tol`.
pub fn first_panel_gap(dataset: &StataDataset) -> Result<PanelGap, SessionError> {
    let Some(tvar_name) = dataset.ts_var() else {
        return Err(SessionError::runtime(111, "time variable not set"));
    };
    let tvar = dataset
        .variable(tvar_name)
        .ok_or_else(|| SessionError::runtime(111, format!("variable {tvar_name} not found")))?;
    if !tvar.storage_type().is_numeric() {
        return Err(SessionError::type_mismatch(format!(
            "timevar {tvar_name} must be numeric"
        )));
    }
    let pvar_name = dataset.ts_panel();
    let pvar = match pvar_name {
        Some(p) => {
            let var = dataset
                .variable(p)
                .ok_or_else(|| SessionError::runtime(111, format!("variable {p} not found")))?;
            if !var.storage_type().is_numeric() {
                return Err(SessionError::type_mismatch(format!(
                    "panelvar {p} must be numeric"
                )));
            }
            Some(var)
        }
        None => None,
    };

    let expected: Vec<&str> = pvar_name
        .into_iter()
        .chain(std::iter::once(tvar_name))
        .collect();
    let sort_keys = dataset.sort_keys();
    if sort_keys.len() < expected.len() || sort_keys.iter().zip(&expected).any(|(k, e)| k != e) {
        return Err(SessionError::runtime(5, "not sorted"));
    }

    let delta = ts_ops::ts_delta(dataset);
    let tol = 1e-9 * delta.abs().max(1.0);
    let time_col = tvar.data();
    let panel_col = pvar.map(|v| v.data());
    let panel_labels = pvar
        .and_then(|v| v.value_label_name.as_deref())
        .and_then(|name| dataset.value_labels().get(name));

    let mut prev_panel: Option<f64> = None;
    let mut prev_time: Option<f64> = None;

    for row in 0..dataset.n_obs() {
        let cur_panel = match panel_col {
            Some(col) => match col.get_num(row) {
                Some(StataNum::Finite(p)) => Some(p),
                _ => {
                    prev_panel = None;
                    prev_time = None;
                    continue;
                }
            },
            None => None,
        };
        let Some(StataNum::Finite(cur_time)) = time_col.get_num(row) else {
            continue;
        };
        if panel_col.is_some() && prev_panel != cur_panel {
            prev_panel = cur_panel;
            prev_time = Some(cur_time);
            continue;
        }
        if let Some(pt) = prev_time
            && cur_time - pt > delta + tol
        {
            let panel_label = cur_panel.and_then(|p| {
                if p.fract() == 0.0 && p.abs() <= f64::from(i32::MAX) {
                    panel_labels.and_then(|m| m.get(&(p as i32)).cloned())
                } else {
                    None
                }
            });
            return Ok(PanelGap {
                panel_var: pvar_name.map(str::to_string),
                time_var: tvar_name.to_string(),
                delta,
                found: true,
                row_1based: Some((row + 1) as u64),
                panel_value: cur_panel,
                panel_label,
                prev_time: Some(pt),
                next_time: Some(cur_time),
            });
        }
        prev_time = Some(cur_time);
    }

    Ok(PanelGap {
        panel_var: pvar_name.map(str::to_string),
        time_var: tvar_name.to_string(),
        delta,
        found: false,
        row_1based: None,
        panel_value: None,
        panel_label: None,
        prev_time: None,
        next_time: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StataSession;

    #[test]
    fn merge_counts_tallies_codes_other_and_missing_with_first_obs() {
        let mut session = StataSession::new(".");
        session
            .eval(
                "clear\n\
                 set obs 8\n\
                 generate byte link = 3\n\
                 replace link = 1 in 2\n\
                 replace link = 2 in 4\n\
                 replace link = 5 in 5\n\
                 replace link = 9 in 6\n\
                 replace link = .a in 7\n\
                 replace link = 1 in 8\n\
                 label variable link \"Matching result from merge\"\n\
                 label define _merge 1 \"Master only (1)\" 2 \"Using only (2)\" 3 \"Matched (3)\" 5 \"Matched (conflict) (5)\"\n\
                 label values link _merge",
            )
            .unwrap();
        let res = merge_column_counts(session.dataset(), "link").unwrap();
        assert_eq!(res.var, "link");
        assert_eq!(res.label.as_deref(), Some("Matching result from merge"));
        assert_eq!(res.value_label.as_deref(), Some("_merge"));
        assert_eq!(res.total_obs, 8);
        assert_eq!(
            res.counts,
            vec![
                MergeCountEntry {
                    kind: MergeCountKind::Code,
                    code: Some(1),
                    label: Some("Master only (1)".to_string()),
                    count: 2,
                    first_obs: 2,
                },
                MergeCountEntry {
                    kind: MergeCountKind::Code,
                    code: Some(2),
                    label: Some("Using only (2)".to_string()),
                    count: 1,
                    first_obs: 4,
                },
                MergeCountEntry {
                    kind: MergeCountKind::Code,
                    code: Some(3),
                    label: Some("Matched (3)".to_string()),
                    count: 2,
                    first_obs: 1,
                },
                MergeCountEntry {
                    kind: MergeCountKind::Code,
                    code: Some(5),
                    label: Some("Matched (conflict) (5)".to_string()),
                    count: 1,
                    first_obs: 5,
                },
                MergeCountEntry {
                    kind: MergeCountKind::Other,
                    code: None,
                    label: None,
                    count: 1,
                    first_obs: 6,
                },
                MergeCountEntry {
                    kind: MergeCountKind::Missing,
                    code: None,
                    label: None,
                    count: 1,
                    first_obs: 7,
                },
            ]
        );
    }

    #[test]
    fn first_panel_gap_skips_short_panels_and_finds_first_gap() {
        let mut session = StataSession::new(".");
        session
            .eval(
                "clear\n\
                 set obs 6\n\
                 generate int firm = cond(_n <= 2, 10, 27)\n\
                 generate int year = 2018\n\
                 replace year = 2019 in 2\n\
                 replace year = 2017 in 3\n\
                 replace year = 2018 in 4\n\
                 replace year = 2020 in 5\n\
                 replace year = 2021 in 6\n\
                 xtset firm year",
            )
            .unwrap();
        let decl = panel_declaration(session.dataset()).unwrap();
        assert_eq!(decl.panel_var.as_deref(), Some("firm"));
        assert_eq!(decl.time_var, "year");
        assert_eq!(decl.delta, 1.0);

        let gap = first_panel_gap(session.dataset()).unwrap();
        assert!(gap.found);
        assert_eq!(gap.row_1based, Some(5));
        assert_eq!(gap.panel_value, Some(27.0));
        assert_eq!(gap.prev_time, Some(2018.0));
        assert_eq!(gap.next_time, Some(2020.0));
    }

    #[test]
    fn first_panel_gap_returns_not_found_for_contiguous_unbalanced_panels() {
        let mut session = StataSession::new(".");
        session
            .eval(
                "clear\n\
                 set obs 4\n\
                 generate int firm = cond(_n <= 1, 1, 2)\n\
                 generate int year = 2018\n\
                 replace year = 2015 in 2\n\
                 replace year = 2016 in 3\n\
                 replace year = 2017 in 4\n\
                 xtset firm year",
            )
            .unwrap();
        let gap = first_panel_gap(session.dataset()).unwrap();
        assert!(!gap.found);
        assert_eq!(gap.row_1based, None);
    }

    #[test]
    fn first_panel_gap_rejects_unsorted_and_undeclared() {
        let mut session = StataSession::new(".");
        session
            .eval(
                "clear\n\
                 set obs 3\n\
                 generate int firm = _n\n\
                 generate int year = 2020",
            )
            .unwrap();
        assert!(panel_declaration(session.dataset()).is_none());
        assert_eq!(first_panel_gap(session.dataset()).unwrap_err().rc(), 111);

        session.eval("xtset firm year\nsort year").unwrap();
        assert_eq!(first_panel_gap(session.dataset()).unwrap_err().rc(), 5);
    }
}
