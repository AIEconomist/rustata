//! `stsum [if] [in] [, by(varlist) noshow]`: time at risk, incidence rate, number of subjects and
//! quartiles of the survival time of `stset` data.
//!
//! Black-box Stata 19.5: `r()` holds the results of all groups together, without the rows that miss
//! a value in `by()`; an error leaves it empty. The `stset` weights count in all of them. A quartile
//! is the first time at which the Kaplan-Meier estimate, rounded to `float`, is not above 0.75, 0.5
//! or 0.25. A sample of one record has none.

use std::collections::BTreeSet;

use crate::commands::vars_egen::lookup_value_label;
use crate::commands::{
    eval_row_mask, extract_if_in, parse_options, resolve_varlist, split_options,
};
use crate::dataset::{StataNum, StataValue};
use crate::estimation::bootstrap::{cmp_keys, row_key};
use crate::estimation::ml_common::abbrev;
use crate::estimation::sample::extract_weight_clause;
use crate::estimation::survival::{
    StRecord, cell_key, collect_st_records, compute_km_curve, require_stset,
};
use crate::runtime::expr_ext::format_display_padded;
use crate::session::{SessionError, StataScalar, StataSession};

struct Summary {
    risk: f64,
    rate: f64,
    subjects: f64,
    /// The times by which 25%, 50% and 75% have failed; not a number if that never happens.
    quartiles: [f64; 3],
}

fn summarize(session: &StataSession, records: &[StRecord], id: Option<&str>) -> Summary {
    let risk: f64 = records.iter().map(|&(_, t0, t, _, w)| w * (t - t0)).sum();
    let failures: f64 = records.iter().filter(|r| r.3).map(|r| r.4).sum();
    let mut seen = BTreeSet::new();
    let subjects = records
        .iter()
        .filter(|r| id.is_none_or(|id| seen.insert(cell_key(session, id, r.0))))
        .map(|r| r.4)
        .sum();
    let mut quartiles = [f64::NAN; 3];
    if records.len() > 1 {
        let spells: Vec<_> = records.iter().map(|r| (r.1, r.2, r.3, r.4)).collect();
        let curve = compute_km_curve(&spells, 95.0);
        for (quartile, left) in quartiles.iter_mut().zip([0.75, 0.5, 0.25]) {
            let reached = curve.iter().find(|p| p.survivor as f32 <= left);
            *quartile = reached.map_or(f64::NAN, |p| p.time);
        }
    }
    Summary {
        risk,
        rate: failures / risk,
        subjects,
        quartiles,
    }
}

/// The value of `var` in `row` as the table shows it.
fn cell_text(session: &StataSession, var: &str, row: usize) -> Option<String> {
    let ds = session.dataset();
    let var = ds.variable(var)?;
    Some(match var.data().get(row)? {
        StataValue::Numeric(number) => match lookup_value_label(ds, var, number) {
            Some(label) => label.to_string(),
            None => format_display_padded(number, &var.display_format)?
                .trim()
                .to_string(),
        },
        text => crate::byte_text::bytes_to_text(text.as_bytes_if_string()?).into_owned(),
    })
}

/// Execute `stsum`.
pub fn exec_stsum(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    session.r_returns_mut().clear();
    require_stset(session)?;
    let (main, opts_raw) = split_options(rest);
    let (mut by, mut show) = (None, None);
    for opt in parse_options(opts_raw)? {
        let name = opt.raw_name.as_str();
        let slot = match opt.arg {
            Some(_) if name == "by" => &mut by,
            None if abbrev(name, "noshow", 4) || abbrev(name, "show", 2) => &mut show,
            _ => return Err(SessionError::option_not_allowed(name)),
        };
        if slot.replace(opt.arg.unwrap_or_default()).is_some() {
            return Err(SessionError::option_not_allowed(name));
        }
    }
    let (head, weight) = extract_weight_clause(main)?;
    let (head, if_expr, in_range) = extract_if_in(&head)?;
    if weight.is_some() || !head.trim().is_empty() {
        return Err(SessionError::runtime(101, "varlist or weights not allowed"));
    }
    let by = match by.as_deref().map(str::trim) {
        Some(list) if !list.is_empty() => resolve_varlist(session.dataset(), list, false)?,
        _ => Vec::new(),
    };
    let mask = eval_row_mask(session, if_expr.as_deref(), in_range.as_ref())?;
    let (_, _, records) = collect_st_records(session, &mask, &by)?;
    let mut all: Vec<_> = records.into_iter().flatten().collect();
    if all.is_empty() {
        return Err(SessionError::runtime(2000, "no observations"));
    }
    all.sort_by_key(|record| record.0);
    let st_id = session.dataset().characteristic("_dta", "st_id");
    let id = st_id.filter(|id| !id.is_empty()).map(str::to_string);

    let mut lines = Vec::new();
    if !by.is_empty() && session.output_enabled() {
        let key = |record: &StRecord| row_key(session.dataset(), &by, record.0).unwrap_or_default();
        let mut rows: Vec<_> = all.iter().map(|record| (key(record), *record)).collect();
        rows.sort_by(|a, b| cmp_keys(&a.0, &b.0));
        for group in rows.chunk_by(|a, b| cmp_keys(&a.0, &b.0).is_eq()) {
            let records: Vec<_> = group.iter().map(|row| row.1).collect();
            let cell = |var: &String| cell_text(session, var, records[0].0);
            let label = by.iter().filter_map(cell).collect::<Vec<_>>().join(" ");
            lines.push((label, summarize(session, &records, id.as_deref())));
        }
    }
    let total = summarize(session, &all, id.as_deref());
    post(session, &total);
    if session.output_enabled() {
        show_table(session, &by.join(" "), lines, total);
    }
    Ok(())
}

/// `r()` as `by ...: stsum` leaves it if its last group has no observations.
pub(crate) fn post_empty(session: &mut StataSession) {
    let none = summarize(session, &[], None);
    post(session, &none);
}

fn post(session: &mut StataSession, total: &Summary) {
    let [p25, p50, p75] = total.quartiles;
    let names = ["p75", "p50", "p25", "risk", "ir", "N_sub"];
    let values = [p75, p50, p25, total.risk, total.rate, total.subjects];
    for (name, value) in names.into_iter().zip(values) {
        let value = StataScalar::from_f64(value);
        session.r_returns_mut().set_scalar(name, value);
    }
}

fn show_table(
    session: &mut StataSession,
    title: &str,
    mut lines: Vec<(String, Summary)>,
    total: Summary,
) {
    let grouped = !lines.is_empty();
    lines.push(("Total".to_string(), total));
    let width = lines.iter().map(|(label, _)| label.chars().count());
    let width = width.chain([title.chars().count(), 8]).max().unwrap_or(8);
    let rule = format!("{}-+-{}", "-".repeat(width), "-".repeat(66));
    let above = "                Incidence     Number of  |------ Survival time -----|";
    let below = " Time at risk        rate      subjects      25%        50%        75%";
    for (title, columns) in [("", above), (title, below)] {
        session.write_output_line(&format!("{title:width$} |{columns}"));
    }
    session.write_output_line(&rule);
    let last = lines.len() - 1;
    for (i, (label, s)) in lines.iter().enumerate() {
        if grouped && i == last {
            session.write_output_line(&rule);
        }
        let [p25, p50, p75] = s.quartiles;
        let values = [s.risk, s.rate, s.subjects, p25, p50, p75];
        let widths = [12, 10, 12, 9, 9, 9];
        let cells = values.into_iter().zip(widths).map(|(value, width)| {
            format_display_padded(StataNum::from_f64(value), &format!("%{width}.0g"))
        });
        let cells: Vec<_> = cells.flatten().collect();
        session.write_output_line(&format!("{label:>width$} | {}", cells.join("  ")));
    }
}
