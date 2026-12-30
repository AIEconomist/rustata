//! Dataset metadata, paging and column summaries.
//!
//! Page cells use one JSON shape per kind:
//! - finite numeric: a JSON number. An integral `float` is its exact stored value widened to
//!   `double` (`100000008` stays `100000008`); a non-integral `float` uses its shortest `f32`
//!   representation (`0.1`, which reads back as the same `float`);
//! - missing numeric: `{ "missing": ".a" }` for any of the 27 Stata missing tags;
//! - labeled numeric (when value labels are requested and a label exists):
//!   `{ "value": 1, "label": "yes" }`;
//! - string: a JSON string; binary `strL`: `{ "binary_bytes": n }`.

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hasher};

use rustata_kernel::{
    ColumnData, ColumnHistogram, ColumnSummary, MissingTagCount, StataDataset, StataMissing,
    StataSession, StrLValue, TypedNum, ValueCount, first_panel_gap, merge_column_counts,
    panel_declaration,
};
use serde::Serialize;
use serde_json::{Map, Number, Value, json};

use crate::rpc::{Params, RpcError};
use crate::{DEFAULT_PAGE_LIMIT, MAX_PAGE_LIMIT};

/// One entry of `variables` in the `dataset.meta` result.
#[derive(Serialize)]
struct VariableEntry<'a> {
    index: usize,
    name: &'a str,
    storage_type: String,
    is_numeric: bool,
    format: &'a str,
    label: Option<&'a str>,
    value_label: Option<&'a str>,
    summary: Option<SummaryStats<'a>>,
}

/// The statistics of a [`ColumnSummary`] (its identity fields are already in the variable entry).
#[derive(Serialize)]
struct SummaryStats<'a> {
    non_missing_count: u64,
    missing_count: u64,
    extended_missing_count: u64,
    missing_tags: &'a [MissingTagCount],
    min: Option<f64>,
    max: Option<f64>,
    mean: Option<f64>,
    sd: Option<f64>,
    histogram: Option<&'a ColumnHistogram>,
    top_values: &'a [ValueCount],
}

impl<'a> SummaryStats<'a> {
    fn of(summary: &'a ColumnSummary) -> Self {
        Self {
            non_missing_count: summary.non_missing_count,
            missing_count: summary.missing_count,
            extended_missing_count: summary.extended_missing_count,
            missing_tags: &summary.missing_tags,
            min: summary.min,
            max: summary.max,
            mean: summary.mean,
            sd: summary.sd,
            histogram: summary.histogram.as_ref(),
            top_values: &summary.top_values,
        }
    }
}

fn variable_entries<'a>(
    dataset: &'a StataDataset,
    summaries: &'a [ColumnSummary],
) -> Vec<VariableEntry<'a>> {
    let variables = dataset.variables().iter().enumerate();
    let entries = variables.map(|(index, var)| {
        let storage = var.storage_type();
        VariableEntry {
            index,
            name: &var.name,
            storage_type: storage.to_string(),
            is_numeric: storage.is_numeric(),
            format: &var.display_format,
            label: var.label.as_deref(),
            value_label: var.value_label_name.as_deref(),
            summary: summaries.get(index).map(SummaryStats::of),
        }
    });
    entries.collect()
}

/// A name for what `entries` say, made from the very text a client would get: lists that differ
/// have different names, and equal lists the same one, whatever session or engine they are in.
/// `dataset_revision` cannot do this, as restoring a checkpoint sets it back.
fn variables_token(entries: &[VariableEntry<'_>]) -> Result<String, RpcError> {
    let text = serde_json::to_vec(entries).map_err(|err| RpcError::internal(err.to_string()))?;
    let mut hasher = DefaultHasher::new();
    hasher.write(&text);
    Ok(format!("{:x}-{:016x}", text.len(), hasher.finish()))
}

/// `variables` of the `dataset.meta` result, or `null` if it is the list that `known_token` names.
/// With a `known_token` also the token of the list. `kept_token` is the token that an earlier call
/// found for the same data and summaries: thousands of variables are not written out again only to
/// find that nothing has changed.
fn variables_and_token(
    dataset: &StataDataset,
    summaries: &[ColumnSummary],
    known_token: Option<&str>,
    kept_token: &mut Option<String>,
) -> Result<(Value, Option<String>), RpcError> {
    if known_token.is_some() && kept_token.as_deref() == known_token {
        return Ok((Value::Null, kept_token.clone()));
    }
    let entries = variable_entries(dataset, summaries);
    if known_token.is_some() && kept_token.is_none() {
        *kept_token = Some(variables_token(&entries)?);
    }
    let token = known_token.and(kept_token.clone());
    let variables = if token.is_some() && token.as_deref() == known_token {
        Value::Null
    } else {
        serde_json::to_value(&entries).map_err(|err| RpcError::internal(err.to_string()))?
    };
    Ok((variables, token))
}

/// `dataset.meta` result for `params { summaries?, variables_token? }`: shape, revisions, variable
/// metadata and, unless `summaries` is `false`, each variable's cached column summary (`summary`:
/// missing counts, min/max/mean/sd, header histogram or top string values).
///
/// With `variables_token` the result has the `variables_token` of its `variables` too. When that
/// is the one the client sent, it already holds this list, and `variables` is `null`: with
/// thousands of variables the list is megabytes, and most commands do not change it. A client
/// that holds none sends `""`.
///
/// The summaries come from [`StataSession::column_summaries`], which scans the dataset only when
/// `dataset_revision` changed since the last build: `cached` reports whether this call reused
/// them and `histogram_build_count` how many scans the session has made.
pub fn meta(session: &mut StataSession, params: &Value) -> Result<Value, RpcError> {
    let params = Params::new(params);
    let with_summaries = params.bool_or("summaries", true)?;
    let known_token = params.optional_str("variables_token")?;
    let builds_before = session.histogram_build_count();
    let (variables, token) = if with_summaries {
        let (dataset, summaries, kept_token) = session.named_column_summaries();
        variables_and_token(dataset, summaries, known_token, kept_token)?
    } else {
        variables_and_token(session.dataset(), &[], known_token, &mut None)?
    };
    let builds_after = session.histogram_build_count();
    let dataset = session.dataset();
    let mut result = json!({
        "n_obs": dataset.n_obs(),
        "n_vars": dataset.n_vars(),
        "dataset_revision": session.dataset_revision(),
        "structural_revision": session.structural_revision(),
        "label": dataset.dataset_label(),
        "changed": dataset.is_dirty(),
        "sort_keys": dataset.sort_keys(),
        "panel": panel_declaration(dataset),
        "variables": variables,
        "value_label_names": dataset.value_labels().keys().collect::<Vec<_>>(),
        "has_esample": session.e_sample().is_some(),
        "estimation_generation": session.estimation_generation(),
        "cached": builds_after == builds_before,
        "histogram_build_count": builds_after,
    });
    if let Some(token) = token {
        result["variables_token"] = Value::String(token);
    }
    Ok(result)
}

/// `dataset.page` result for `params { offset?, limit?, vars?, value_labels?, esample? }`.
pub fn page(session: &StataSession, params: &Value) -> Result<Value, RpcError> {
    let params = Params::new(params);
    let offset = params.u64_or("offset", 0)?;
    let limit = params.u64_or("limit", DEFAULT_PAGE_LIMIT as u64)?;
    if limit == 0 || limit > MAX_PAGE_LIMIT as u64 {
        return Err(RpcError::invalid_params(format!(
            "params.limit must be between 1 and {MAX_PAGE_LIMIT}"
        ))
        .with_data(json!({ "max_limit": MAX_PAGE_LIMIT, "limit": limit })));
    }
    let use_labels = params.bool_or("value_labels", true)?;
    let want_esample = params.bool_or("esample", false)?;
    let dataset = session.dataset();
    let indices: Vec<usize> = match params.optional_string_list("vars")? {
        None => (0..dataset.n_vars()).collect(),
        Some(names) => names
            .iter()
            .map(|name| {
                dataset.variable_index(name).ok_or_else(|| {
                    RpcError::invalid_params(format!("variable {name} not found"))
                        .with_data(json!({ "variable": name }))
                })
            })
            .collect::<Result<_, _>>()?,
    };
    let n_obs = dataset.n_obs();
    let start = usize::try_from(offset).unwrap_or(usize::MAX).min(n_obs);
    let end = start.saturating_add(limit as usize).min(n_obs);
    let value_labels = dataset.value_labels();
    let variables = dataset.variables();
    let columns: Vec<Value> = indices
        .iter()
        .map(|&index| {
            let var = &variables[index];
            json!({
                "index": index,
                "name": var.name,
                "storage_type": var.storage_type().to_string(),
                "is_numeric": var.storage_type().is_numeric(),
                "format": var.display_format,
                "value_label": var.value_label_name,
            })
        })
        .collect();
    let label_maps: Vec<Option<&BTreeMap<i32, String>>> = indices
        .iter()
        .map(|&index| {
            if !use_labels {
                return None;
            }
            variables[index]
                .value_label_name
                .as_ref()
                .and_then(|name| value_labels.get(name))
        })
        .collect();
    let rows: Vec<Value> = (start..end)
        .map(|row| {
            Value::Array(
                indices
                    .iter()
                    .zip(&label_maps)
                    .map(|(&index, labels)| cell_json(variables[index].data(), row, *labels))
                    .collect(),
            )
        })
        .collect();
    let esample = if want_esample {
        session
            .e_sample()
            .map(|sample| Value::from(sample.get(start..end).unwrap_or(&[]).to_vec()))
            .unwrap_or(Value::Null)
    } else {
        Value::Null
    };
    Ok(json!({
        "offset": start,
        "limit": limit,
        "n_obs": n_obs,
        "dataset_revision": session.dataset_revision(),
        "structural_revision": session.structural_revision(),
        "columns": columns,
        "rows": rows,
        "esample": esample,
    }))
}

fn missing_json(tag: StataMissing) -> Value {
    json!({ "missing": tag.as_str() })
}

fn int_cell(value: i64, labels: Option<&BTreeMap<i32, String>>) -> Value {
    let label = i32::try_from(value)
        .ok()
        .and_then(|code| labels.and_then(|labels| labels.get(&code)));
    match label {
        Some(label) => json!({ "value": value, "label": label }),
        None => Value::from(value),
    }
}

fn float_cell(value: f64, labels: Option<&BTreeMap<i32, String>>) -> Value {
    if value.fract() == 0.0 && value.abs() <= f64::from(i32::MAX) {
        // Value labels attach to integer codes; integral doubles also render as JSON integers.
        return int_cell(value as i64, labels);
    }
    Number::from_f64(value).map_or(Value::Null, Value::Number)
}

fn typed_cell<T: Copy>(
    cell: TypedNum<T>,
    labels: Option<&BTreeMap<i32, String>>,
    finite: impl Fn(T, Option<&BTreeMap<i32, String>>) -> Value,
) -> Value {
    match cell {
        TypedNum::Finite(value) => finite(value, labels),
        TypedNum::Missing(tag) => missing_json(tag),
    }
}

/// JSON for one cell.
#[must_use]
pub fn cell_json(column: &ColumnData, row: usize, labels: Option<&BTreeMap<i32, String>>) -> Value {
    match column {
        ColumnData::Byte(values) => typed_cell(values[row].to_typed_num(), labels, |v, l| {
            int_cell(v.into(), l)
        }),
        ColumnData::Int(values) => typed_cell(values[row].to_typed_num(), labels, |v, l| {
            int_cell(v.into(), l)
        }),
        ColumnData::Long(values) => typed_cell(values[row].to_typed_num(), labels, |v, l| {
            int_cell(v.into(), l)
        }),
        ColumnData::Float(values) => typed_cell(values[row].to_typed_num(), labels, |v: f32, l| {
            let exact = f64::from(v);
            if exact.fract() == 0.0 {
                // An integral `float` (every `float` of magnitude >= 2^23 is one) is sent and
                // label-looked-up as its exact stored code: the shortest decimal that round-trips
                // the `float` (`100000010` for the stored `100000008`) names a different integer.
                return float_cell(exact, l);
            }
            // A non-integral value is never a label code; its shortest decimal reads back as the
            // same `float` (`0.1` rather than `0.10000000149011612`).
            let shortest = format!("{v}").parse::<f64>().unwrap_or(exact);
            float_cell(shortest, l)
        }),
        ColumnData::Double(values) => typed_cell(values[row].to_typed_num(), labels, float_cell),
        ColumnData::Str(col) => Value::String(col.to_string_lossy_at(row).into_owned()),
        ColumnData::StrL(values) => match &values[row] {
            StrLValue::Text(text) => Value::String(text.clone()),
            StrLValue::Binary(bytes) => json!({ "binary_bytes": bytes.len() }),
        },
    }
}

/// `dataset.summary` result: cached per-column summaries.
pub fn summary(session: &mut StataSession, params: &Value) -> Result<Value, RpcError> {
    let params = Params::new(params);
    let wanted = params.optional_string_list("vars")?;
    let builds_before = session.histogram_build_count();
    let revision = session.dataset_revision();
    let summaries = session.column_summaries().to_vec();
    let builds_after = session.histogram_build_count();
    let columns: Vec<Value> = match wanted {
        None => summaries
            .iter()
            .map(|summary| serde_json::to_value(summary).unwrap_or(Value::Null))
            .collect(),
        Some(names) => {
            let by_name: Map<String, Value> = summaries
                .iter()
                .map(|summary| {
                    (
                        summary.name.clone(),
                        serde_json::to_value(summary).unwrap_or(Value::Null),
                    )
                })
                .collect();
            names
                .iter()
                .map(|name| {
                    by_name.get(name).cloned().ok_or_else(|| {
                        RpcError::invalid_params(format!("variable {name} not found"))
                            .with_data(json!({ "variable": name }))
                    })
                })
                .collect::<Result<_, _>>()?
        }
    };
    Ok(json!({
        "dataset_revision": revision,
        "cached": builds_after == builds_before,
        "histogram_build_count": builds_after,
        "columns": columns,
    }))
}

/// `dataset.merge_counts` result for `params { var }`: single-column tally of merge codes `1..=5`,
/// other finite values, and missing values with each bucket's 1-based first observation.
pub fn merge_counts(session: &StataSession, params: &Value) -> Result<Value, RpcError> {
    let params = Params::new(params);
    let var = params.required_str("var")?;
    let counts = merge_column_counts(session.dataset(), var).map_err(|err| {
        RpcError::invalid_params(crate::handlers::error_text(&err))
            .with_data(json!({ "variable": var, "rc": err.rc() }))
    })?;
    Ok(json!({
        "dataset_revision": session.dataset_revision(),
        "var": counts.var,
        "label": counts.label,
        "value_label": counts.value_label,
        "total_obs": counts.total_obs,
        "counts": counts.counts,
    }))
}

/// `dataset.first_panel_gap` result: first time gap in the active dataset's declared, sorted
/// `xtset` / `tsset` panel without modifying sort order, returns, or history.
pub fn first_panel_gap_rpc(session: &StataSession) -> Result<Value, RpcError> {
    let gap = first_panel_gap(session.dataset()).map_err(|err| {
        RpcError::invalid_params(crate::handlers::error_text(&err))
            .with_data(json!({ "rc": err.rc() }))
    })?;
    Ok(json!({
        "dataset_revision": session.dataset_revision(),
        "panel_var": gap.panel_var,
        "time_var": gap.time_var,
        "delta": gap.delta,
        "found": gap.found,
        "row_1based": gap.row_1based,
        "panel_value": gap.panel_value,
        "panel_label": gap.panel_label,
        "prev_time": gap.prev_time,
        "next_time": gap.next_time,
    }))
}
