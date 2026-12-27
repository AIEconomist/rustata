//! `graph bar` and `graph hbar`: one bar per statistic of each y variable within each
//! category of the `over()` variables.
//!
//! Black-box Stata 19.5 rules: each y variable uses its own non-missing observations (no
//! casewise deletion unless `cw`); `(count)` counts the non-missing values; `(percent)` is
//! `100 * count / total` over the categories; `(median)` / `(p#)` are `summarize, detail`
//! percentiles; the default statistic is `(mean)`; an unknown statistic is `r(198)`, and so is
//! a `graph bar` without y variables. The first `over()` is the inner grouping. `asyvars`
//! draws the first `over()` groups as series (legend keys) instead of categories, `stack`
//! stacks the series, and `nofill` drops category combinations without observations.
//!
//! `graph bar` is drawn on the Cartesian layout with labelled category ticks; `graph hbar`
//! lists the categories down the left (first at the top) and is kernel-drawn.

use super::*;
use crate::commands::data_glue::{collapse_percentile, pctile_cuts};

/// A `graph bar` statistic.
#[derive(Debug, Clone, Copy, PartialEq)]
enum BarStat {
    Mean,
    Percentile(f64),
    Sum,
    RawSum,
    Count,
    Percent,
    Min,
    Max,
    Sd,
    Iqr,
    First,
    Last,
    FirstNm,
    LastNm,
}

impl BarStat {
    fn parse(word: &str) -> Option<Self> {
        let w = word.trim().to_ascii_lowercase();
        Some(match w.as_str() {
            "mean" => Self::Mean,
            "median" => Self::Percentile(50.0),
            "sum" => Self::Sum,
            "rawsum" => Self::RawSum,
            "count" => Self::Count,
            "percent" => Self::Percent,
            "min" => Self::Min,
            "max" => Self::Max,
            "sd" => Self::Sd,
            "iqr" => Self::Iqr,
            "first" => Self::First,
            "last" => Self::Last,
            "firstnm" => Self::FirstNm,
            "lastnm" => Self::LastNm,
            "asis" => Self::First,
            p if p.starts_with('p') => {
                let v: f64 = p[1..].parse().ok()?;
                if v.fract() != 0.0 || !(1.0..=99.0).contains(&v) {
                    return None;
                }
                Self::Percentile(v)
            }
            _ => return None,
        })
    }

    fn label(self) -> String {
        match self {
            Self::Mean => "mean".into(),
            Self::Percentile(50.0) => "median".into(),
            Self::Percentile(p) => format!("p{p:.0}"),
            Self::Sum => "sum".into(),
            Self::RawSum => "rawsum".into(),
            Self::Count => "count".into(),
            Self::Percent => "percent".into(),
            Self::Min => "min".into(),
            Self::Max => "max".into(),
            Self::Sd => "sd".into(),
            Self::Iqr => "iqr".into(),
            Self::First => "first".into(),
            Self::Last => "last".into(),
            Self::FirstNm => "firstnm".into(),
            Self::LastNm => "lastnm".into(),
        }
    }

    /// Statistics that read missing values too (`first`, `last`).
    const fn keeps_missing(self) -> bool {
        matches!(self, Self::First | Self::Last)
    }
}

/// One y variable with its statistic.
#[derive(Debug, Clone)]
struct BarVar {
    stat: BarStat,
    var: String,
}

/// `(stat) varlist [(stat) varlist ...]` (a plain varlist is `(mean)`).
/// Returns `(yvars, trailing_stat)` where `trailing_stat` captures no-varlist forms such as
/// `graph bar (count), over(g)` or `graph bar (percent), over(g)`.
fn parse_yvars(
    session: &StataSession,
    text: &str,
) -> Result<(Vec<BarVar>, Option<BarStat>), SessionError> {
    let mut out = Vec::new();
    let mut stat = BarStat::Mean;
    let mut saw_stat_without_var = None;
    let mut rest = text.trim();
    while !rest.is_empty() {
        if rest.starts_with('(') {
            let close = rest
                .find(')')
                .ok_or_else(|| SessionError::syntax("unmatched parenthesis"))?;
            let word = &rest[1..close];
            stat = BarStat::parse(word).ok_or_else(|| {
                SessionError::runtime(198, format!("({}) is not a valid statistic", word.trim()))
            })?;
            saw_stat_without_var = Some(stat);
            rest = rest[close + 1..].trim_start();
            continue;
        }
        let end = rest.find('(').unwrap_or(rest.len());
        let chunk = &rest[..end];
        for var in resolve_varlist(session.dataset(), chunk, false)? {
            out.push(BarVar { stat, var });
        }
        saw_stat_without_var = None;
        rest = rest[end..].trim_start();
    }
    Ok((out, saw_stat_without_var))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BarWeightKind {
    None,
    Frequency,
    Analytic,
    Probability,
}

/// `stat` of `(value, weight)` pairs (data order; `None` = missing), with `total_w` the total
/// non-missing weight across all categories for `(percent)`.
fn compute_weighted(
    stat: BarStat,
    values: &[(Option<f64>, f64)],
    total_w: f64,
    wt_kind: BarWeightKind,
) -> Option<f64> {
    let present: Vec<(f64, f64)> = values
        .iter()
        .filter_map(|&(v, w)| v.map(|x| (x, w)))
        .collect();
    let sum_w: f64 = present.iter().map(|(_, w)| *w).sum();
    let count_val = match wt_kind {
        BarWeightKind::Frequency | BarWeightKind::Probability => sum_w,
        BarWeightKind::None | BarWeightKind::Analytic => present.len() as f64,
    };
    let percentile = |p: f64| {
        let mut sorted = present.clone();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        collapse_percentile(&sorted, sum_w, p)
    };
    match stat {
        BarStat::First => values.first().and_then(|(v, _)| *v),
        BarStat::Last => values.last().and_then(|(v, _)| *v),
        BarStat::FirstNm => present.first().map(|(v, _)| *v),
        BarStat::LastNm => present.last().map(|(v, _)| *v),
        BarStat::Count => Some(count_val),
        BarStat::Percent => (total_w > 0.0).then(|| 100.0 * sum_w / total_w),
        _ if present.is_empty() || sum_w <= 0.0 => None,
        BarStat::Mean => Some(present.iter().map(|(x, w)| x * w).sum::<f64>() / sum_w),
        BarStat::RawSum => Some(present.iter().map(|(x, _)| *x).sum()),
        BarStat::Sum => Some(match wt_kind {
            BarWeightKind::Analytic => {
                (present.iter().map(|(x, w)| x * w).sum::<f64>() / sum_w) * present.len() as f64
            }
            _ => present.iter().map(|(x, w)| x * w).sum(),
        }),
        BarStat::Min => present.iter().map(|(x, _)| *x).reduce(f64::min),
        BarStat::Max => present.iter().map(|(x, _)| *x).reduce(f64::max),
        BarStat::Sd => {
            if present.len() < 2 {
                return None;
            }
            let m = present.iter().map(|(x, w)| x * w).sum::<f64>() / sum_w;
            let num: f64 = present.iter().map(|(x, w)| w * (x - m) * (x - m)).sum();
            let denom = if matches!(wt_kind, BarWeightKind::Frequency) {
                sum_w - 1.0
            } else {
                let n = present.len() as f64;
                sum_w * (n - 1.0) / n
            };
            if denom <= 0.0 {
                None
            } else {
                Some((num / denom).sqrt())
            }
        }
        BarStat::Percentile(p) => Some(percentile(p)),
        BarStat::Iqr => Some(percentile(75.0) - percentile(25.0)),
    }
}

/// Evaluate an optional `[weight=exp]` column across all dataset rows.
fn eval_bar_weights(
    session: &StataSession,
    weight: Option<&(String, String)>,
) -> Result<(Vec<Option<f64>>, BarWeightKind), SessionError> {
    let n_obs = session.dataset().n_obs();
    let Some((kind, exp)) = weight else {
        return Ok((vec![Some(1.0); n_obs], BarWeightKind::None));
    };
    let wt_kind = match kind.as_str() {
        "fw" | "fweight" => BarWeightKind::Frequency,
        "aw" | "aweight" => BarWeightKind::Analytic,
        "pw" | "pweight" => BarWeightKind::Probability,
        "iw" | "iweight" => return Err(SessionError::runtime(101, "iweights not allowed")),
        _ => return Err(SessionError::runtime(198, format!("{kind} not allowed"))),
    };
    let is_fw = wt_kind == BarWeightKind::Frequency;
    let ast = crate::runtime::expr::parse_expr(exp)?;
    let mut out = Vec::with_capacity(n_obs);
    for row in 0..n_obs {
        match crate::runtime::expr::eval_expr(&ast, session, Some(row))? {
            StataValue::Numeric(StataNum::Finite(v)) if v > 0.0 => {
                if is_fw && v.fract() != 0.0 {
                    return Err(SessionError::runtime(
                        401,
                        "may not use noninteger frequency weights",
                    ));
                }
                out.push(Some(v));
            }
            _ => out.push(None),
        }
    }
    Ok((out, wt_kind))
}

/// One `over()` grouping.
#[derive(Debug, Clone)]
struct Over {
    var: String,
    missing: bool,
    descending: bool,
    sort_by: Option<String>,
}

fn parse_over(session: &StataSession, arg: &str) -> Result<Over, SessionError> {
    let (main, sub) = split_options(arg);
    let vars = resolve_varlist(session.dataset(), main, false)?;
    let [var] = vars.as_slice() else {
        return Err(SessionError::runtime(198, "over() requires one variable"));
    };
    let mut over = Over {
        var: var.clone(),
        missing: false,
        descending: false,
        sort_by: None,
    };
    for o in parse_options(sub)? {
        let n = o.name.as_str();
        if opt_is(n, "missing", 4) {
            over.missing = true;
        } else if opt_is(n, "descending", 4) {
            over.descending = true;
        } else if n == "sort" {
            let sarg = o
                .arg
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| SessionError::syntax("sort() requires a variable or bar number"))?;
            over.sort_by = Some(sarg.to_string());
        }
        // label(), relabel(), gap(), axis() ... only change styling.
    }
    Ok(over)
}

/// The position in `levels` of each row's value of `var`; `None` for a row in no level.
fn row_levels(
    session: &StataSession,
    var: &str,
    levels: &[(KeyAtom, String)],
) -> Result<Vec<Option<usize>>, SessionError> {
    let mut sorted: Vec<usize> = (0..levels.len()).collect();
    sorted.sort_by(|&a, &b| levels[a].0.cmp_key(&levels[b].0));
    Ok(key_column(session, var)?
        .iter()
        .map(|atom| {
            let found = sorted.binary_search_by(|&l| levels[l].0.cmp_key(atom));
            found.ok().map(|i| sorted[i])
        })
        .collect())
}

/// The members of `rows` in each cell, in the order of `rows`. `levels[o]` and `n_levels[o]`
/// belong to one `over()`, and `overs` lists them from the slowest to the fastest in the
/// number of the cell. A row without a level in one of them is in no cell.
fn rows_by_cell(
    rows: &[usize],
    levels: &[Vec<Option<usize>>],
    n_levels: &[usize],
    overs: &[usize],
) -> Vec<Vec<usize>> {
    let mut cells = vec![Vec::new(); overs.iter().map(|&o| n_levels[o]).product()];
    for &r in rows {
        let cell = overs
            .iter()
            .try_fold(0, |cell, &o| Some(cell * n_levels[o] + levels[o][r]?));
        if let Some(cell) = cell {
            cells[cell].push(r);
        }
    }
    cells
}

/// Bar/dot options that only change styling.
const BAR_COSMETIC: &[(&str, usize)] = &[
    ("bar", 3),
    ("bargap", 4),
    ("outergap", 5),
    ("intensity", 3),
    ("lintensity", 4),
    ("blabel", 4),
    ("yalternate", 4),
    ("xalternate", 4),
    ("exclude0", 8),
    ("allcategories", 3),
    ("nolabel", 5),
    ("showyvars", 5),
    ("yvaroptions", 7),
    ("legend", 3),
    ("marker", 4),
    ("linetype", 4),
    ("lines", 4),
    ("dots", 4),
    ("ndots", 4),
    ("linelength", 5),
];

/// Values of one series in each category (`None` = no bar).
type SeriesValues = Vec<Option<f64>>;

/// `graph bar` / `graph hbar`.
#[allow(clippy::too_many_lines)]
pub(super) fn exec_graph_bar(
    session: &mut StataSession,
    rest: &str,
    horizontal: bool,
) -> Result<(), SessionError> {
    let family = if horizontal { "hbar" } else { "bar" };
    let command = format!("graph {family} {}", rest.trim());
    let (main, opts_raw) = split_options(rest);
    let (main, weight) = split_weight(main)?;
    let (yvars_text, if_expr, in_range) = extract_if_in(&main)?;
    let (mut yvars, trailing_stat) = parse_yvars(session, &yvars_text)?;
    let mut overs: Vec<Over> = Vec::new();
    let mut gopts = GraphOptions::default();
    let mut asyvars = false;
    let mut stack = false;
    let mut nofill = false;
    let mut casewise = false;
    let mut percentages = false;
    for opt in parse_options(opts_raw)? {
        let n = opt.name.as_str();
        if n == "over" {
            overs.push(parse_over(session, opt.arg.as_deref().unwrap_or(""))?);
        } else if n == "asyvars" {
            asyvars = true;
        } else if n == "stack" {
            stack = true;
        } else if n == "nofill" {
            nofill = true;
        } else if n == "cw" {
            casewise = true;
        } else if n == "percentages" || n == "percent" {
            percentages = true;
        } else if opt_is(n, "legend", 3) {
            gopts.take(&opt, true)?;
        } else if [
            ("xtitle", 2),
            ("xlabels", 2),
            ("xscale", 3),
            ("xticks", 4),
            ("xmticks", 3),
            ("xmlabels", 3),
            ("xline", 3),
            ("xlines", 6),
        ]
        .iter()
        .any(|(full, min)| opt_is(n, full, *min))
        {
            return Err(SessionError::runtime(
                198,
                format!("option {n}() not allowed"),
            ));
        } else if gopts.take(&opt, true)? {
        } else if n == "sort"
            || opt_is(n, "marker", 3)
            || BAR_COSMETIC.iter().any(|(full, min)| opt_is(n, full, *min))
        {
            gopts.ignored.push(opt.name.clone());
        } else {
            return Err(SessionError::runtime(
                198,
                format!("option {n}() not allowed"),
            ));
        }
    }
    if overs.len() > 3 {
        return Err(SessionError::runtime(
            198,
            "too many over() options specified",
        ));
    }
    // Stata rejects repeating the same variable across over() groups with r(5).
    for i in 0..overs.len() {
        for j in (i + 1)..overs.len() {
            if overs[i].var == overs[j].var {
                return Err(SessionError::runtime(
                    5,
                    format!("over({}): variable repeated", overs[j].var),
                ));
            }
        }
    }
    // Support no-varlist forms: `graph bar (count), over(g)`, `graph bar (percent), over(g)`,
    // and bare `graph bar, over(g)` (defaults to `(percent)` in Stata 19.5).
    let synthetic_count_y = yvars.is_empty();
    if synthetic_count_y {
        let stat = match trailing_stat {
            Some(s @ (BarStat::Count | BarStat::Percent)) => s,
            None if !overs.is_empty() => BarStat::Percent,
            _ => return Err(SessionError::runtime(198, "varlist required")),
        };
        yvars.push(BarVar {
            stat,
            var: String::new(),
        });
    }
    if asyvars && overs.is_empty() {
        asyvars = false;
    }
    let mask = eval_row_mask(session, if_expr.as_deref(), in_range.as_ref())?;
    if weight
        .as_ref()
        .is_some_and(|(k, _)| matches!(k.as_str(), "pw" | "pweight"))
        && yvars.iter().any(|v| v.stat == BarStat::Sd)
    {
        return Err(SessionError::runtime(135, "pweights not allowed with (sd)"));
    }
    let (weights, wt_kind) = eval_bar_weights(session, weight.as_ref())?;
    let n_obs = session.dataset().n_obs();
    let columns: Vec<Vec<Option<f64>>> = if synthetic_count_y {
        vec![vec![Some(1.0); n_obs]]
    } else {
        yvars
            .iter()
            .map(|v| numeric_column(session, &v.var))
            .collect::<Result<_, _>>()?
    };
    let mut eligible: Vec<bool> = (0..n_obs)
        .map(|r| mask[r] && weights[r].is_some())
        .collect();
    if casewise {
        for (r, e) in eligible.iter_mut().enumerate() {
            *e = *e && columns.iter().all(|c| c[r].is_some());
        }
    }

    // Facets (`by()`), then categories of the over() variables inside each facet.
    let panels: Vec<(Option<PlotPanel>, Vec<usize>)> = match &gopts.by {
        Some(by) => by_panels(session, by, &eligible)?
            .into_iter()
            .map(|(p, rows)| (Some(p), rows))
            .collect(),
        None => vec![(None, (0..eligible.len()).filter(|&r| eligible[r]).collect())],
    };
    let over_vars: Vec<String> = overs.iter().map(|o| o.var.clone()).collect();
    let keep_missing = overs.iter().any(|o| o.missing);
    // Every over() level over the whole sample (shared by facets), each over sorted.
    let level_lists: Vec<Vec<(KeyAtom, String)>> = overs
        .iter()
        .map(|o| -> Result<Vec<(KeyAtom, String)>, SessionError> {
            let groups = group_rows(session, std::slice::from_ref(&o.var), &eligible, o.missing)?;
            let mut entries: Vec<(KeyAtom, String, Option<f64>)> = if let Some(ref sb) = o.sort_by {
                if let Ok(idx1) = sb.parse::<usize>() {
                    let y_idx = idx1.saturating_sub(1);
                    if y_idx >= yvars.len() {
                        return Err(SessionError::runtime(
                            198,
                            format!("sort({sb}): bar index out of range"),
                        ));
                    }
                    let stat = yvars[y_idx].stat;
                    let col = &columns[y_idx];
                    let total_w: f64 = (0..n_obs)
                        .filter(|&r| eligible[r] && col[r].is_some())
                        .filter_map(|r| weights[r])
                        .sum();
                    groups
                        .into_iter()
                        .map(|(key, grp_rows)| {
                            let atom = key[0].clone();
                            let (raw, label) = atom_text(session, &o.var, &atom);
                            let vals: Vec<(Option<f64>, f64)> = grp_rows
                                .iter()
                                .filter_map(|&r| weights[r].map(|w| (col[r], w)))
                                .collect();
                            let sv = compute_weighted(stat, &vals, total_w, wt_kind);
                            (atom, label.unwrap_or(raw), sv)
                        })
                        .collect()
                } else {
                    let resolved = resolve_varlist(session.dataset(), sb, false)?;
                    let sv_name = resolved.first().ok_or_else(|| {
                        SessionError::runtime(111, format!("variable {sb} not found"))
                    })?;
                    let scol = numeric_column(session, sv_name)?;
                    let total_w: f64 = (0..n_obs)
                        .filter(|&r| eligible[r] && scol[r].is_some())
                        .filter_map(|r| weights[r])
                        .sum();
                    groups
                        .into_iter()
                        .map(|(key, grp_rows)| {
                            let atom = key[0].clone();
                            let (raw, label) = atom_text(session, &o.var, &atom);
                            let vals: Vec<(Option<f64>, f64)> = grp_rows
                                .iter()
                                .filter_map(|&r| weights[r].map(|w| (scol[r], w)))
                                .collect();
                            let sv = compute_weighted(BarStat::Mean, &vals, total_w, wt_kind);
                            (atom, label.unwrap_or(raw), sv)
                        })
                        .collect()
                }
            } else {
                groups
                    .into_iter()
                    .map(|(key, _)| {
                        let atom = key[0].clone();
                        let (raw, label) = atom_text(session, &o.var, &atom);
                        (atom, label.unwrap_or(raw), None)
                    })
                    .collect()
            };
            if o.sort_by.is_some() {
                entries.sort_by(|a, b| match (a.2, b.2) {
                    (Some(x), Some(y)) => {
                        let ord = x.total_cmp(&y);
                        if o.descending { ord.reverse() } else { ord }
                    }
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (None, None) => a.0.cmp_key(&b.0),
                });
            } else if o.descending {
                entries.reverse();
            }
            Ok(entries.into_iter().map(|(a, l, _)| (a, l)).collect())
        })
        .collect::<Result<_, _>>()?;
    let n_levels: Vec<usize> = level_lists.iter().map(Vec::len).collect();
    let levels: Vec<Vec<Option<usize>>> = over_vars
        .iter()
        .zip(&level_lists)
        .map(|(v, list)| row_levels(session, v, list))
        .collect::<Result<_, _>>()?;

    // Series (legend keys) and categories (axis positions): with `asyvars` the first over()
    // groups become series.
    let series_over = asyvars.then_some(0usize);
    let category_overs: Vec<usize> = (0..overs.len())
        .filter(|&o| Some(o) != series_over)
        .collect();
    // Category combinations, outer over() first, inner fastest.
    let mut combos: Vec<Vec<usize>> = vec![Vec::new()];
    for &o in category_overs.iter().rev() {
        let mut next = Vec::new();
        for c in &combos {
            for l in 0..level_lists[o].len() {
                let mut v = c.clone();
                v.push(l);
                next.push(v);
            }
        }
        combos = next;
    }
    // `combos[k]` holds levels in `category_overs` reverse order; store them in over order.
    let combos: Vec<Vec<usize>> = combos
        .into_iter()
        .map(|mut v| {
            v.reverse();
            v
        })
        .collect();
    let series_levels = series_over.map_or(1, |o| level_lists[o].len());
    // The cell of `combos[k]` in series level `sl` is `sl * combos.len() + k`.
    let cell_overs: Vec<usize> = series_over
        .into_iter()
        .chain(category_overs.iter().rev().copied())
        .collect();
    let n_series = yvars.len() * series_levels;
    let series_label = |j: usize| -> String {
        let (v, l) = (j / series_levels, j % series_levels);
        match series_over {
            Some(o) if yvars.len() == 1 => level_lists[o][l].1.clone(),
            Some(o) => format!("{}: {}", yvars[v].var, level_lists[o][l].1),
            None => {
                if yvars[v].var.is_empty() {
                    yvars[v].stat.label()
                } else {
                    format!("{} of {}", yvars[v].stat.label(), yvars[v].var)
                }
            }
        }
    };

    let mut spec = PlotSpec::new("", PlotKind::Graph);
    spec.command = Some(command);
    if horizontal {
        spec.orientation = Orientation::Horizontal;
    }
    let mut kept_combos: Vec<usize> = (0..combos.len()).collect();
    let mut occupied_any = vec![false; combos.len()];
    let mut table: Vec<(Option<String>, Vec<SeriesValues>)> = Vec::new();
    for (panel, rows) in &panels {
        // values[j][k]
        let mut values: Vec<SeriesValues> = vec![vec![None; combos.len()]; n_series];
        let mut occupied = vec![false; combos.len()];
        let cells = rows_by_cell(rows, &levels, &n_levels, &cell_overs);
        for (v, yv) in yvars.iter().enumerate() {
            let col = &columns[v];
            let total: f64 = rows
                .iter()
                .filter(|&&r| col[r].is_some())
                .filter(|&&r| keep_missing || levels.iter().all(|l| l[r].is_some()))
                .filter_map(|&r| weights[r])
                .sum();
            for sl in 0..series_levels {
                for k in 0..combos.len() {
                    let members: Vec<(Option<f64>, f64)> = cells[sl * combos.len() + k]
                        .iter()
                        .copied()
                        .filter(|&r| yv.stat.keeps_missing() || col[r].is_some())
                        .filter_map(|r| weights[r].map(|w| (col[r], w)))
                        .collect();
                    if !members.is_empty() {
                        occupied[k] = true;
                    }
                    if members.is_empty() && yv.stat != BarStat::Count {
                        continue;
                    }
                    let value = if members.is_empty() {
                        None
                    } else {
                        compute_weighted(yv.stat, &members, total, wt_kind)
                    };
                    values[v * series_levels + sl][k] = value;
                }
            }
        }
        if percentages {
            for k in 0..combos.len() {
                let denom: f64 = (0..n_series)
                    .filter_map(|j| values[j][k])
                    .map(f64::abs)
                    .sum();
                if denom > 0.0 {
                    for s in &mut values {
                        if let Some(v) = s[k].as_mut() {
                            *v = 100.0 * (*v) / denom;
                        }
                    }
                }
            }
        }
        for (any, occ) in occupied_any.iter_mut().zip(&occupied) {
            *any = *any || *occ;
        }
        table.push((panel.as_ref().map(|p| p.id.clone()), values));
        if let Some(p) = panel {
            spec.panels.push(p.clone());
        }
    }
    if nofill || category_overs.len() < 2 {
        kept_combos.retain(|&k| occupied_any[k]);
    }
    let category_label = |k: usize| -> String {
        let parts: Vec<String> = category_overs
            .iter()
            .zip(&combos[k])
            .map(|(&o, &l)| level_lists[o][l].1.clone())
            .collect();
        parts.join(" ")
    };
    let n_cat = kept_combos.len().max(1);
    let has_categories = !category_overs.is_empty();
    let bw = if stack {
        0.6
    } else {
        0.8 / n_series.max(1) as f64
    };
    for (panel_id, values) in &table {
        let order: Vec<usize> = if stack {
            (0..n_series).rev().collect()
        } else {
            (0..n_series).collect()
        };
        for j in order {
            let mut bars = Vec::new();
            for (pos, &k) in kept_combos.iter().enumerate() {
                let Some(v) = values[j][k] else { continue };
                let height = if stack {
                    (0..=j).filter_map(|i| values[i][k]).sum::<f64>()
                } else {
                    v
                };
                let x = if horizontal {
                    pos as f64
                } else if stack {
                    pos as f64 + 1.0
                } else {
                    pos as f64 + 1.0 - 0.4 + bw * (j as f64 + 0.5)
                };
                bars.push((x, height));
            }
            spec.layers.push(PlotLayer::Bar {
                label: Some(series_label(j)),
                bars,
                bar_width: (!horizontal).then_some(bw),
                panel: panel_id.clone(),
                style: LayerStyle::default(),
                palette_slot: Some((j % SERIES_PALETTE.len()) as u8),
            });
        }
    }
    let labels: Vec<String> = (0..n_series).map(series_label).collect();
    let mut legend_opts = std::mem::take(&mut gopts.legend);
    if stack && legend_opts.order.is_none() {
        // Layers are drawn last series first; keys stay in series order.
        legend_opts.order = Some((1..=n_series).rev().collect());
    }
    let layer_labels: Vec<String> = if stack {
        labels.iter().rev().cloned().collect()
    } else {
        labels.clone()
    };
    let (legend, legend_order) = resolve_legend(&legend_opts, &layer_labels);
    gopts.legend = legend_opts;
    let value_title = if n_series == 1 {
        Some(series_label(0))
    } else {
        None
    };
    let cat_labels: Vec<String> = kept_combos.iter().map(|&k| category_label(k)).collect();
    if horizontal {
        apply_graph_options(&mut spec, &gopts, None, None);
        // The value axis of an hbar runs across: its ytitle()/yline() are the x axis'.
        spec.x_title = match &gopts.y_title {
            Some(lines) => (!lines.is_empty()).then(|| lines.join("\n")),
            None => value_title,
        };
        spec.y_title = None;
        spec.x_lines = gopts.y_lines.clone();
        spec.y_lines = Vec::new();
        let rows: Vec<serde_json::Value> = (0..n_cat)
            .map(|i| {
                json!({
                    "kind": "term",
                    "label": cat_labels.get(i).cloned().unwrap_or_default(),
                    "term": format!("c{i}"),
                    "equation": null,
                })
            })
            .collect();
        spec.metadata.insert("rows".into(), json!(rows));
        spec.metadata.insert(KERNEL_DRAWN.into(), json!(true));
    } else {
        apply_graph_options(&mut spec, &gopts, None, value_title);
        spec.x_title = gopts
            .x_title
            .as_ref()
            .and_then(|l| (!l.is_empty()).then(|| l.join("\n")));
        spec.x_ticks = if has_categories {
            cat_labels
                .iter()
                .enumerate()
                .map(|(i, l)| AxisTick {
                    value: i as f64 + 1.0,
                    label: l.clone(),
                })
                .collect()
        } else {
            vec![AxisTick {
                value: 1.0,
                label: String::new(),
            }]
        };
        spec.x_range = Some((0.5, n_cat as f64 + 0.5));
    }
    spec.legend = legend;
    spec.metadata
        .insert("legend_order".into(), json!(legend_order));
    spec.metadata.insert("series_count".into(), json!(n_series));
    if stack {
        spec.metadata.insert("stacked".into(), json!(true));
    }
    spec.metadata.insert(
        "bars".into(),
        json!({
            "family": family,
            "statistics": yvars.iter().map(|v| json!({"stat": v.stat.label(), "var": v.var})).collect::<Vec<_>>(),
            "over": over_vars,
            "series": labels,
            "categories": cat_labels,
            "values": table.iter().map(|(p, values)| json!({
                "panel": p,
                "values": values.iter().map(|s| kept_combos.iter().map(|&k| s[k]).collect::<Vec<_>>()).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        }),
    );
    record_plot(session, spec, gopts.target())
}

// =============================================================================================
// graph box / graph hbox
// =============================================================================================

/// Box-plot cosmetic options accepted by `graph box` / `graph hbox`.
const BOX_COSMETIC: &[(&str, usize)] = &[
    ("box", 3),
    ("medtype", 4),
    ("medline", 4),
    ("medmarker", 4),
    ("cwhiskers", 4),
    ("lines", 4),
    ("capsize", 4),
    ("alsize", 4),
    ("marker", 3),
    ("intensity", 3),
    ("lintensity", 4),
    ("bargap", 4),
    ("outergap", 5),
    ("yalternate", 4),
    ("xalternate", 4),
    ("exclude0", 8),
    ("allcategories", 3),
    ("nolabel", 5),
    ("showyvars", 5),
    ("yvaroptions", 7),
    ("legend", 3),
    ("alabel", 4),
    ("blabel", 4),
    ("missing", 4),
    ("play", 4),
    ("fxsize", 6),
    ("fysize", 6),
    ("imargin", 4),
];

#[derive(Debug, Clone)]
struct BoxSummary {
    q1: f64,
    median: f64,
    q3: f64,
    lower_adj: f64,
    upper_adj: f64,
    outsides: Vec<f64>,
}

fn compute_box_summary(pairs: &[(f64, f64)], weighted: bool) -> Option<BoxSummary> {
    if pairs.is_empty() {
        return None;
    }
    let mut sorted = pairs.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let quartiles = pctile_cuts(&sorted, &[25.0, 50.0, 75.0], false, weighted);
    let (q1, median, q3) = (quartiles[0], quartiles[1], quartiles[2]);
    let iqr = q3 - q1;
    let lo_fence = q1 - 1.5 * iqr;
    let hi_fence = q3 + 1.5 * iqr;
    let mut lower_adj = q1;
    let mut upper_adj = q3;
    let mut outsides = Vec::new();
    for &(x, _) in pairs {
        if x < lo_fence || x > hi_fence {
            outsides.push(x);
        } else {
            if x < lower_adj {
                lower_adj = x;
            }
            if x > upper_adj {
                upper_adj = x;
            }
        }
    }
    Some(BoxSummary {
        q1,
        median,
        q3,
        lower_adj,
        upper_adj,
        outsides,
    })
}

/// `graph box varlist [if] [in] [aw|fw|pw] [, over(...) by(...) asyvars nooutsides cw ...]`
/// and `graph hbox ...`.
#[allow(clippy::too_many_lines)]
pub(super) fn exec_graph_box(
    session: &mut StataSession,
    rest: &str,
    horizontal: bool,
) -> Result<(), SessionError> {
    let family = if horizontal { "hbox" } else { "box" };
    let command = format!("graph {family} {}", rest.trim());
    let (main, opts_raw) = split_options(rest);
    let (main, weight) = split_weight(main)?;
    let (yvars_text, if_expr, in_range) = extract_if_in(&main)?;
    let yvars = resolve_varlist(session.dataset(), yvars_text.trim(), false)?;
    if yvars.is_empty() {
        return Err(SessionError::runtime(198, "varlist required"));
    }
    let mut overs: Vec<Over> = Vec::new();
    let mut gopts = GraphOptions::default();
    let mut asyvars = false;
    let mut nofill = false;
    let mut casewise = false;
    let mut nooutsides = false;
    for opt in parse_options(opts_raw)? {
        let n = opt.name.as_str();
        if n == "over" {
            overs.push(parse_over(session, opt.arg.as_deref().unwrap_or(""))?);
        } else if n == "asyvars" {
            asyvars = true;
        } else if n == "nofill" {
            nofill = true;
        } else if n == "cw" {
            casewise = true;
        } else if opt_is(n, "nooutsides", 5) {
            nooutsides = true;
        } else if opt_is(n, "legend", 3) {
            gopts.take(&opt, true)?;
        } else if [
            ("xtitle", 2),
            ("xlabels", 2),
            ("xscale", 3),
            ("xticks", 4),
            ("xmticks", 3),
            ("xmlabels", 3),
            ("xline", 3),
            ("xlines", 6),
        ]
        .iter()
        .any(|(full, min)| opt_is(n, full, *min))
        {
            return Err(SessionError::runtime(
                198,
                format!("option {n}() not allowed"),
            ));
        } else if gopts.take(&opt, true)? {
        } else if n == "sort" || BOX_COSMETIC.iter().any(|(full, min)| opt_is(n, full, *min)) {
            gopts.ignored.push(opt.name.clone());
        } else {
            return Err(SessionError::runtime(
                198,
                format!("option {n}() not allowed"),
            ));
        }
    }
    if overs.len() > 3 {
        return Err(SessionError::runtime(
            198,
            "too many over() options specified",
        ));
    }
    for i in 0..overs.len() {
        for j in (i + 1)..overs.len() {
            if overs[i].var == overs[j].var {
                return Err(SessionError::runtime(
                    5,
                    format!("over({}): variable repeated", overs[j].var),
                ));
            }
        }
    }
    if asyvars && overs.is_empty() {
        asyvars = false;
    }

    let mask = eval_row_mask(session, if_expr.as_deref(), in_range.as_ref())?;
    let (weights, wt_kind) = eval_bar_weights(session, weight.as_ref())?;
    let n_obs = session.dataset().n_obs();
    let columns: Vec<Vec<Option<f64>>> = yvars
        .iter()
        .map(|v| numeric_column(session, v))
        .collect::<Result<_, _>>()?;
    let mut eligible: Vec<bool> = (0..n_obs)
        .map(|r| mask[r] && weights[r].is_some())
        .collect();
    if casewise {
        for (r, e) in eligible.iter_mut().enumerate() {
            *e = *e && columns.iter().all(|c| c[r].is_some());
        }
    }

    let panels: Vec<(Option<PlotPanel>, Vec<usize>)> = match &gopts.by {
        Some(by) => by_panels(session, by, &eligible)?
            .into_iter()
            .map(|(p, rows)| (Some(p), rows))
            .collect(),
        None => vec![(None, (0..eligible.len()).filter(|&r| eligible[r]).collect())],
    };
    let over_vars: Vec<String> = overs.iter().map(|o| o.var.clone()).collect();
    let level_lists: Vec<Vec<(KeyAtom, String)>> = overs
        .iter()
        .map(|o| -> Result<Vec<(KeyAtom, String)>, SessionError> {
            let groups = group_rows(session, std::slice::from_ref(&o.var), &eligible, o.missing)?;
            let mut entries: Vec<(KeyAtom, String)> = groups
                .into_iter()
                .map(|(key, _)| {
                    let atom = key[0].clone();
                    let (raw, label) = atom_text(session, &o.var, &atom);
                    (atom, label.unwrap_or(raw))
                })
                .collect();
            if o.descending {
                entries.reverse();
            }
            Ok(entries)
        })
        .collect::<Result<_, _>>()?;
    let n_levels: Vec<usize> = level_lists.iter().map(Vec::len).collect();
    let levels: Vec<Vec<Option<usize>>> = over_vars
        .iter()
        .zip(&level_lists)
        .map(|(v, list)| row_levels(session, v, list))
        .collect::<Result<_, _>>()?;

    let series_over = asyvars.then_some(0usize);
    let category_overs: Vec<usize> = (0..overs.len())
        .filter(|&o| Some(o) != series_over)
        .collect();
    let mut combos: Vec<Vec<usize>> = vec![Vec::new()];
    for &o in category_overs.iter().rev() {
        let mut next = Vec::new();
        for c in &combos {
            for l in 0..level_lists[o].len() {
                let mut v = c.clone();
                v.push(l);
                next.push(v);
            }
        }
        combos = next;
    }
    let combos: Vec<Vec<usize>> = combos
        .into_iter()
        .map(|mut v| {
            v.reverse();
            v
        })
        .collect();
    let series_levels = series_over.map_or(1, |o| level_lists[o].len());
    // The cell of `combos[k]` in series level `sl` is `sl * combos.len() + k`.
    let cell_overs: Vec<usize> = series_over
        .into_iter()
        .chain(category_overs.iter().rev().copied())
        .collect();
    let n_series = yvars.len() * series_levels;
    let series_label = |j: usize| -> String {
        let (v, l) = (j / series_levels, j % series_levels);
        match series_over {
            Some(o) if yvars.len() == 1 => level_lists[o][l].1.clone(),
            Some(o) => format!("{}: {}", yvars[v], level_lists[o][l].1),
            None => var_label(session, &yvars[v]),
        }
    };

    let mut spec = PlotSpec::new("", PlotKind::Graph);
    spec.command = Some(command);
    let mut kept_combos: Vec<usize> = (0..combos.len()).collect();
    let mut occupied_any = vec![false; combos.len()];
    type PanelBoxes = (Option<String>, Vec<Vec<Option<BoxSummary>>>);
    let mut summaries: Vec<PanelBoxes> = Vec::new();

    for (panel, rows) in &panels {
        let mut panel_boxes: Vec<Vec<Option<BoxSummary>>> =
            vec![vec![None; combos.len()]; n_series];
        let mut occupied = vec![false; combos.len()];
        let cells = rows_by_cell(rows, &levels, &n_levels, &cell_overs);
        for (v, col) in columns.iter().enumerate() {
            for sl in 0..series_levels {
                for k in 0..combos.len() {
                    let members: Vec<(f64, f64)> = cells[sl * combos.len() + k]
                        .iter()
                        .filter_map(|&r| Some((col[r]?, weights[r]?)))
                        .collect();
                    if !members.is_empty() {
                        occupied[k] = true;
                        panel_boxes[v * series_levels + sl][k] =
                            compute_box_summary(&members, wt_kind != BarWeightKind::None);
                    }
                }
            }
        }
        for (any, occ) in occupied_any.iter_mut().zip(&occupied) {
            *any = *any || *occ;
        }
        summaries.push((panel.as_ref().map(|p| p.id.clone()), panel_boxes));
        if let Some(p) = panel {
            spec.panels.push(p.clone());
        }
    }
    if nofill || category_overs.len() < 2 {
        kept_combos.retain(|&k| occupied_any[k]);
    }
    let category_label = |k: usize| -> String {
        let parts: Vec<String> = category_overs
            .iter()
            .zip(&combos[k])
            .map(|(&o, &l)| level_lists[o][l].1.clone())
            .collect();
        parts.join(" ")
    };
    let n_cat = kept_combos.len().max(1);
    let has_categories = !category_overs.is_empty();
    let bw = 0.8 / n_series.max(1) as f64;
    let cat_labels: Vec<String> = kept_combos.iter().map(|&k| category_label(k)).collect();
    // `hbox` lists the categories from the top down.
    let category_pos = |p: f64| {
        if horizontal {
            n_cat as f64 + 1.0 - p
        } else {
            p
        }
    };
    let range_style = LayerStyle {
        marker: horizontal.then(|| "horizontal".to_string()),
        ..LayerStyle::default()
    };

    for (panel_id, panel_boxes) in &summaries {
        for (j, series_boxes) in panel_boxes.iter().enumerate().take(n_series) {
            let slot = (j % SERIES_PALETTE.len()) as u8;
            let mut whisker_segs = Vec::new();
            let mut box_segs = Vec::new();
            let mut med_pts = Vec::new();
            let mut out_pts = Vec::new();
            for (pos, &k) in kept_combos.iter().enumerate() {
                let Some(ref bx) = series_boxes[k] else {
                    continue;
                };
                let x = category_pos(pos as f64 + 0.6 + bw * (j as f64 + 0.5));
                let point = |v: f64| if horizontal { (v, x) } else { (x, v) };
                whisker_segs.push((x, bx.lower_adj, bx.upper_adj));
                box_segs.push((x, bx.q1, bx.q3));
                med_pts.push(point(bx.median));
                if !nooutsides {
                    out_pts.extend(bx.outsides.iter().map(|&v| point(v)));
                }
            }
            if !whisker_segs.is_empty() {
                spec.layers.push(PlotLayer::Rcap {
                    label: None,
                    intervals: whisker_segs,
                    panel: panel_id.clone(),
                    style: range_style.clone(),
                    palette_slot: Some(slot),
                });
            }
            if !box_segs.is_empty() {
                spec.layers.push(PlotLayer::Rcap {
                    label: Some(series_label(j)),
                    intervals: box_segs,
                    panel: panel_id.clone(),
                    style: range_style.clone(),
                    palette_slot: Some(slot),
                });
            }
            if !med_pts.is_empty() {
                spec.layers.push(PlotLayer::Scatter {
                    label: None,
                    points: med_pts,
                    panel: panel_id.clone(),
                    style: LayerStyle::default(),
                    palette_slot: Some(slot),
                });
            }
            if !out_pts.is_empty() {
                spec.layers.push(PlotLayer::Scatter {
                    label: None,
                    points: out_pts,
                    panel: panel_id.clone(),
                    style: LayerStyle::default(),
                    palette_slot: Some(slot),
                });
            }
        }
    }

    let labels: Vec<String> = (0..n_series).map(series_label).collect();
    let (legend, legend_order) = resolve_legend(&gopts.legend, &labels);
    let value_title = if n_series == 1 {
        Some(series_label(0))
    } else {
        None
    };
    let category_ticks: Vec<AxisTick> = if has_categories {
        cat_labels
            .iter()
            .enumerate()
            .map(|(i, l)| AxisTick {
                value: category_pos(i as f64 + 1.0),
                label: l.clone(),
            })
            .collect()
    } else {
        vec![AxisTick {
            value: 1.0,
            label: String::new(),
        }]
    };
    let category_range = Some((0.5, n_cat as f64 + 0.5));
    apply_graph_options(&mut spec, &gopts, None, value_title);
    if horizontal {
        // The value axis runs across: its ytitle() and yline() are the x axis'.
        spec.x_title = spec.y_title.take();
        spec.x_lines = std::mem::take(&mut spec.y_lines);
        spec.y_ticks = category_ticks;
        spec.y_range = category_range;
        spec.metadata.insert(KERNEL_DRAWN.into(), json!(true));
    } else {
        spec.x_ticks = category_ticks;
        spec.x_range = category_range;
    }
    spec.legend = legend;
    spec.metadata
        .insert("legend_order".into(), json!(legend_order));
    spec.metadata.insert("series_count".into(), json!(n_series));
    spec.metadata.insert(
        "boxes".into(),
        json!({
            "family": family,
            "vars": yvars,
            "over": over_vars,
            "series": labels,
            "categories": cat_labels,
        }),
    );
    record_plot(session, spec, gopts.target())
}

/// `graph pie varlist [if] [in] [weight] [, options]` or `graph pie [varname] [if] [in] [weight],
/// over(varname) [options]`.
pub(super) fn exec_graph_pie(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (main_raw, opts_raw) = split_options(rest);
    let (main_no_wt, weight_spec) = crate::estimation::sample::extract_weight_clause(main_raw)?;
    let (vars_raw, if_expr, in_range) = extract_if_in(&main_no_wt)?;
    let mut over_opt: Option<Over> = None;
    let mut gopts = GraphOptions::default();
    let mut sort = false;
    let mut descending = false;
    let mut missing = false;
    let mut casewise = false;
    for opt in parse_options(opts_raw)? {
        let n = opt.name.as_str();
        if n == "over" {
            if over_opt.is_some() {
                return Err(SessionError::runtime(
                    198,
                    "only one over() option allowed on graph pie",
                ));
            }
            over_opt = Some(parse_over(session, opt.arg.as_deref().unwrap_or(""))?);
        } else if n == "sort" {
            sort = true;
        } else if opt_is(n, "descending", 4) {
            descending = true;
        } else if opt_is(n, "missing", 4) {
            missing = true;
        } else if n == "cw" {
            casewise = true;
        } else if gopts.take(&opt, true)? {
        } else if [
            ("plabel", 4),
            ("pie", 3),
            ("angle0", 5),
            ("noclockwise", 5),
            ("allcategories", 6),
            ("intensity", 4),
            ("line", 4),
            ("pcycle", 4),
        ]
        .iter()
        .any(|(full, min)| opt_is(n, full, *min))
        {
            gopts.ignored.push(opt.name.clone());
        } else {
            return Err(SessionError::option_not_allowed(n));
        }
    }
    let mask = eval_row_mask(session, if_expr.as_deref(), in_range.as_ref())?;
    let weights: Option<Vec<Option<f64>>> = crate::commands::data_glue::weight_values(
        session,
        weight_spec.as_ref(),
        &[
            crate::estimation::sample::WeightKind::Frequency,
            crate::estimation::sample::WeightKind::Analytic,
            crate::estimation::sample::WeightKind::Probability,
        ],
    )?;
    let yvars = if vars_raw.trim().is_empty() {
        Vec::new()
    } else {
        resolve_varlist(session.dataset(), &vars_raw, false)?
    };
    for v in &yvars {
        if session
            .dataset()
            .variable(v)
            .is_some_and(|var| var.storage_type().is_string())
        {
            return Err(SessionError::runtime(109, "type mismatch"));
        }
    }
    if over_opt.is_some() && yvars.len() > 1 {
        return Err(SessionError::runtime(
            103,
            "too many variables specified with over()",
        ));
    }
    if over_opt.is_none() && yvars.is_empty() {
        return Err(SessionError::runtime(
            198,
            "graph pie requires varlist or over()",
        ));
    }
    if in_range.is_some() && gopts.by.is_some() {
        return Err(SessionError::runtime(190, "in may not be combined with by"));
    }
    let ycols: Vec<Vec<Option<f64>>> = yvars
        .iter()
        .map(|v| numeric_column(session, v))
        .collect::<Result<_, _>>()?;
    let n_obs = mask.len();
    let eligible: Vec<bool> = (0..n_obs)
        .map(|r| {
            let base = mask[r]
                && weights
                    .as_ref()
                    .is_none_or(|wv| wv[r].is_some_and(|w| w > 0.0));
            if base && casewise && !ycols.is_empty() {
                ycols.iter().all(|c| c[r].is_some())
            } else {
                base
            }
        })
        .collect();
    let panels: Vec<(Option<PlotPanel>, Vec<usize>)> = match &gopts.by {
        Some(by) => by_panels(session, by, &eligible)?
            .into_iter()
            .map(|(p, rows)| (Some(p), rows))
            .collect(),
        None => vec![(None, (0..n_obs).filter(|&r| eligible[r]).collect())],
    };

    // Build ONE shared canonical slice ordering across all panels so every `by()` panel aligns
    // with the shared `spec.x_ticks` labels (keeping every `over()` category at its canonical
    // slot with 0 when absent from a panel; with `sort`, uses pooled totals for shared order).
    let mut spec = PlotSpec::new("", PlotKind::Graph);
    let mut panel_meta: Vec<serde_json::Value> = Vec::new();
    let mut last_slices: Vec<(String, f64)> = Vec::new();
    let mut last_total: f64 = 0.0;

    if let Some(ov) = &over_opt {
        let ov_vars = [ov.var.clone()];
        let all_groups = group_rows(session, &ov_vars, &eligible, missing || ov.missing)?;
        let mut shared_cats: Vec<(Vec<KeyAtom>, String, f64)> = Vec::new();
        for (key, rows) in all_groups {
            let (lbl, _) = group_label(session, &ov_vars, &key);
            let mut sum = 0.0;
            let mut had_val = false;
            for row in rows {
                let w = match &weights {
                    Some(wv) => match wv[row] {
                        Some(w) if w > 0.0 => w,
                        _ => continue,
                    },
                    None => 1.0,
                };
                let add_val = if let Some(yc) = ycols.first() {
                    match yc[row] {
                        Some(v) => {
                            if v < 0.0 {
                                return Err(SessionError::runtime(
                                    459,
                                    "negative values not allowed in graph pie",
                                ));
                            }
                            v * w
                        }
                        None => continue,
                    }
                } else {
                    w
                };
                sum += add_val;
                had_val = true;
            }
            if had_val {
                shared_cats.push((key, lbl, sum));
            }
        }
        if ov.descending {
            shared_cats.reverse();
        }
        if sort {
            shared_cats.sort_by(|a, b| a.2.total_cmp(&b.2));
        }
        if descending {
            shared_cats.reverse();
        }
        spec.x_ticks = shared_cats
            .iter()
            .enumerate()
            .map(|(i, (_, lbl, _))| AxisTick {
                value: i as f64 + 1.0,
                label: lbl.clone(),
            })
            .collect();

        for (panel_opt, panel_rows) in panels {
            let mut pmask = vec![false; n_obs];
            for &r in &panel_rows {
                pmask[r] = true;
            }
            let p_groups = group_rows(session, &ov_vars, &pmask, missing || ov.missing)?;
            let mut slices: Vec<(String, f64)> = Vec::with_capacity(shared_cats.len());
            for (cat_key, cat_lbl, _) in &shared_cats {
                let mut sum = 0.0;
                if let Some((_, rows)) = p_groups
                    .iter()
                    .find(|(gk, _)| cmp_keys(gk, cat_key) == Ordering::Equal)
                {
                    for &row in rows {
                        let w = match &weights {
                            Some(wv) => match wv[row] {
                                Some(w) if w > 0.0 => w,
                                _ => continue,
                            },
                            None => 1.0,
                        };
                        let add_val = if let Some(yc) = ycols.first() {
                            match yc[row] {
                                Some(v) => v * w,
                                None => continue,
                            }
                        } else {
                            w
                        };
                        sum += add_val;
                    }
                }
                slices.push((cat_lbl.clone(), sum));
            }
            let total: f64 = slices.iter().map(|(_, v)| v.max(0.0)).sum();
            let bars: Vec<(f64, f64)> = slices
                .iter()
                .enumerate()
                .map(|(i, (_, v))| {
                    let share = if total > 0.0 {
                        100.0 * v.max(0.0) / total
                    } else {
                        0.0
                    };
                    (i as f64 + 1.0, share)
                })
                .collect();
            let panel_id = panel_opt.as_ref().map(|p| p.id.clone());
            let panel_lbl = panel_opt.as_ref().map(|p| p.label.clone());
            if let Some(p) = panel_opt {
                spec.panels.push(p);
            }
            spec.layers.push(PlotLayer::Bar {
                label: Some("pie".to_string()),
                bars,
                bar_width: Some(0.7),
                panel: panel_id,
                style: LayerStyle::default(),
                palette_slot: Some(0),
            });
            panel_meta.push(json!({
                "panel": panel_lbl,
                "slices": slices.iter().map(|(l, v)| json!({"label": l, "value": v})).collect::<Vec<_>>(),
                "total": total,
            }));
            last_slices = slices;
            last_total = total;
        }
    } else {
        // Varlist form: compute shared variable order over the full eligible sample so every
        // `by()` panel keeps variables aligned with `spec.x_ticks`.
        let mut var_order: Vec<(usize, String, f64)> = Vec::with_capacity(yvars.len());
        for (yi, yv) in yvars.iter().enumerate() {
            let yc = &ycols[yi];
            let mut sum = 0.0;
            for (row, &on) in eligible.iter().enumerate() {
                if !on {
                    continue;
                }
                let w = match &weights {
                    Some(wv) => match wv[row] {
                        Some(w) if w > 0.0 => w,
                        _ => continue,
                    },
                    None => 1.0,
                };
                if let Some(v) = yc[row] {
                    if v < 0.0 {
                        return Err(SessionError::runtime(
                            459,
                            "negative values not allowed in graph pie",
                        ));
                    }
                    sum += v * w;
                }
            }
            var_order.push((yi, yv.clone(), sum));
        }
        if sort {
            var_order.sort_by(|a, b| a.2.total_cmp(&b.2));
        }
        if descending {
            var_order.reverse();
        }
        spec.x_ticks = var_order
            .iter()
            .enumerate()
            .map(|(i, (_, lbl, _))| AxisTick {
                value: i as f64 + 1.0,
                label: lbl.clone(),
            })
            .collect();

        for (panel_opt, panel_rows) in panels {
            let mut slices: Vec<(String, f64)> = Vec::with_capacity(var_order.len());
            for &(yi, ref yv, _) in &var_order {
                let yc = &ycols[yi];
                let mut sum = 0.0;
                for &row in &panel_rows {
                    let w = match &weights {
                        Some(wv) => match wv[row] {
                            Some(w) if w > 0.0 => w,
                            _ => continue,
                        },
                        None => 1.0,
                    };
                    if let Some(v) = yc[row] {
                        sum += v * w;
                    }
                }
                slices.push((yv.clone(), sum));
            }
            let total: f64 = slices.iter().map(|(_, v)| v.max(0.0)).sum();
            let bars: Vec<(f64, f64)> = slices
                .iter()
                .enumerate()
                .map(|(i, (_, v))| {
                    let share = if total > 0.0 {
                        100.0 * v.max(0.0) / total
                    } else {
                        0.0
                    };
                    (i as f64 + 1.0, share)
                })
                .collect();
            let panel_id = panel_opt.as_ref().map(|p| p.id.clone());
            let panel_lbl = panel_opt.as_ref().map(|p| p.label.clone());
            if let Some(p) = panel_opt {
                spec.panels.push(p);
            }
            spec.layers.push(PlotLayer::Bar {
                label: Some("pie".to_string()),
                bars,
                bar_width: Some(0.7),
                panel: panel_id,
                style: LayerStyle::default(),
                palette_slot: Some(0),
            });
            panel_meta.push(json!({
                "panel": panel_lbl,
                "slices": slices.iter().map(|(l, v)| json!({"label": l, "value": v})).collect::<Vec<_>>(),
                "total": total,
            }));
            last_slices = slices;
            last_total = total;
        }
    }
    apply_graph_options(&mut spec, &gopts, None, Some("Percent".to_string()));
    if panel_meta.len() > 1 {
        spec.metadata
            .insert("pie".into(), json!({ "panels": panel_meta }));
    } else {
        spec.metadata.insert(
            "pie".into(),
            json!({
                "slices": last_slices.iter().map(|(l, v)| json!({"label": l, "value": v})).collect::<Vec<_>>(),
                "total": last_total,
            }),
        );
    }
    record_plot(session, spec, gopts.target())
}
