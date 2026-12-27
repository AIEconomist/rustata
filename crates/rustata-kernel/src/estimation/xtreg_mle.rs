//! Clean-room native Rust random-effects Gaussian panel maximum likelihood (`xtreg, mle`).
//!
//! Fits the random-effects linear panel model
//! `y_{it} = x_{it}' beta + u_i + e_{it}`, `u_i ~ N(0, sigma_u^2)`, `e_{it} ~ N(0, sigma_e^2)`
//! by Newton–Raphson in `(beta, sigma_u, sigma_e)` with closed-form analytical scores and
//! information matrix (`OIM`), plus the panel/cluster-robust sandwich VCE.

use std::collections::{BTreeMap, HashMap};
use std::f64::consts::PI;

use crate::dataset::{StataNum, StataValue};
use crate::estimation::factor::{FittedComponent, expand_design_matrix};
use crate::estimation::fixreg_bridge::extract_numeric_cow;
use crate::estimation::gram::{
    screen_collinear_sequential, stream_centered_gram, stream_uncentered_gram,
};
use crate::estimation::heavy_math::DesignScale;
use crate::estimation::ml_common::{
    chi2_tail, embed, gather_x, put, put_macros, put_weight_macros, screen_collinear,
    sym_invsym_pivoted, wald_invsym,
};
use crate::estimation::result::{DisplayOptions, EstimationResult, PredictionLink};
use crate::estimation::sample::{SampleRoleSpec, WeightSpec};
use crate::estimation::xtreg::{
    COLLINEAR_TOL, XtVarlist, XtVce, float_matrix, largest_norm_basis, panel_effects, panel_sample,
    parse_xt_varlist,
};
use crate::session::{SessionError, StataSession};

struct PanelGroup {
    key_val: f64,
    rows: Vec<usize>,
    weight: f64,
    t_f: f64,
    /// Whether `e(N_g)`, `e(g_*)` and the panel counts of the starting values include this panel.
    counted: bool,
}

/// The fitted `(beta, sigma_u, sigma_e)` and its panel scores, with the log likelihood and
/// `invsym(-H)`.
struct MleFit {
    b: Vec<f64>,
    sigma_u: f64,
    sigma_e: f64,
    ll: f64,
    bread: Vec<f64>,
    panel_scores: Vec<Vec<f64>>,
}

/// Solve symmetric linear system `A x = b` (`p x p`) via pivoted Gaussian elimination.
fn solve_sym_small(a: &[f64], b: &[f64], p: usize) -> Option<Vec<f64>> {
    if p == 0 {
        return Some(Vec::new());
    }
    let mut m = vec![0.0; p * (p + 1)];
    for i in 0..p {
        for j in 0..p {
            m[i * (p + 1) + j] = a[i * p + j];
        }
        m[i * (p + 1) + p] = b[i];
    }
    for col in 0..p {
        let mut piv = col;
        let mut best = m[col * (p + 1) + col].abs();
        for r in (col + 1)..p {
            let v = m[r * (p + 1) + col].abs();
            if v > best {
                best = v;
                piv = r;
            }
        }
        if !best.is_finite() || best <= 1e-30 {
            return None;
        }
        if piv != col {
            for k in col..=p {
                m.swap(col * (p + 1) + k, piv * (p + 1) + k);
            }
        }
        let d = m[col * (p + 1) + col];
        for r in (col + 1)..p {
            let factor = m[r * (p + 1) + col] / d;
            if factor == 0.0 {
                continue;
            }
            for k in (col + 1)..=p {
                m[r * (p + 1) + k] -= factor * m[col * (p + 1) + k];
            }
        }
    }
    let mut x = vec![0.0; p];
    for i in (0..p).rev() {
        let mut s = m[i * (p + 1) + p];
        for j in (i + 1)..p {
            s -= m[i * (p + 1) + j] * x[j];
        }
        let val = s / m[i * (p + 1) + i];
        if !val.is_finite() {
            return None;
        }
        x[i] = val;
    }
    Some(x)
}

/// Weighted least squares on a row-major design.
struct PooledOls {
    b: Vec<f64>,
    resid: Vec<f64>,
    rss: f64,
    /// `rss / (sum(w) - px)`, and zero when the truncated weight total leaves no degree of freedom.
    s2: f64,
}

fn pooled_ols(x: &[f64], y: &[f64], w: &[f64], px: usize) -> Option<PooledOls> {
    let mut xtx = vec![0.0; px * px];
    let mut xty = vec![0.0; px];
    for (i, xr) in x.chunks_exact(px).enumerate() {
        for j in 0..px {
            let wxj = w[i] * xr[j];
            xty[j] += wxj * y[i];
            for k in 0..px {
                xtx[j * px + k] += wxj * xr[k];
            }
        }
    }
    let b = solve_sym_small(&xtx, &xty, px)?;
    // The mean of a constant outcome is inexact, which would leave noise in place of an exact fit.
    if px == 1 && x.iter().all(|v| *v == x[0]) && y.iter().all(|v| *v == y[0]) {
        return Some(PooledOls {
            b: vec![y[0] / x[0]],
            resid: vec![0.0; y.len()],
            rss: 0.0,
            s2: 0.0,
        });
    }
    let resid: Vec<f64> = x
        .chunks_exact(px)
        .zip(y)
        .map(|(xr, yi)| yi - xr.iter().zip(&b).map(|(v, bj)| v * bj).sum::<f64>())
        .collect();
    let rss: f64 = resid.iter().zip(w).map(|(r, wi)| wi * r * r).sum();
    let total = total_weight(w);
    let s2 = if total.floor() > px as f64 {
        rss / (total - px as f64)
    } else {
        0.0
    };
    Some(PooledOls { b, resid, rss, s2 })
}

/// The weight total without accumulated rounding: iweights that add up to the number of
/// coefficients leave exactly zero residual degrees of freedom.
fn total_weight(w: &[f64]) -> f64 {
    let (sum, lost) = w.iter().fold((0.0_f64, 0.0), |(sum, lost), &x| {
        let next = sum + x;
        let error = if sum.abs() >= x.abs() {
            (sum - next) + x
        } else {
            (x - next) + sum
        };
        (next, lost + error)
    });
    sum + lost
}

/// Newton–Raphson fit in `(beta, sigma_u, sigma_e)` along Stata 19.5's own path (black-box
/// `iterate(#)` dumps of 220 synthetic panels, with intraclass correlations up to 0.999, agree to
/// rounding at every step).
///
/// It starts at pooled OLS with the moment estimates `sigma_e^2 = s^2 - sigma_u^2` and
/// `sigma_u^2 = max(0, (sum_i T_i rbar_i^2 - N_g s^2) / (N - N_g))`, whose sums ignore iweights. A
/// parameter that `invsym(-H)` drops, which happens whenever `-H` is not positive definite, gets a
/// zero step and a zero VCE row; so a start of `sigma_u = 0` stays there even when the likelihood
/// rises in `sigma_u`, and `sigma_e` can settle short of the maximum.
/// The pivot order depends on the units, so all of this works in the original coordinates. A step
/// that lowers the log likelihood is halved, and a sigma that crosses zero changes its sign. The
/// fit converges once every step is below `1e-4 (|theta| + 1e-3)`: the estimates still take that
/// last step, but `e(ll)` and `e(V)` follow it only when it gains more than `5e-6`.
fn fit_re_newton(
    x: &[f64],
    y: &[f64],
    panels: &[PanelGroup],
    ols: PooledOls,
    iterate: usize,
) -> Result<MleFit, SessionError> {
    let PooledOls { b, resid, s2, .. } = ols;
    let px = b.len();
    let between: f64 = panels
        .iter()
        .map(|g| g.rows.iter().map(|&r| resid[r]).sum::<f64>().powi(2) / g.t_f)
        .sum();
    let (n_f, g_f) = (panels.iter().filter(|g| g.counted))
        .fold((0.0, 0.0), |(n_f, g_f), g| (n_f + g.t_f, g_f + 1.0));
    let v_u = if n_f > g_f {
        ((between - g_f * s2) / (n_f - g_f)).max(0.0)
    } else {
        0.0
    };
    let mut theta = b;
    theta.extend([v_u.sqrt(), (s2 - v_u).max(0.0).sqrt()]);
    let eval = |t: &[f64]| -> MleFit {
        let (ll, neg_h, panel_scores) = eval_re_mle_info(x, y, panels, &t[..px], t[px], t[px + 1]);
        MleFit {
            b: t[..px].to_vec(),
            sigma_u: t[px],
            sigma_e: t[px + 1],
            ll,
            bread: sym_invsym_pivoted(&neg_h, px + 2).0,
            panel_scores,
        }
    };

    let mut cur = eval(&theta);
    let missing_ll = !cur.ll.is_finite();
    if missing_ll {
        cur.bread.fill(f64::NAN);
    }
    if missing_ll && iterate > 0 {
        // iweights can leave no residual degrees of freedom or start `sigma_e` at zero.
        return Err(SessionError::runtime(
            430,
            "convergence not achieved: the log likelihood is missing at the starting values",
        ));
    }
    for _ in 0..iterate {
        let score: Vec<f64> = (0..px + 2)
            .map(|j| cur.panel_scores.iter().map(|s| s[j]).sum())
            .collect();
        let mut step: Vec<f64> = cur
            .bread
            .chunks_exact(px + 2)
            .map(|row| row.iter().zip(&score).map(|(v, g)| v * g).sum())
            .collect();
        let mut halvings = 0;
        let (trial, mut next) = loop {
            let mut trial: Vec<f64> = theta.iter().zip(&step).map(|(t, d)| t + d).collect();
            trial[px..]
                .iter_mut()
                .for_each(|sigma| *sigma = sigma.abs());
            let next = eval(&trial);
            if next.ll >= cur.ll - 1e-11 * cur.ll.abs() || halvings == 100 {
                break (trial, next);
            }
            step.iter_mut().for_each(|d| *d *= 0.5);
            halvings += 1;
        };
        if !next.ll.is_finite() {
            break;
        }
        // The absolute part of the step test is met at once by outcomes scaled below 1e-5. Stata goes
        // on there while the likelihood still has something to gain.
        let gain: f64 = step.iter().zip(&score).map(|(d, g)| d * g).sum();
        let mut moves = step.iter().zip(&theta);
        if gain < 0.0125 && moves.all(|(d, t)| d.abs() < 1e-4 * (t.abs() + 1e-3)) {
            if next.ll - cur.ll <= 5e-6 {
                next.ll = cur.ll;
                next.bread = cur.bread;
            }
            return Ok(next);
        }
        theta = trial;
        cur = next;
    }
    Ok(cur)
}

/// Evaluate the exact log likelihood, negative observed Hessian (`(px + 2) x (px + 2)`) and panel
/// scores (`n_g x (px + 2)`) in `(b, sigma_u, sigma_e)`.
fn eval_re_mle_info(
    x: &[f64],
    y: &[f64],
    panels: &[PanelGroup],
    b: &[f64],
    sigma_u: f64,
    sigma_e: f64,
) -> (f64, Vec<f64>, Vec<Vec<f64>>) {
    let px = b.len();
    let p_tot = px + 2;
    let idx_u = px;
    let idx_e = px + 1;
    let v_u = sigma_u * sigma_u;
    let v_e = sigma_e * sigma_e;

    let mut ll = 0.0;
    let mut neg_h = vec![0.0; p_tot * p_tot];
    let mut panel_scores = Vec::with_capacity(panels.len());
    let mut xbar = vec![0.0; px];
    let mut xw_rw = vec![0.0; px];

    for g in panels {
        let t = g.t_f;
        let inv_t = 1.0 / t;
        let d_i = v_e + t * v_u;
        let wg = g.weight;

        xbar.fill(0.0);
        let mut rbar = 0.0_f64;
        for &row in &g.rows {
            let xrow = &x[row * px..(row + 1) * px];
            let mut xb = 0.0;
            for j in 0..px {
                xb += xrow[j] * b[j];
                xbar[j] += xrow[j];
            }
            rbar += y[row] - xb;
        }
        rbar *= inv_t;
        for v in &mut xbar {
            *v *= inv_t;
        }

        xw_rw.fill(0.0);
        let mut ssw = 0.0_f64;
        let inv_ve = 1.0 / v_e;
        for &row in &g.rows {
            let xrow = &x[row * px..(row + 1) * px];
            let mut xb = 0.0;
            for j in 0..px {
                xb += xrow[j] * b[j];
            }
            let rw = (y[row] - xb) - rbar;
            ssw += rw * rw;
            for j in 0..px {
                let xwj = xrow[j] - xbar[j];
                xw_rw[j] += xwj * rw;
                let w_inv_ve_xj = wg * inv_ve * xwj;
                for k in 0..=j {
                    neg_h[j * p_tot + k] += w_inv_ve_xj * (xrow[k] - xbar[k]);
                }
            }
        }

        // Between contribution to `-d^2 ell / d beta d beta'`.
        let coeff_b = wg * t / d_i;
        for j in 0..px {
            let cxj = coeff_b * xbar[j];
            for k in 0..=j {
                neg_h[j * p_tot + k] += cxj * xbar[k];
            }
        }

        // Exact panel scores in `(beta, sigma_u, sigma_e)` (unweighted by `wg`; `wg` applied below).
        let mut sc = vec![0.0; p_tot];
        for j in 0..px {
            sc[j] = xw_rw[j] * inv_ve + (t * rbar / d_i) * xbar[j];
        }
        let t_rbar2 = t * rbar * rbar;
        ll -= 0.5
            * wg
            * (ssw * inv_ve
                + t_rbar2 / d_i
                + d_i.ln()
                + (t - 1.0) * v_e.ln()
                + t * (2.0 * PI).ln());
        let g_u = 0.5 * (t / d_i) * (t_rbar2 / d_i - 1.0);
        let g_e = 0.5 * ((ssw * inv_ve - (t - 1.0)) * inv_ve + (t_rbar2 / d_i - 1.0) / d_i);
        sc[idx_u] = 2.0 * sigma_u * g_u;
        sc[idx_e] = 2.0 * sigma_e * g_e;

        // Cross-terms `-d^2 ell / d beta d sigma_u` and `-d^2 ell / d beta d sigma_e`.
        let c_bu = wg * 2.0 * sigma_u * t * t * rbar / (d_i * d_i);
        let c_be_w = wg * 2.0 * sigma_e * inv_ve * inv_ve;
        let c_be_b = wg * 2.0 * sigma_e * t * rbar / (d_i * d_i);
        for j in 0..px {
            let h_bu = c_bu * xbar[j];
            let h_be = c_be_w * xw_rw[j] + c_be_b * xbar[j];
            neg_h[idx_u * p_tot + j] += h_bu;
            neg_h[idx_e * p_tot + j] += h_be;
        }

        // Variance-component block `-(d^2 ell / d (s_u, s_e)^2)`.
        let h_uu_v = 0.5 * (t * t / (d_i * d_i)) * (1.0 - 2.0 * t_rbar2 / d_i);
        let h_ee_v = 0.5
            * (((t - 1.0) - 2.0 * ssw * inv_ve) * inv_ve * inv_ve
                + (1.0 - 2.0 * t_rbar2 / d_i) / (d_i * d_i));
        let h_ue_v = 0.5 * (t / (d_i * d_i)) * (1.0 - 2.0 * t_rbar2 / d_i);

        neg_h[idx_u * p_tot + idx_u] += -wg * (2.0 * g_u + 4.0 * v_u * h_uu_v);
        neg_h[idx_e * p_tot + idx_e] += -wg * (2.0 * g_e + 4.0 * v_e * h_ee_v);
        neg_h[idx_e * p_tot + idx_u] += -wg * (4.0 * sigma_u * sigma_e * h_ue_v);

        for s in &mut sc {
            *s *= wg;
        }
        panel_scores.push(sc);
    }

    for j in 0..p_tot {
        for k in 0..j {
            neg_h[k * p_tot + j] = neg_h[j * p_tot + k];
        }
    }
    (ll, neg_h, panel_scores)
}

/// Execute random-effects Gaussian panel ML (`xtreg depvar [indepvars] [if] [in] [iw], mle [...]`).
#[allow(clippy::too_many_lines, clippy::too_many_arguments)]
pub(crate) fn exec_xtreg_mle(
    session: &mut StataSession,
    rest: &str,
    varlist: &str,
    if_expr: Option<String>,
    in_range: Option<crate::commands::InRange>,
    weight: Option<WeightSpec>,
    panel: &str,
    vce: &XtVce,
    noconstant: bool,
    iterate: usize,
    level: f64,
    display: DisplayOptions,
) -> Result<(), SessionError> {
    if weight.is_some() && !matches!(vce, XtVce::Conventional) {
        return Err(SessionError::runtime(
            198,
            "vce(robust) and vce(cluster) not allowed with iweights",
        ));
    }
    let XtVarlist {
        depvar,
        rhs_raw,
        parsed_rhs,
        required_numeric_vars,
    } = parse_xt_varlist(session, varlist, panel)?;
    let mut role = SampleRoleSpec {
        if_expr,
        in_range,
        required_numeric_vars,
        weight: weight.clone(),
        ..SampleRoleSpec::default()
    };
    let sample = panel_sample(session, panel, &mut role, false)?;
    let n = sample.n_kept();
    if n < 2 {
        return Err(SessionError::runtime(2001, "insufficient observations"));
    }

    let kept_rows = sample.kept_rows();
    let ds = session.dataset();
    let y: Vec<f64> = extract_numeric_cow(ds, &depvar, kept_rows)?.into_owned();
    let panel_vals: Vec<f64> = extract_numeric_cow(ds, panel, kept_rows)?.into_owned();
    let obs_w: Vec<f64> = sample
        .weights()
        .map_or_else(|| vec![1.0; n], <[f64]>::to_vec);
    if obs_w.iter().any(|&w| !w.is_finite() || w <= 0.0) {
        return Err(SessionError::runtime(402, "negative or zero weights"));
    }

    // Group observations by panel and enforce constant `[iweight]` within panel (Stata 19.5 r(199)).
    let mut group_map: HashMap<u64, usize> = HashMap::new();
    let mut panels: Vec<PanelGroup> = Vec::new();
    let mut panel_of_obs = vec![0usize; n];
    for i in 0..n {
        let pv = panel_vals[i];
        let bits = if pv == 0.0 {
            0.0_f64.to_bits()
        } else {
            pv.to_bits()
        };
        let gi = match group_map.get(&bits) {
            Some(&idx) => idx,
            None => {
                let idx = panels.len();
                group_map.insert(bits, idx);
                panels.push(PanelGroup {
                    key_val: pv,
                    rows: Vec::new(),
                    weight: obs_w[i],
                    t_f: 0.0,
                    counted: true,
                });
                idx
            }
        };
        if weight.is_some() {
            let pw = panels[gi].weight;
            if (obs_w[i] - pw).abs() > 1e-9 * pw.abs().max(1.0) {
                return Err(SessionError::runtime(
                    199,
                    format!("weight must be constant within {panel}"),
                ));
            }
        }
        panels[gi].rows.push(i);
        panel_of_obs[i] = gi;
    }
    for g in &mut panels {
        g.t_f = g.rows.len() as f64;
    }
    let n_g = panels.len();
    // Black-box Stata 19.5 counts panels in data sorted by sample status, then panel: when the last
    // panel among the excluded rows is also the first panel of the sample, the two run together and
    // that panel is missing from `e(N_g)` and `e(g_*)`. The fit still uses it, but the panel
    // and observation counts of its starting values leave it out too. That holds for a sample of a
    // single panel as well, which then reports no panel at all.
    let first_panel = panels
        .iter()
        .map(|g| g.key_val)
        .fold(f64::INFINITY, f64::min);
    let mut in_sample = kept_rows.iter().peekable();
    let last_excluded = (0..ds.n_obs())
        .filter(|row| in_sample.next_if_eq(&row).is_none())
        .map(
            |row| match ds.variable(panel).and_then(|v| v.data().get(row)) {
                Some(StataValue::Numeric(StataNum::Finite(v))) => v,
                _ => f64::INFINITY,
            },
        )
        .fold(f64::NEG_INFINITY, f64::max);
    for g in &mut panels {
        g.counted = g.key_val != first_panel || last_excluded != first_panel;
    }
    let sizes: Vec<f64> = (panels.iter().filter(|g| g.counted))
        .map(|g| g.rows.len() as f64)
        .collect();
    let g_min = sizes.iter().copied().fold(f64::NAN, f64::min);
    let g_max = sizes.iter().copied().fold(f64::NAN, f64::max);
    let g_avg = sizes.iter().sum::<f64>() / sizes.len() as f64;

    // Expand equation-1 design matrix (`depvar:` equation prefix matching Stata `xtreg, mle`).
    let include_constant = !noconstant;
    let mut x_exp = expand_design_matrix(ds, &sample, &parsed_rhs, &depvar, include_constant)?;
    let all_rows: Vec<usize> = (0..n).collect();
    // Two unweighted checks sweep the raw cross products in order. The first drops collinear
    // regressors; the second puts the outcome behind `_cons` and lets nothing drop out, not even a
    // regressor that only the outcome makes collinear.
    let mut kept_x = screen_collinear(&mut x_exp, &all_rows, &vec![1.0; n], false);
    let slopes = |kept: &[usize]| kept.len() - usize::from(include_constant);
    let (threads, cancel) = (session.processors(), session.cancel_token().clone());
    if !rhs_raw.is_empty() {
        let cols: Vec<&[f64]> = std::iter::once(y.as_slice())
            .chain(
                kept_x[..slopes(&kept_x)]
                    .iter()
                    .map(|&c| x_exp.full_columns[c].as_slice()),
            )
            .collect();
        let screen = screen_collinear_sequential(
            &cols,
            n,
            None,
            None,
            include_constant,
            false,
            COLLINEAR_TOL,
            threads,
            &cancel,
        )?;
        if screen.kept_slots.len() < cols.len() {
            return Err(SessionError::runtime(
                459,
                "the outcome and the independent variables are collinear",
            ));
        }
    }
    // Every expanded column counts here: base levels, empty cells and omitted terms too.
    if n < x_exp.spec.n_cols() {
        return Err(SessionError::runtime(2000, "no observations"));
    }
    // The pooled regression then takes the largest remaining (weighted) norm first.
    let typed = kept_x[..slopes(&kept_x)].to_vec();
    let cols: Vec<&[f64]> = typed
        .iter()
        .map(|&c| x_exp.full_columns[c].as_slice())
        .collect();
    let w_opt = weight.is_some().then_some(obs_w.as_slice());
    let gram = if include_constant {
        stream_centered_gram(&cols, None, w_opt, threads, &cancel)?.gram
    } else {
        stream_uncentered_gram(&cols, None, w_opt, threads, &cancel)?.gram
    };
    let basis = largest_norm_basis(gram, cols.len());
    for (slot, &c) in typed.iter().enumerate() {
        if !basis.contains(&slot) {
            x_exp.spec.mark_collinear_omitted(c);
            kept_x.retain(|&k| k != c);
        }
    }
    let px = kept_x.len();
    if px == 0 {
        let rc = if rhs_raw.is_empty() { 503 } else { 2000 };
        return Err(SessionError::runtime(rc, "no estimable parameters"));
    }
    let x_orig = gather_x(&x_exp, &all_rows, &kept_x);
    let has_const = include_constant
        && kept_x.last().is_some_and(|&idx| {
            matches!(
                x_exp.spec.columns[idx].components.as_slice(),
                [FittedComponent::Constant]
            )
        });
    // Slopes that were typed and then all dropped still get the likelihood-ratio test.
    let const_only = has_const && px == 1 && rhs_raw.is_empty();

    // Pooled OLS, solved in standardized columns.
    let (x_scale, x_std) = DesignScale::fit(&x_orig, &obs_w, n, px, has_const);
    let no_baseline = || SessionError::runtime(430, "xtreg, mle: failed to evaluate OLS baseline");
    let mut ols = pooled_ols(&x_std, &y, &obs_w, px).ok_or_else(no_baseline)?;
    ols.b = x_scale.beta_to_orig(&ols.b);
    let rss = ols.rss;
    let fit = fit_re_newton(&x_orig, &y, &panels, ols, iterate)?;

    // Its log likelihood (`e(ll_c)` under `vce(oim)`) truncates a fractional total of iweights.
    let n_ols = total_weight(&obs_w).floor();
    let ll_c_ols = -0.5 * n_ols * (1.0 + (2.0 * PI).ln() + (rss / n_ols).ln());

    // The constant-only model behind `e(ll_0)`: when it cannot be fitted, the command fails too.
    let ll_0_opt = if has_const && !const_only {
        let ones = vec![1.0; n];
        let ols = pooled_ols(&ones, &y, &obs_w, 1).ok_or_else(no_baseline)?;
        Some(fit_re_newton(&ones, &y, &panels, ols, iterate)?.ll)
    } else {
        None
    };

    // Observed information & panel/cluster sandwich VCE.
    let p_tot = px + 2;
    let bread = &fit.bread;

    let is_robust_vce = matches!(vce, XtVce::Cluster { .. });
    let (v_act, n_clust_opt, clust_var_opt) = match vce {
        XtVce::Conventional => (bread.clone(), None, None),
        XtVce::Cluster { var, .. } => {
            // Map each panel to its cluster key; for `vce(robust)` (`var == panel`), each panel
            // is its own cluster. For super-cluster `vce(cluster cl)`, verify panels are nested
            // within clusters (`r(498)` if a panel spans multiple clusters). Black-box Stata 19.5:
            // a missing cluster value keeps its panel in the likelihood but counts as no cluster
            // and contributes no score (a panel mixing missing and nonmissing values is r(498)).
            let mut panel_cluster: Vec<usize> = vec![0; n_g];
            let n_clust = if var == panel {
                for (gi, slot) in panel_cluster.iter_mut().enumerate() {
                    *slot = gi;
                }
                n_g
            } else {
                let cvar = ds.variable(var).ok_or_else(|| {
                    SessionError::runtime(111, format!("variable {var} not found"))
                })?;
                let mut cl_map: HashMap<String, usize> = HashMap::new();
                let mut panel_cl_seen: Vec<Option<usize>> = vec![None; n_g];
                for (obs_i, &raw_row) in kept_rows.iter().enumerate() {
                    let key = match cvar.data().get(raw_row) {
                        Some(StataValue::Numeric(StataNum::Finite(v))) => {
                            let bits = if v == 0.0 {
                                0.0_f64.to_bits()
                            } else {
                                v.to_bits()
                            };
                            format!("n:{bits}")
                        }
                        Some(StataValue::Str(s)) => format!("s:{s}"),
                        _ => "s:".to_string(),
                    };
                    let next_id = cl_map.len();
                    let cid = if key == "s:" {
                        usize::MAX
                    } else {
                        *cl_map.entry(key).or_insert(next_id)
                    };
                    let gi = panel_of_obs[obs_i];
                    if let Some(prev) = panel_cl_seen[gi] {
                        if prev != cid {
                            return Err(SessionError::runtime(
                                498,
                                format!("panels are not nested within clusters ({var})"),
                            ));
                        }
                    } else {
                        panel_cl_seen[gi] = Some(cid);
                        panel_cluster[gi] = cid;
                    }
                }
                if cl_map.is_empty() {
                    return Err(SessionError::runtime(2000, "no observations"));
                }
                cl_map.len()
            };
            if !fit.ll.is_finite() {
                return Err(SessionError::runtime(504, "matrix has missing values"));
            }
            let mut cl_scores = vec![vec![0.0; p_tot]; n_clust];
            for (gi, sc) in fit.panel_scores.iter().enumerate() {
                if let Some(dst) = cl_scores.get_mut(panel_cluster[gi]) {
                    for j in 0..p_tot {
                        dst[j] += sc[j];
                    }
                }
            }
            // A single cluster carries no between-cluster information: `e(V)` is zero.
            let scale = if n_clust > 1 {
                n_clust as f64 / (n_clust - 1) as f64
            } else {
                0.0
            };
            let mut meat = vec![0.0; p_tot * p_tot];
            for s in &cl_scores {
                for a in 0..p_tot {
                    let sa = scale * s[a];
                    for b in 0..=a {
                        meat[a * p_tot + b] += sa * s[b];
                    }
                }
            }
            for a in 0..p_tot {
                for b in 0..a {
                    meat[b * p_tot + a] = meat[a * p_tot + b];
                }
            }
            // Sandwich `bread * meat * bread`.
            let mut bm = vec![0.0; p_tot * p_tot];
            for r in 0..p_tot {
                for c in 0..p_tot {
                    let mut acc = 0.0;
                    for k in 0..p_tot {
                        acc += bread[r * p_tot + k] * meat[k * p_tot + c];
                    }
                    bm[r * p_tot + c] = acc;
                }
            }
            let mut v_rob = vec![0.0; p_tot * p_tot];
            for r in 0..p_tot {
                for c in 0..=r {
                    let mut acc = 0.0;
                    for k in 0..p_tot {
                        acc += bm[r * p_tot + k] * bread[k * p_tot + c];
                    }
                    v_rob[r * p_tot + c] = acc;
                    v_rob[c * p_tot + r] = acc;
                }
            }
            (v_rob, Some(n_clust), Some(var.clone()))
        }
    };

    // `iterate(0)` can post missing starting values; their parameters all count.
    let v_missing = v_act[0].is_nan();
    let rank_act = if v_missing {
        p_tot
    } else {
        sym_invsym_pivoted(&v_act, p_tot).1
    };

    let kx = x_exp.spec.n_cols();
    let k_total = kx + 2;
    let mut b_act = Vec::with_capacity(p_tot);
    b_act.extend_from_slice(&fit.b);
    b_act.push(fit.sigma_u);
    b_act.push(fit.sigma_e);
    let mut kept_all = kept_x.clone();
    kept_all.push(kx);
    kept_all.push(kx + 1);
    let (b_full, v_full) = embed(&b_act, &v_act, &kept_all, k_total);
    let v_modelbased = is_robust_vce.then(|| embed(&b_act, bread, &kept_all, k_total).1);

    let design = x_exp.spec;
    let mut stripes: Vec<(String, String)> =
        design.columns.iter().map(|c| c.stripe.clone()).collect();
    // Stata's omitted-term rule: a zero estimate with a zero model-based VCE row is `o._cons`.
    let su_omitted = fit.sigma_u == 0.0 && bread[px * p_tot + px] == 0.0;
    let su_name = if su_omitted { "o._cons" } else { "_cons" };
    stripes.push(("sigma_u".to_string(), su_name.to_string()));
    stripes.push(("sigma_e".to_string(), "_cons".to_string()));

    let non_cons: Vec<usize> = kept_x
        .iter()
        .copied()
        .filter(|&c| {
            !matches!(
                design.columns[c].components.as_slice(),
                [FittedComponent::Constant]
            )
        })
        .collect();

    // Model test (`chi2`, `df_m`, `chi2type`) and panel-RE test (`chi2_c`, `chi2_ct`, `p`).
    // Black-box Stata 19.5: `e(p)` on `xtreg, mle` is `chi2tail(1, e(chi2_c))` (for both OIM LR
    // test and robust/cluster Wald test on `sigma_u`, returning `1.0` when `chi2_c == 0`).
    let (chi2, df_m, chi2type) = if const_only {
        (0.0, 0.0, "Wald")
    } else if !is_robust_vce && (v_missing || ll_0_opt.is_some()) {
        let df = if v_missing {
            non_cons.len()
        } else {
            wald_invsym(&b_full, &v_full, k_total, &non_cons).1
        };
        ll_0_opt.map_or((f64::NAN, df as f64, "Wald"), |ll_0| {
            (2.0 * (fit.ll - ll_0), df as f64, "LR")
        })
    } else {
        let (w_stat, w_df) = wald_invsym(&b_full, &v_full, k_total, &non_cons);
        // Fewer clusters than slopes leave the joint test undefined, and so does any omitted or
        // base-level column under `noconstant` with the conventional VCE.
        let omitted = design.columns.len() > kept_x.len();
        let w_stat = if w_df < non_cons.len() || (!is_robust_vce && omitted) {
            f64::NAN
        } else {
            w_stat
        };
        (w_stat, w_df as f64, "Wald")
    };

    let (chi2_c, chi2_ct, ll_c_post) = if is_robust_vce {
        let var_su = v_full[kx * k_total + kx];
        let wc = if var_su.is_finite() && var_su > 0.0 && fit.sigma_u > 0.0 {
            (fit.sigma_u * fit.sigma_u) / var_su
        } else {
            f64::NAN
        };
        (wc, "Wald", None)
    } else {
        let lrc = if fit.sigma_u < 1e-5 {
            0.0
        } else {
            // Stata posts the absolute value when the pooled fit is better (`iterate(0)`, or
            // iweights with a fractional total).
            (2.0 * (fit.ll - ll_c_ols)).abs()
        };
        (lrc, "LR", Some(ll_c_ols))
    };
    let p_val = if chi2_c <= 0.0 {
        1.0
    } else {
        chi2_tail(1.0, chi2_c)
    };
    let v_u = fit.sigma_u * fit.sigma_u;
    let v_e = fit.sigma_e * fit.sigma_e;
    let rho = v_u / (v_u + v_e);
    let r2_p = ll_0_opt.map_or(f64::NAN, |l0| 1.0 - fit.ll / l0);

    // `predict` takes the panel mean residual for the effect, without shrinkage.
    let (mut panel_ids, mut u_effects) = (Vec::new(), Vec::new());
    for g in &panels {
        let resid = |&row: &usize| {
            let xr = &x_orig[row * px..(row + 1) * px];
            y[row] - xr.iter().zip(&fit.b).map(|(x, b)| x * b).sum::<f64>()
        };
        panel_ids.push(g.key_val);
        u_effects.push(g.rows.iter().map(resid).sum::<f64>() / g.t_f);
    }
    let absorbed_fe = vec![panel_effects(panel, &panel_ids, &u_effects)];

    let mut scalars = BTreeMap::new();
    put(&mut scalars, "N", n as f64);
    put(&mut scalars, "N_g", sizes.len() as f64);
    put(&mut scalars, "g_min", g_min);
    put(&mut scalars, "g_avg", g_avg);
    put(&mut scalars, "g_max", g_max);
    put(&mut scalars, "ll", fit.ll);
    // `iterate(0)` can leave either log likelihood missing.
    if let Some(l0) = ll_0_opt.filter(|l0| l0.is_finite()) {
        put(&mut scalars, "ll_0", l0);
    }
    if let Some(lc) = ll_c_post {
        put(&mut scalars, "ll_c", lc);
    }
    put(&mut scalars, "r2_p", r2_p);
    put(&mut scalars, "df_m", df_m);
    if !(const_only && is_robust_vce || chi2type == "LR" && chi2.is_nan()) {
        put(&mut scalars, "chi2", chi2);
    }
    put(&mut scalars, "chi2_c", chi2_c);
    put(&mut scalars, "p", p_val);
    put(&mut scalars, "sigma_u", fit.sigma_u);
    put(&mut scalars, "sigma_e", fit.sigma_e);
    put(&mut scalars, "rho", rho);
    put(&mut scalars, "rank", rank_act as f64);
    put(&mut scalars, "k_eq", 3.0);
    put(&mut scalars, "k_eq_skip", 2.0);
    if let Some(nc) = n_clust_opt {
        put(&mut scalars, "N_clust", nc as f64);
    }

    let vce_name = match vce {
        XtVce::Conventional => "oim",
        XtVce::Cluster {
            robust_kw: true, ..
        } => "robust",
        XtVce::Cluster {
            robust_kw: false, ..
        } => "cluster",
    };
    let mut macros = BTreeMap::new();
    put_macros(
        &mut macros,
        &[
            ("cmd", "xtreg"),
            ("cmdline", &format!("xtreg {}", rest.trim())),
            ("depvar", &depvar),
            ("ivar", panel),
            ("model", "ml"),
            ("title", "Random-effects ML regression"),
            ("distrib", "Gaussian"),
            ("crittype", "log likelihood"),
            ("chi2type", chi2type),
            ("chi2_ct", chi2_ct),
            ("vce", vce_name),
            ("predict", "xtrefe_p"),
            ("estat_cmd", "xtreg_estat"),
            ("marginsprop", "nolinearize"),
            ("marginsnotok", "E U UE SCore STDP XBU"),
            ("_coef_table_props", "pushtitle"),
            ("diparm1", "sigma_u, ci(log) noprob"),
            ("diparm2", "sigma_e, ci(log) noprob"),
            (
                "diparm3",
                "sigma_u sigma_e, label(rho) func(@1^2/(@1^2+@2^2)) \
                 der( 2*@1*(@2/(@1^2+@2^2))^2 -2*@2*(@1/(@1^2+@2^2))^2 ) ci(probit)",
            ),
            ("properties", "b V"),
        ],
    );
    if is_robust_vce {
        macros.insert("vcetype".to_string(), "Robust".to_string());
    }
    if let Some(cv) = clust_var_opt {
        macros.insert("clustvar".to_string(), cv);
    }
    put_weight_macros(&mut macros, weight.as_ref());

    let mut extra_matrices = BTreeMap::new();
    if let Some(v_mb) = v_modelbased {
        extra_matrices.insert(
            "V_modelbased".to_string(),
            float_matrix(stripes.clone(), stripes.clone(), &v_mb),
        );
    }

    let result = EstimationResult {
        cmd: "xtreg".to_string(),
        depvar,
        title: "Random-effects ML regression".to_string(),
        stripes,
        b: b_full,
        v: v_full,
        scalars,
        macros,
        extra_matrices,
        esample: sample.kept_mask(),
        design,
        absorbed_fe,
        absorbed_constant_shift: 0.0,
        prediction_link: PredictionLink::Linear,
        use_t_dist: false,
        areg_sample_signature: None,
        ml_model: None,
        anova_state: None,
    };
    result.publish_owned_with_display(session, level, display)
}
