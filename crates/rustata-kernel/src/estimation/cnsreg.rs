//! `cnsreg`: linear regression with linear constraints, checked black-box against StataNow/SE 19.5.
//!
//! `cnsreg depvar indepvars [if] [in] [weight], constraints(list) [noconstant vce(...) level(#)]`.
//! With `A = T (T'X'WX T)^-1 T'` over the directions `T` that the constraints leave free (`q` of
//! them), `b` minimizes the squared residuals and
//! - `V = s^2 A` with `s^2 = e'We / (N - q)`. `aweight`s are scaled to a sum of `N`, others are not;
//! - robust: `N / (N - q) A (sum of w^2 e^2 x x') A`, and `e(V_modelbased)` is `A`.
//!
//! The F test is that of all slopes. Without a robust variance there is none if a constraint with a
//! slope has a constant (`x1 = .5`, `x1 = x2 + 1`), whatever the constraints say together.

use std::collections::BTreeMap;

use crate::commands::split_options;
use crate::dataset::StataNum;
use crate::dataset::ts_ops::with_ts_columns;
use crate::estimation::count_censored::try_replay_cmd;
use crate::estimation::eivreg::{TABLE_OPTIONS, post_table};
use crate::estimation::ml_common::{
    ModelDataSpec, VceSpec, abbrev, build_model_data, cluster_groups, cross, embed, f_tail,
    gather_x, mat_vec, parse_vce, put, put_macros, put_weight_macros, sandwich, screen_collinear,
    sym_invsym_pivoted,
};
use crate::estimation::ml_constraints::{Restricted, is_constraints};
use crate::estimation::result::{
    DisplayOptions, EstimationResult, PredictionLink, parse_level_option,
};
use crate::estimation::sample::{WeightKind, WeightSpec};
use crate::runtime::ado_loader::{OptionToken, split_option_tokens};
use crate::runtime::ado_spine::confidence_level;
use crate::runtime::expr::{eval_expr, parse_expr};
use crate::session::{MatrixCell, SessionError, StataMatrix, StataSession};

/// A sum of squared residuals below this share of the total is rounding error of an exact fit.
const EXACT_FIT: f64 = 1e-14;

fn error(rc: i32, text: impl Into<String>) -> SessionError {
    SessionError::runtime(rc, text.into())
}

#[derive(Default)]
struct Options {
    constraints: Option<String>,
    noconstant: bool,
    vce: Option<VceSpec>,
    has_vce: bool,
    level: Option<f64>,
}

/// Execute `cnsreg`.
pub fn exec_cnsreg(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    crate::estimation::fixreg_bridge::with_interrupt_rollback(session, |session| {
        let (main, options) = split_options(rest);
        let options = parse_options(options)?;
        let level = options.level.unwrap_or_else(|| confidence_level(session));
        if main.trim().is_empty() {
            if options.constraints.is_some() || options.noconstant || options.has_vce {
                return Err(error(
                    198,
                    "cnsreg shows its last results without new options",
                ));
            }
            try_replay_cmd(session, "cnsreg", main, level, DisplayOptions::default())?;
        } else {
            let result =
                with_ts_columns(session, true, |session| fit(session, rest, main, options))?;
            result.publish_to_session_at_level(session, level)?;
        }
        post_table(session, level);
        Ok(())
    })
}

fn parse_options(text: &str) -> Result<Options, SessionError> {
    let mut options = Options::default();
    let (mut is_robust, mut cluster) = (false, None);
    let invalid = || error(198, "vce() invalid");
    for OptionToken { name, arg, .. } in split_option_tokens(text) {
        let arg = arg.as_deref().map(str::trim);
        let is_list = arg.is_some() && abbrev(&name, "constraints", 1);
        let name = if is_list { "constraints" } else { &name[..] };
        if is_constraints(name, arg, &mut options.constraints)? {
            continue;
        }
        let is_twice = match arg {
            None if abbrev(name, "noconstant", 6) => {
                options.noconstant = true;
                false
            }
            Some(_) if abbrev(name, "level", 1) => {
                options.level = Some(parse_level_option(arg)?);
                false
            }
            None if abbrev(name, "robust", 1) => std::mem::replace(&mut is_robust, true),
            Some(var) if abbrev(name, "cluster", 2) => {
                cluster.replace(VceSpec::Cluster(var.to_string())).is_some()
            }
            Some(kind) if name == "vce" => {
                let vce = match kind.to_ascii_lowercase().as_str() {
                    "ols" => VceSpec::Unadjusted,
                    _ => Some(parse_vce(kind)?)
                        .filter(|vce| matches!(vce, VceSpec::Robust | VceSpec::Cluster(_)))
                        .ok_or_else(invalid)?,
                };
                options.vce.replace(vce).is_some()
            }
            _ if matches!(name, "collinear" | "mse1" | "eform") => {
                return Err(SessionError::not_implemented(format!("cnsreg, {name}")));
            }
            _ if TABLE_OPTIONS.split(' ').any(|own| own == name) => false,
            _ => return Err(SessionError::option_not_allowed(name)),
        };
        if is_twice {
            return Err(invalid());
        }
    }
    // Black-box Stata 19.5: `robust cluster(g)` is `cluster(g)`, and `cluster()` is nothing. Beside
    // `vce()` only `cluster(g)` can stand, with the same variable.
    options.has_vce = is_robust || cluster.is_some() || options.vce.is_some();
    let cluster = cluster.filter(|cluster| *cluster != VceSpec::Cluster(String::new()));
    let is_wrong = is_robust || cluster.is_some() && cluster != options.vce;
    if options.vce.is_some() && is_wrong {
        return Err(invalid());
    }
    let robust = is_robust.then_some(VceSpec::Robust);
    options.vce = options.vce.or(cluster).or(robust);
    Ok(options)
}

/// The sum of the logarithms of the scaled `aweight`s. Black-box Stata 19.5: it is that of all rows
/// in the data, also of those outside `if`, `in` or the sample.
fn log_weights(session: &StataSession, weight: &str) -> Result<f64, SessionError> {
    let weight = parse_expr(weight)?;
    let mut weights = Vec::new();
    for row in 0..session.dataset().n_obs() {
        if let StataNum::Finite(w) = eval_expr(&weight, session, Some(row))?.as_num()? {
            weights.push(w);
        }
    }
    let mean = weights.iter().sum::<f64>() / weights.len() as f64;
    if mean <= 0.0 {
        return Ok(0.0);
    }
    let logs = weights.iter().filter(|w| **w > 0.0);
    Ok(logs.map(|w| (w / mean).ln()).sum())
}

fn fit(
    session: &mut StataSession,
    typed: &str,
    main: &str,
    options: Options,
) -> Result<EstimationResult, SessionError> {
    let list = options.constraints.filter(|list| !list.is_empty());
    let Some(list) = list else {
        return Err(error(198, "option constraints() required"));
    };
    let cluster = match &options.vce {
        Some(VceSpec::Cluster(var)) => vec![var.clone()],
        _ => Vec::new(),
    };
    let spec = ModelDataSpec {
        eq_is_depvar: false,
        include_constant: !options.noconstant,
        extra_numeric: &[],
        extra_any: &cluster,
        allowed_weights: &[
            WeightKind::Analytic,
            WeightKind::Frequency,
            WeightKind::Probability,
            WeightKind::Importance,
        ],
        deferred_weights: &[],
        has_depvar: true,
    };
    // Black-box Stata 19.5: a string variable leaves no observations.
    let mut md = build_model_data(session, main, &spec).map_err(|e| match e.rc() {
        109 => error(2000, "no observations"),
        _ => e,
    })?;
    if md.parsed_rhs.terms.is_empty() {
        return Err(error(302, "last test not found"));
    }
    let rows: Vec<usize> = (0..md.sample.n_kept()).collect();
    let n = rows.len();
    let cols = screen_collinear(&mut md.expanded, &rows, &md.w, false);
    let stripes = md.expanded.spec.stripes();
    let restricted = Restricted::read(session, "cnsreg", Some(&list), &stripes, &cols)?;
    let Some((restricted, cns)) = restricted.and_then(|r| r.cns.clone().map(|cns| (r, cns))) else {
        let text = "no constraint of the list applies";
        return Err(match cols.len() == stripes.len() {
            true => error(111, text),
            false => SessionError::not_implemented(format!("cnsreg, {text}")),
        });
    };

    let kind = md.weight.as_ref().map(|w| w.kind);
    let mut w = md.w.clone();
    let total: f64 = w.iter().sum();
    if kind == Some(WeightKind::Analytic) {
        w.iter_mut().for_each(|w| *w *= n as f64 / total);
    }
    let n_eff = match kind {
        Some(WeightKind::Frequency | WeightKind::Importance) => total,
        _ => n as f64,
    };
    let (p, q) = (cols.len(), restricted.system.q);
    let df = n_eff - q as f64;
    if df <= 0.0 {
        return Err(error(2001, "insufficient observations"));
    }

    let x = gather_x(&md.expanded, &rows, &cols);
    let a = restricted.inverse(&cross(&x, &x, &w, n, p, p))?;
    let residuals = |b: &[f64]| -> Vec<f64> {
        let fitted = x
            .chunks(p)
            .map(|x| x.iter().zip(b).map(|(x, b)| x * b).sum::<f64>());
        md.y.iter().zip(fitted).map(|(y, f)| y - f).collect()
    };
    let mut b = restricted.system.b_part.clone();
    // The second round removes the rounding errors of the first
    for _ in 0..2 {
        let step = mat_vec(&a, &cross(&x, &residuals(&b), &w, n, p, 1), p);
        b.iter_mut().zip(step).for_each(|(b, step)| *b += step);
    }
    let e = residuals(&b);
    let sum_sq = |v: &[f64]| v.iter().zip(&w).map(|(v, w)| w * v * v).sum::<f64>();
    let rss = sum_sq(&e);
    let mean = md.y.iter().zip(&w).map(|(y, w)| w * y).sum::<f64>() / w.iter().sum::<f64>();
    let varying: Vec<f64> = md.y.iter().map(|y| y - mean).collect();
    if rss <= EXACT_FIT * (sum_sq(&varying) + EXACT_FIT * sum_sq(&md.y)) {
        return Err(SessionError::not_implemented("cnsreg with an exact fit"));
    }

    let vce = match options.vce {
        Some(VceSpec::Unadjusted) if kind == Some(WeightKind::Probability) => {
            return Err(error(198, "vce(ols) not allowed with pweights"));
        }
        None if kind == Some(WeightKind::Probability) => VceSpec::Robust,
        vce => vce.unwrap_or(VceSpec::Unadjusted),
    };
    let mut scalars = BTreeMap::new();
    let mut macros = BTreeMap::new();
    let mut df_r = df;
    let is_robust = vce != VceSpec::Unadjusted;
    let v = if is_robust {
        let mut scores = x.clone();
        for (row, e) in scores.chunks_mut(p).zip(&e) {
            row.iter_mut().for_each(|x| *x *= e);
        }
        let units = if kind == Some(WeightKind::Frequency) {
            total
        } else {
            n as f64
        };
        let clusters = match cluster.first() {
            Some(var) => {
                let (ids, groups) = cluster_groups(session, var, &md.sample, &rows)?;
                if groups < 2 {
                    return Err(SessionError::not_implemented("cnsreg with one cluster"));
                }
                put(&mut scalars, "N_clust", groups as f64);
                macros.insert("clustvar".to_string(), var.clone());
                df_r = groups as f64 - 1.0;
                Some((ids, groups))
            }
            None => None,
        };
        let groups = clusters.as_ref().map(|(ids, groups)| (&ids[..], *groups));
        let mut v = sandwich(&a, p, &scores, &w, kind, groups, units);
        let factor = (units - 1.0) / (units - q as f64);
        v.iter_mut().for_each(|v| *v *= factor);
        macros.insert("vcetype".to_string(), "Robust".to_string());
        v
    } else {
        a.iter().map(|a| a * rss / df).collect()
    };

    let k = p - usize::from(!options.noconstant);
    let slopes: Vec<usize> = (0..k).collect();
    let slopes_v: Vec<f64> = (0..k * k).map(|at| v[at / k * p + at % k]).collect();
    let is_set = |c: &MatrixCell| *c != MatrixCell::Finite(0.0);
    let mut constraints = cns
        .values
        .chunks(cns.cols)
        .map(|row| row.split_at(cns.cols - 1));
    let is_shifted = constraints.any(|(names, constant)| {
        let slopes = names.len() - usize::from(!options.noconstant);
        names[..slopes].iter().any(is_set) && is_set(&constant[0])
    });
    let (chi2, df_m) = if is_robust || !is_shifted {
        let (chi2, df) = restricted.model_test(session, &b[..k], &slopes_v, &slopes);
        (chi2, df as f64)
    } else {
        (f64::NAN, f64::NAN)
    };
    let f = chi2 / df_m;
    let mut ll = n_eff * ((2.0 * std::f64::consts::PI * rss / n_eff).ln() + 1.0);
    let analytic = |w: &&WeightSpec| w.kind == WeightKind::Analytic;
    if let Some(weight) = md.weight.as_ref().filter(analytic) {
        ll -= log_weights(session, &weight.expr)?;
    }
    for (name, value) in [
        ("N", n_eff),
        ("k_autoCns", (stripes.len() - p) as f64),
        ("df_m", df_m),
        ("df_r", df_r),
        ("F", f),
        ("p", f_tail(df_m, df, f)), // not with `df_r`, which clusters change
        ("rmse", (rss / df).sqrt()),
        ("ll", -0.5 * ll),
        ("rank", sym_invsym_pivoted(&v, p).1 as f64),
    ] {
        put(&mut scalars, name, value);
    }
    let pairs = [
        ("cmd", "cnsreg"),
        ("title", "Constrained linear regression"),
        ("predict", "tobit_p"),
        ("marginsok", "default XB"),
        ("properties", "b V"),
        ("vce", if is_robust { vce.stata_name() } else { "ols" }),
        ("_r_z_abs__CL", "|t|"),
        ("_r_z__CL", "t"),
        ("depvar", &md.depvar),
        ("cmdline", &format!("cnsreg {}", typed.trim())),
    ];
    put_macros(&mut macros, &pairs);
    put_weight_macros(&mut macros, md.weight.as_ref());
    let mut extra_matrices = BTreeMap::from([("Cns".to_string(), cns)]);
    if is_robust {
        let a = embed(&b, &a, &cols, stripes.len()).1;
        let cells = a.into_iter().map(MatrixCell::Finite).collect();
        let k = stripes.len();
        let model_based = StataMatrix::new(k, k, stripes.clone(), stripes.clone(), cells);
        extra_matrices.insert("V_modelbased".to_string(), model_based);
    }
    let (b, v) = embed(&b, &v, &cols, stripes.len());
    Ok(EstimationResult {
        cmd: "cnsreg".to_string(),
        depvar: md.depvar,
        title: "Constrained linear regression".to_string(),
        stripes,
        b,
        v,
        scalars,
        macros,
        extra_matrices,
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
