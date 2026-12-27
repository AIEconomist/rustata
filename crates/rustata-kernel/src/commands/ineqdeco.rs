//! Clean-room inequality decomposition command `ineqdeco`.
//!
//! Computes standard inequality indices on positive observations (`y > 0`) under optional
//! `fweight` / `aweight` and `bygroup()` subgroup decomposition:
//! - Percentile ratios: `p90/p10`, `p90/p50`, `p10/p50`, `p75/p25`
//! - Gini coefficient (`r(gini)`)
//! - Generalized Entropy family: `GE(-1)` (`r(gem1)`), `GE(0)` (`r(ge0)`), `GE(1)` (`r(ge1)`),
//!   `GE(2)` (`r(ge2)`) with exact additive within/between decomposition under `bygroup()`
//! - Atkinson family: `A(0.5)` (`r(ahalf)` / `r(a05)`), `A(1)` (`r(a1)`), `A(2)` (`r(a2)`).

use std::collections::BTreeMap;

use crate::commands::data_glue::weighted_percentile;
use crate::commands::{
    eval_row_mask, extract_if_in, parse_options, resolve_varlist, split_options,
};
use crate::dataset::{StataNum, StataValue};
use crate::estimation::sample::{WeightKind, extract_weight_clause};
use crate::session::{ReturnStore, SessionError, StataScalar, StataSession};

fn opt_is(name: &str, full: &str, min: usize) -> bool {
    name.len() >= min && full.starts_with(name)
}

#[derive(Debug, Clone)]
struct IneqStats {
    n_obs: usize,
    sum_w: f64,
    mean: f64,
    sd: f64,
    min: f64,
    max: f64,
    p5: f64,
    p10: f64,
    p25: f64,
    p50: f64,
    p75: f64,
    p90: f64,
    p95: f64,
    gini: f64,
    gem1: f64,
    ge0: f64,
    ge1: f64,
    ge2: f64,
    ahalf: f64,
    a1: f64,
    a2: f64,
}

fn compute_ineq_stats(pairs: &[(f64, f64)]) -> Option<IneqStats> {
    if pairs.is_empty() {
        return None;
    }
    let mut sorted = pairs.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));

    let sum_w: f64 = sorted.iter().map(|p| p.1).sum();
    if !sum_w.is_finite() || sum_w <= 0.0 {
        return None;
    }
    let mean = sorted.iter().map(|&(y, w)| w * y).sum::<f64>() / sum_w;
    if !mean.is_finite() || mean <= 0.0 {
        return None;
    }
    let var = if sorted.len() > 1 {
        let ss: f64 = sorted.iter().map(|&(y, w)| w * (y - mean).powi(2)).sum();
        ss / sum_w
    } else {
        0.0
    };
    let sd = var.sqrt();
    let min = sorted[0].0;
    let max = sorted.last().unwrap().0;

    // Exact weighted Gini using normalized weights `p_i = w_i / sum_w` to avoid `sum_w^2` overflow:
    // G = (1 / mu) * sum_i p_i * y_i * (2 * cum_before_i + p_i - 1).
    let mut cum_before = 0.0;
    let mut gini_num = 0.0;
    for &(y, w) in &sorted {
        let p = w / sum_w;
        gini_num += p * y * (2.0 * cum_before + p - 1.0);
        cum_before += p;
    }
    let gini = (gini_num / mean).max(0.0);

    // Generalized Entropy & Atkinson indices.
    let mut sum_inv_ratio = 0.0;
    let mut sum_log_ratio = 0.0;
    let mut sum_r_log_r = 0.0;
    let mut sum_r2 = 0.0;
    let mut sum_sqrt_r = 0.0;
    for &(y, w) in &sorted {
        let r = y / mean;
        let ln_r = r.ln();
        sum_inv_ratio += w * (1.0 / r);
        sum_log_ratio += w * (-ln_r);
        sum_r_log_r += w * r * ln_r;
        sum_r2 += w * r * r;
        sum_sqrt_r += w * r.sqrt();
    }
    let mean_inv_r = sum_inv_ratio / sum_w;
    let gem1 = 0.5 * (mean_inv_r - 1.0);
    let ge0 = sum_log_ratio / sum_w;
    let ge1 = sum_r_log_r / sum_w;
    let ge2 = 0.5 * (sum_r2 / sum_w - 1.0);

    let ahalf = 1.0 - (sum_sqrt_r / sum_w).powi(2);
    let a1 = 1.0 - (-ge0).exp();
    let a2 = 1.0 - 1.0 / mean_inv_r;

    Some(IneqStats {
        n_obs: sorted.len(),
        sum_w,
        mean,
        sd,
        min,
        max,
        p5: weighted_percentile(&sorted, sum_w, 5.0),
        p10: weighted_percentile(&sorted, sum_w, 10.0),
        p25: weighted_percentile(&sorted, sum_w, 25.0),
        p50: weighted_percentile(&sorted, sum_w, 50.0),
        p75: weighted_percentile(&sorted, sum_w, 75.0),
        p90: weighted_percentile(&sorted, sum_w, 90.0),
        p95: weighted_percentile(&sorted, sum_w, 95.0),
        gini,
        gem1,
        ge0,
        ge1,
        ge2,
        ahalf,
        a1,
        a2,
    })
}

/// Execute `ineqdeco varname [if] [in] [weight] [, bygroup(varname) welfare summarize]`.
#[allow(clippy::too_many_lines)]
pub fn exec_ineqdeco(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (main_raw, opts_raw) = split_options(rest);
    let (body_no_wt, wt_clause) = extract_weight_clause(main_raw)?;
    let weight = match wt_clause {
        Some(ws) => {
            if !matches!(ws.kind, WeightKind::Frequency | WeightKind::Analytic) {
                return Err(SessionError::runtime(
                    101,
                    format!("{} weights not allowed with ineqdeco", ws.kind.stata_name()),
                ));
            }
            Some(ws)
        }
        None => None,
    };

    let (var_raw, if_expr, in_range) = extract_if_in(&body_no_wt)?;
    let vars = resolve_varlist(session.dataset(), var_raw.trim(), false)?;
    if vars.len() != 1 {
        return Err(SessionError::runtime(
            if vars.is_empty() { 100 } else { 103 },
            "ineqdeco requires exactly one variable",
        ));
    }
    let y_name = &vars[0];

    let mut bygroup: Option<String> = None;
    let mut _welfare = false;
    let mut _summarize = false;
    for opt in parse_options(opts_raw)? {
        let n = opt.name.as_str();
        if opt_is(n, "bygroup", 2) {
            let arg = opt.arg.as_deref().unwrap_or("").trim();
            let resolved = resolve_varlist(session.dataset(), arg, false)?;
            if resolved.len() != 1 {
                return Err(SessionError::runtime(
                    198,
                    format!("bygroup({arg}) invalid"),
                ));
            }
            bygroup = Some(resolved.into_iter().next().unwrap());
        } else if opt_is(n, "welfare", 1) && opt.arg.is_none() {
            _welfare = true;
        } else if opt_is(n, "summarize", 1) && opt.arg.is_none() {
            _summarize = true;
        } else {
            return Err(SessionError::option_not_allowed(&opt.name));
        }
    }

    let n_obs = session.dataset().n_obs();
    let mask = if n_obs == 0 {
        Vec::new()
    } else {
        eval_row_mask(session, if_expr.as_deref(), in_range.as_ref())?
    };

    // Evaluate optional weight expression per row.
    let w_expr_ast = match &weight {
        Some(ws) => Some(crate::runtime::expr::parse_expr(&ws.expr)?),
        None => None,
    };

    let y_var = session
        .dataset()
        .variable(y_name)
        .ok_or_else(|| SessionError::runtime(111, format!("variable {y_name} not found")))?;
    if !y_var.storage_type().is_numeric() {
        return Err(SessionError::runtime(109, "type mismatch"));
    }

    let mut all_pairs: Vec<(f64, f64)> = Vec::new();
    let mut by_groups: BTreeMap<String, Vec<(f64, f64)>> = BTreeMap::new();
    let mut n_nonpos = 0usize;

    for (r, &keep) in mask.iter().enumerate().take(n_obs) {
        if !keep {
            continue;
        }
        let Some(StataNum::Finite(y)) = session
            .dataset()
            .variable(y_name)
            .and_then(|v| v.data().get_num(r))
        else {
            continue;
        };
        let w = match &w_expr_ast {
            None => 1.0,
            Some(ast) => match crate::runtime::expr::eval_expr(ast, session, Some(r))? {
                StataValue::Numeric(StataNum::Finite(wv)) if wv < 0.0 => {
                    return Err(SessionError::runtime(402, "negative weights encountered"));
                }
                StataValue::Numeric(StataNum::Finite(0.0)) => {
                    continue;
                }
                StataValue::Numeric(StataNum::Finite(wv)) if wv.is_finite() => {
                    if weight
                        .as_ref()
                        .is_some_and(|ws| ws.kind == WeightKind::Frequency)
                        && wv.fract() != 0.0
                    {
                        return Err(SessionError::runtime(
                            401,
                            "may not use noninteger frequency weights",
                        ));
                    }
                    wv
                }
                _ => continue,
            },
        };
        if y <= 0.0 {
            n_nonpos += 1;
            continue;
        }
        if let Some(ref gname) = bygroup {
            let gkey = match session
                .dataset()
                .variable(gname)
                .and_then(|v| v.data().get(r))
            {
                Some(StataValue::Numeric(StataNum::Finite(gv))) => {
                    if gv.fract() == 0.0 {
                        format!("{gv:.0}")
                    } else {
                        format!("{gv}")
                    }
                }
                Some(StataValue::Str(s)) if !s.is_empty() => s,
                _ => continue,
            };
            by_groups.entry(gkey).or_default().push((y, w));
        }
        all_pairs.push((y, w));
    }

    let Some(stats) = compute_ineq_stats(&all_pairs) else {
        return Err(SessionError::runtime(2000, "no observations"));
    };

    let mut r_store = ReturnStore::default();
    let set_f = |store: &mut ReturnStore, k: &str, v: f64| {
        if v.is_finite() {
            store.set_scalar(k, StataScalar::Float(v));
        }
    };
    let n_reported = if weight
        .as_ref()
        .is_some_and(|ws| ws.kind == WeightKind::Frequency)
    {
        stats.sum_w
    } else {
        stats.n_obs as f64
    };
    set_f(&mut r_store, "N", n_reported);
    set_f(&mut r_store, "sumw", stats.sum_w);
    set_f(&mut r_store, "mean", stats.mean);
    set_f(&mut r_store, "sd", stats.sd);
    set_f(&mut r_store, "min", stats.min);
    set_f(&mut r_store, "max", stats.max);
    set_f(&mut r_store, "p5", stats.p5);
    set_f(&mut r_store, "p10", stats.p10);
    set_f(&mut r_store, "p25", stats.p25);
    set_f(&mut r_store, "p50", stats.p50);
    set_f(&mut r_store, "p75", stats.p75);
    set_f(&mut r_store, "p90", stats.p90);
    set_f(&mut r_store, "p95", stats.p95);
    set_f(&mut r_store, "p90p10", stats.p90 / stats.p10);
    set_f(&mut r_store, "p90p50", stats.p90 / stats.p50);
    set_f(&mut r_store, "p10p50", stats.p10 / stats.p50);
    set_f(&mut r_store, "p75p25", stats.p75 / stats.p25);
    set_f(&mut r_store, "gini", stats.gini);
    set_f(&mut r_store, "gem1", stats.gem1);
    set_f(&mut r_store, "ge0", stats.ge0);
    set_f(&mut r_store, "ge1", stats.ge1);
    set_f(&mut r_store, "ge2", stats.ge2);
    set_f(&mut r_store, "ahalf", stats.ahalf);
    set_f(&mut r_store, "a05", stats.ahalf);
    set_f(&mut r_store, "a1", stats.a1);
    set_f(&mut r_store, "a2", stats.a2);

    // Subgroup GE decomposition under `bygroup()`.
    if bygroup.is_some() && !by_groups.is_empty() {
        let mut within_gem1 = 0.0;
        let mut within_ge0 = 0.0;
        let mut within_ge1 = 0.0;
        let mut within_ge2 = 0.0;
        let mut between_pairs: Vec<(f64, f64)> = Vec::new();
        let mut levels = Vec::new();

        for (gkey, gpairs) in &by_groups {
            let Some(gs) = compute_ineq_stats(gpairs) else {
                continue;
            };
            let v_k = gs.sum_w / stats.sum_w;
            let lambda_k = gs.mean / stats.mean;
            let s_k = v_k * lambda_k;
            within_gem1 += v_k * (1.0 / lambda_k) * gs.gem1;
            within_ge0 += v_k * gs.ge0;
            within_ge1 += s_k * gs.ge1;
            within_ge2 += v_k * lambda_k * lambda_k * gs.ge2;
            between_pairs.push((gs.mean, gs.sum_w));
            levels.push(gkey.clone());

            // Sanitize group key for scalar suffixes (matches Stata `ineqdeco`).
            let suffix: String = gkey
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            set_f(&mut r_store, &format!("v_{suffix}"), v_k);
            set_f(&mut r_store, &format!("s_{suffix}"), s_k);
            set_f(&mut r_store, &format!("mean_{suffix}"), gs.mean);
            set_f(&mut r_store, &format!("lambda_{suffix}"), lambda_k);
            set_f(&mut r_store, &format!("gini_{suffix}"), gs.gini);
            set_f(&mut r_store, &format!("gem1_{suffix}"), gs.gem1);
            set_f(&mut r_store, &format!("ge0_{suffix}"), gs.ge0);
            set_f(&mut r_store, &format!("ge1_{suffix}"), gs.ge1);
            set_f(&mut r_store, &format!("ge2_{suffix}"), gs.ge2);
            set_f(&mut r_store, &format!("ahalf_{suffix}"), gs.ahalf);
            set_f(&mut r_store, &format!("a1_{suffix}"), gs.a1);
            set_f(&mut r_store, &format!("a2_{suffix}"), gs.a2);
        }
        if let Some(bt) = compute_ineq_stats(&between_pairs) {
            set_f(&mut r_store, "within_gem1", within_gem1);
            set_f(&mut r_store, "within_ge0", within_ge0);
            set_f(&mut r_store, "within_ge1", within_ge1);
            set_f(&mut r_store, "within_ge2", within_ge2);
            set_f(&mut r_store, "between_gem1", bt.gem1);
            set_f(&mut r_store, "between_ge0", bt.ge0);
            set_f(&mut r_store, "between_ge1", bt.ge1);
            set_f(&mut r_store, "between_ge2", bt.ge2);
        }
        r_store.set_macro("levels", levels.join(" "));
    }

    if session.output_enabled() {
        if n_nonpos > 0 {
            session.write_output_line(&format!(
                "Warning: {y_name} has {n_nonpos} values <= 0. Not used in calculations"
            ));
        }
        session.write_output_line("");
        session.write_output_line("Percentile ratios");
        session.write_output_line(&format!(
            "  p90/p10 = {:>8.3}   p90/p50 = {:>8.3}   p10/p50 = {:>8.3}   p75/p25 = {:>8.3}",
            stats.p90 / stats.p10,
            stats.p90 / stats.p50,
            stats.p10 / stats.p50,
            stats.p75 / stats.p25
        ));
        session.write_output_line(
            "Generalized Entropy indices GE(a), where a = income difference sensitivity",
        );
        session.write_output_line(&format!(
            "  GE(-1) = {:>8.5}   GE(0) = {:>8.5}   GE(1) = {:>8.5}   GE(2) = {:>8.5}   Gini = {:>8.5}",
            stats.gem1, stats.ge0, stats.ge1, stats.ge2, stats.gini
        ));
        session.write_output_line(
            "Atkinson indices, A(e), where e > 0 is the inequality aversion parameter",
        );
        session.write_output_line(&format!(
            "  A(0.5) = {:>8.5}   A(1)  = {:>8.5}   A(2)  = {:>8.5}",
            stats.ahalf, stats.a1, stats.a2
        ));
    }

    *session.r_returns_mut() = r_store;
    Ok(())
}
