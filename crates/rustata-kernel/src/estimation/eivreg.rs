//! `eivreg`: linear regression with regressors that are measured with error, checked
//! black-box against StataNow/SE 19.5.
//!
//! `eivreg depvar indepvars [if] [in] [aw fw], reliab(varname # ...) [level(#) ...]`. With the
//! reliability `r_j` (1 for a regressor that `reliab()` does not name) and the weighted sum of
//! squares `SS_j` of regressor `j` around its mean:
//! - `A = X'WX - diag((1 - r_j) SS_j)` and `b = A^-1 X'Wy`;
//! - `V = A^-1 (sum of w^2 psi psi') A^-1` without a degrees-of-freedom factor, where row `i` has
//!   `psi_j = x_j e + (1 - r_j) (x_j - mean_j)^2 b_j` (`w` instead of `w^2` for `fweight`s).
//!
//! No regressor is ever omitted: a collinear one ends in r(2001). A reliability outside `(0, 1]`,
//! an `A` that is not positive definite and a residual variance that is not positive are r(399).
//! Stata sums raw products, so its `e(r2)` and `e(rmse)` lose digits when a regressor has a large
//! mean (six are left at 1,000 standard deviations). The deviations from the means here do not.

use std::collections::BTreeMap;

use crate::commands::{resolve_varlist, split_options};
use crate::dataset::StataDataset;
use crate::dataset::ts_ops::{is_ts_column_name, with_ts_columns};
use crate::estimation::count_censored::try_replay_cmd;
use crate::estimation::factor::FittedComponent;
use crate::estimation::ivregress::cholesky;
use crate::estimation::ml_common::{
    ModelDataSpec, abbrev, build_model_data, cross, embed, gather_x, invert_sym, mat_vec, matmul,
    put, put_macros, put_weight_macros, screen_collinear, sym_invsym_pivoted, wald_invsym,
};
use crate::estimation::result::{
    DisplayOptions, EstimationResult, PredictionLink, clear_last_explicit_level, parse_level_option,
};
use crate::estimation::sample::WeightKind;
use crate::runtime::ado_loader::{OptionToken, split_option_tokens};
use crate::runtime::ado_spine::confidence_level;
use crate::runtime::expr_ext::parse_display_format;
use crate::session::{SessionError, StataScalar, StataSession};

/// A sum of squared residuals below this share of the total is rounding error of an exact fit.
const EXACT_FIT: f64 = 1e-14;

fn error(rc: i32, text: impl Into<String>) -> SessionError {
    SessionError::runtime(rc, text.into())
}

/// Execute `eivreg`.
pub fn exec_eivreg(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    crate::estimation::fixreg_bridge::with_interrupt_rollback(session, |session| {
        let (main, options) = split_options(rest);
        let (reliab, level) = parse_options(options)?;
        let level = level.unwrap_or_else(|| confidence_level(session));
        if main.trim().is_empty() {
            let is_last = session.e_returns().get_macro("cmd") == Some("eivreg");
            if is_last && reliab.is_some() {
                return Err(SessionError::option_not_allowed("reliab()"));
            }
            try_replay_cmd(session, "eivreg", main, level, DisplayOptions::default())?;
        } else {
            let result = with_ts_columns(session, true, |session| {
                fit(session, rest, main, reliab.as_deref().unwrap_or(""))
            })?;
            result.publish_to_session_at_level(session, level)?;
        }
        post_table(session, level);
        Ok(())
    })
}

/// Options for the look of the table, which change no result.
pub(crate) const TABLE_OPTIONS: &str = "coeflegend coefl selegend noci nopvalues nopv vsquish lstretch \
    nolstretch noomitted baselevel baselevels allbaselevels noemptycells nofvlabel cnsreport \
    nocnsreport cformat pformat sformat fvwrap fvwrapon";

/// The text of `reliab()` and the level.
fn parse_options(options: &str) -> Result<(Option<String>, Option<f64>), SessionError> {
    let (mut reliab, mut levels) = (None, Vec::new());
    let mut seen = Vec::new();
    for OptionToken {
        name, arg: given, ..
    } in split_option_tokens(options)
    {
        let arg = given.as_deref().map(str::trim);
        match arg {
            Some(arg) if abbrev(&name, "reliab", 1) && reliab.is_none() => {
                reliab = Some(arg.to_string());
            }
            // The first of at most two levels counts, `level()` as the default one.
            Some(_) if abbrev(&name, "level", 1) && levels.len() < 2 => {
                let is_default = given.as_deref() == Some("");
                levels.push((!is_default).then(|| parse_level_option(arg)).transpose()?);
            }
            _ if name == "eform" => {
                return Err(SessionError::not_implemented("eivreg, eform"));
            }
            _ => {
                let is_format = name.ends_with("format");
                let known = TABLE_OPTIONS.split(' ').any(|own| own == name);
                let is_valid = known && arg.is_some() == (is_format || name.starts_with("fvw"));
                let is_first = !seen.contains(&name);
                seen.push(name.clone());
                let hides = |what: &str| seen.iter().any(|name| name.starts_with(what));
                if !is_valid || !is_first || hides("noci") && hides("nopv") {
                    return Err(SessionError::option_not_allowed(&name));
                }
                let format = arg.unwrap_or("");
                let is_number = parse_display_format(format).is_some() && !format.ends_with('s');
                if is_format && !format.is_empty() && !is_number {
                    return Err(error(7, format!("option {name}() invalid")));
                }
            }
        }
    }
    let level = levels.first().copied().flatten();
    // The tables read the level that was parsed last.
    clear_last_explicit_level();
    if let Some(level) = level {
        parse_level_option(Some(&level.to_string()))?;
    }
    Ok((reliab, level))
}

/// `1 - r` of the pairs in `reliab(varname # ...)` by column, and the text of `e(rellist)`.
/// Black-box Stata 19.5: a pair is checked completely before the next one is read, and a comma
/// may only end a name.
fn parse_reliab(
    data: &StataDataset,
    text: &str,
    column: impl Fn(&str) -> Result<usize, SessionError>,
) -> Result<(BTreeMap<usize, f64>, String), SessionError> {
    let mut words = text.split_whitespace();
    let (mut unreliable, mut rellist) = (BTreeMap::new(), String::new());
    while let Some(word) = words.next() {
        let word = word.trim_end_matches(',');
        if word.is_empty() {
            return Err(error(100, "varlist required"));
        }
        let letter = |c: char| c.is_alphabetic() || c == '_';
        let dotted = word.contains('.') && word.contains(letter) && word.parse::<f64>().is_err();
        if dotted || word.contains(['=', '#', '[']) {
            return Err(error(101, "operators not allowed in reliab()"));
        }
        if !word.starts_with(letter) || word.contains([',', '*', '-']) {
            return Err(error(198, format!("{word} invalid name")));
        }
        let not_found = || error(111, format!("variable {word} not found"));
        let found = resolve_varlist(data, word, false).ok();
        let found = found.filter(|_| !word.contains(['?', '~']));
        let name = found.and_then(|found| found.into_iter().next());
        let name = name.ok_or_else(not_found)?;
        let number = words.next().unwrap_or("");
        let plain = number.starts_with(|c: char| c.is_ascii_digit() || "+-.".contains(c));
        let value = number.replace(['d', 'D'], "e").parse::<f64>().ok();
        let Some(value) = value.filter(|_| plain) else {
            return Err(error(7, format!("'{number}' found where number expected")));
        };
        let column = column(&name)?;
        if !(value > 0.0 && value <= 1.0) {
            return Err(error(399, format!("reliability {number} not in (0, 1]")));
        }
        if unreliable.insert(column, 1.0 - value).is_some() {
            let text = format!("eivreg with two reliabilities for {name}");
            return Err(SessionError::not_implemented(text));
        }
        rellist += &format!(" {name} {number}");
    }
    Ok((unreliable, rellist + " * 1"))
}

#[allow(clippy::too_many_lines)]
fn fit(
    session: &mut StataSession,
    typed: &str,
    main: &str,
    reliab: &str,
) -> Result<EstimationResult, SessionError> {
    let spec = ModelDataSpec {
        eq_is_depvar: false,
        include_constant: true,
        extra_numeric: &[],
        extra_any: &[],
        allowed_weights: &[WeightKind::Analytic, WeightKind::Frequency],
        deferred_weights: &[],
        has_depvar: true,
    };
    // Black-box Stata 19.5: a string variable leaves no observations.
    let mut md = build_model_data(session, main, &spec).map_err(|e| match e.rc() {
        109 => error(2000, "no observations"),
        _ => e,
    })?;
    let regressors = md.parsed_rhs.referenced_variables();
    if is_ts_column_name(&md.depvar) || regressors.iter().any(|name| is_ts_column_name(name)) {
        return Err(error(101, "time-series operators not allowed"));
    }
    // Black-box Stata 19.5: the errors from here on leave an empty `r()`.
    session.r_returns_mut().clear();
    let rows: Vec<usize> = (0..md.sample.n_kept()).collect();
    let n = rows.len();
    let active = md.expanded.spec.active_col_indices().len();
    let cols = screen_collinear(&mut md.expanded, &rows, &md.w, false);
    let twice = md.expanded.spec.columns.iter().any(|column| {
        column.is_duplicate && matches!(column.components[..], [FittedComponent::Continuous { .. }])
    });
    if twice || cols.len() < active {
        return Err(error(2001, "insufficient observations"));
    }

    let terms = &md.parsed_rhs.terms;
    let stripes = md.expanded.spec.stripes();
    let column = |name: &str| {
        let mut interactions = terms.iter().filter(|term| term.atoms.len() > 1);
        if interactions.any(|term| term.atoms.iter().any(|atom| atom.var_name() == name)) {
            return Err(error(198, format!("{name} is part of an interaction")));
        }
        let is_name = |stripe: &str| stripe.strip_prefix("o.").unwrap_or(stripe) == name;
        let column = stripes.iter().position(|stripe| is_name(&stripe.1));
        column.ok_or_else(|| error(111, format!("{name} not in the model")))
    };
    let (unreliable, rellist) = parse_reliab(session.dataset(), reliab, column)?;
    if terms.is_empty() {
        session.clear_estimation();
        return Err(error(302, "last test not found"));
    }

    let is_analytic = matches!(&md.weight, Some(w) if w.kind == WeightKind::Analytic);
    let mut w = md.w.clone();
    if is_analytic {
        let scale = n as f64 / w.iter().sum::<f64>();
        w.iter_mut().for_each(|w| *w *= scale);
    }
    let total: f64 = w.iter().sum();

    // Deviations from the means; the constant is put back below. A model may have no slopes
    // (`k == 0`) when all its terms are base levels or omitted.
    let slopes = &cols[..cols.len() - 1];
    let (k, p) = (slopes.len(), cols.len());
    let mut x = gather_x(&md.expanded, &rows, slopes);
    let mut y = md.y.clone();
    let centre = |values: &mut [f64], first: usize, step: usize| {
        let cells = values.iter().skip(first).step_by(step);
        let mean = cells.zip(&w).map(|(v, w)| v * w).sum::<f64>() / total;
        let cells = values.iter_mut().skip(first).step_by(step);
        cells.for_each(|v| *v -= mean);
        mean
    };
    let means: Vec<f64> = (0..k).map(|j| centre(&mut x, j, k)).collect();
    let y_mean = centre(&mut y, 0, 1);
    let mut a = cross(&x, &x, &w, n, k, k);
    let share = |c: &usize| unreliable.get(c).copied().unwrap_or(0.0);
    let share: Vec<f64> = slopes.iter().map(share).collect();
    let noise: Vec<f64> = (0..k).map(|j| share[j] * a[j * k + j]).collect();
    for j in 0..k {
        a[j * k + j] -= noise[j];
    }
    let refused = || error(399, "reliabilities are too small for this model");
    if cholesky(&a, k).is_none() {
        return Err(refused());
    }
    let a_inv = invert_sym(&a, k).ok_or_else(refused)?;
    let mut b = mat_vec(&a_inv, &cross(&x, &y, &w, n, k, 1), k);
    let fitted = |i: usize| (0..k).map(|j| x[i * k + j] * b[j]).sum::<f64>();
    let resid: Vec<f64> = (0..n).map(|i| y[i] - fitted(i)).collect();
    let sum_sq = |v: &[f64]| v.iter().zip(&w).map(|(v, w)| w * v * v).sum::<f64>();
    let tss = sum_sq(&y);
    let rss = sum_sq(&resid) - (0..k).map(|j| noise[j] * b[j] * b[j]).sum::<f64>();
    let constant = md.y.iter().all(|&y| y == md.y[0]);
    let df_r = if is_analytic { n as f64 } else { total } - p as f64;
    if constant || rss <= EXACT_FIT * tss || df_r <= 0.0 {
        return Err(refused());
    }

    // The contribution `A^-1 psi` of every row, with the constant last.
    let psi = (0..n * k).map(|at| {
        let j = at % k;
        x[at] * resid[at / k] + share[j] * x[at] * x[at] * b[j]
    });
    let psi = matmul(&psi.collect::<Vec<_>>(), &a_inv, n, k, k);
    let shift = |row: &[f64]| (0..k).map(|j| row[j] * means[j]).sum::<f64>();
    let mut parts = Vec::with_capacity(n * p);
    for (i, e) in resid.iter().enumerate() {
        let row = &psi[i * k..(i + 1) * k];
        parts.extend_from_slice(row);
        parts.push(e / total - shift(row));
    }
    if is_analytic {
        w.iter_mut().for_each(|w| *w *= *w);
    }
    let v = cross(&parts, &parts, &w, n, p, p);
    b.push(y_mean - shift(&b));

    let (chi2, df_m) = wald_invsym(&b, &v, p, &(0..k).collect::<Vec<_>>());
    let mut scalars = BTreeMap::new();
    put(&mut scalars, "N", df_r + p as f64);
    put(&mut scalars, "df_m", df_m as f64);
    put(&mut scalars, "df_r", df_r);
    put(&mut scalars, "F", chi2 / df_m as f64);
    put(&mut scalars, "r2", 1.0 - rss / tss);
    put(&mut scalars, "rmse", (rss / df_r).sqrt());
    put(&mut scalars, "rank", sym_invsym_pivoted(&v, p).1 as f64);
    let mut macros = BTreeMap::new();
    let pairs = [
        ("cmd", "eivreg"),
        ("predict", "eivreg_p"),
        ("marginsok", "default XB"),
        ("properties", "b V"),
        ("_r_z_abs__CL", "|t|"),
        ("_r_z__CL", "t"),
        ("rellist", &rellist),
        ("depvar", &md.depvar),
        ("cmdline", &format!("eivreg {}", typed.trim())),
    ];
    put_macros(&mut macros, &pairs);
    put_weight_macros(&mut macros, md.weight.as_ref());
    let (b, v) = embed(&b, &v, &cols, stripes.len());
    Ok(EstimationResult {
        cmd: "eivreg".to_string(),
        depvar: md.depvar,
        title: "Errors-in-variables regression".to_string(),
        stripes,
        b,
        v,
        scalars,
        macros,
        extra_matrices: BTreeMap::new(),
        esample: md.sample.kept_mask(),
        design: md.expanded.spec,
        absorbed_fe: Vec::new(),
        absorbed_constant_shift: 0.0,
        prediction_link: PredictionLink::Linear,
        use_t_dist: true,
        areg_sample_signature: None,
        ml_model: None,
        anova_state: None,
    })
}

/// What the display of the coefficient table leaves in `r()`.
pub(crate) fn post_table(session: &mut StataSession, level: f64) {
    let fit = session.active_estimation();
    let table = fit.map(|fit| fit.coefficient_table(level));
    let etable = session.displayed_etable().cloned();
    let r = session.r_returns_mut();
    r.clear();
    if let Some(table) = table {
        r.set_matrix("table", table);
    }
    r.set_scalar("level", StataScalar::from_f64(level));
    r.set_scalar("k_eform", StataScalar::from_f64(1.0));
    session.set_displayed_etable(etable);
}
