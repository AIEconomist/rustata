//! Pure-Rust `ppmlhdfe` via `fixreg-core`'s [`fixreg_core::Session::glm`] API, plus the
//! `exec_logit` entry point (delegating to the unified binary MLE Newton-Raphson engine in
//! [`crate::estimation::probit`]).
//!
//! - `ppmlhdfe`: Poisson PML with single/multiway absorbed FEs, FE + ReLU separation detection
//!   and observation dropping, `offset(varname)` / `exposure(varname)` (`exposure <= 0` ->
//!   `_rc = 459`, `e(offset)` = `varname` or `ln(varname)`), exact original-row `e(sample)`
//!   mapping, `d(newvar)` FE sum export, `[fw|pw]` weights (`[aw]` -> `_rc = 101`,
//!   `[iw]` -> `_rc = 199`), `vce(robust|cluster ...)`, and `predict` (`xb` always;
//!   `mu`/`eta`/`xbd`/`d`/`res` require `d()` when FEs absorbed).
//! - `logit`: unconditional binary logit MLE supporting `vce(oim|robust|cluster ...)`,
//!   `noconstant`, `offset(varname)`, `asis`, `iterate(#)`, `level(#)`, `or`, `[fw|pw|iw]`
//!   weights (`[aw]` -> `_rc = 101`), factor variables with exact Stata `float32` separation +
//!   collinearity screening (`e(rules)`), and `predict` (`pr` default, `xb`, `residuals`, `score`).
//! - `xtlogit, fe` (conditional fixed-effects logit) is explicitly deferred (`_rc = 199`).

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};

use fixreg_core::Session as FrSession;
use fixreg_core::api::{
    AbsorbTerm, DofOptions, Family, GlmCollinear, GlmOptions, Guess, Layout, Prep, Separation,
    Spec, Vce,
};

use crate::commands::{extract_if_in, is_valid_stata_varname, parse_options, split_options};
use crate::dataset::ts_ops::{canonical_term, materialize_ts_columns, with_ts_columns};
use crate::dataset::{ColumnData, StataNum, StataStorageType, StataValue, StataVariable};
use crate::estimation::factor::{expand_design_matrix_borrowed, parse_factor_varlist};
use crate::estimation::fixreg_bridge::{
    BorrowedFactorValues, embed_fixreg_b_v, extract_factor_values_borrowed, extract_numeric_cow,
    make_ctx, map_fixreg_error, to_fixreg_weight_kind, with_interrupt_rollback,
};
use crate::estimation::ml_common::abbrev;
use crate::estimation::reghdfe::{ParsedAbsorbTerm, parse_absorb_clause, resolve_absorb_abbrevs};
use crate::estimation::result::{EstimationResult, PredictionLink};
use crate::estimation::sample::{SampleRoleSpec, WeightKind, build_estimation_sample};
use crate::session::{SessionError, StataMissing, StataScalar, StataSession};

#[derive(Debug, Clone, PartialEq, Eq)]
enum PpmlVce {
    Robust,
    Cluster(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum OffsetSpec {
    Offset(String),
    Exposure(String),
}

/// Execute `ppmlhdfe depvar [indepvars] [if] [in] [fw|pw] [, absorb(...) offset(var) exposure(var) d(newvar) vce(...) robust cluster(...)]`.
pub fn exec_ppmlhdfe(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    with_interrupt_rollback(session, |session| {
        with_ts_columns(session, true, |session| exec_ppmlhdfe_inner(session, rest))
    })
}

#[allow(clippy::too_many_lines)]
fn exec_ppmlhdfe_inner(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    // Stata `ppmlhdfe` clears prior active `e()` at command entry before varlist/weight/sample checks.
    session.clear_estimation();

    let (main_raw, opts_raw) = split_options(rest);
    let opts = parse_options(opts_raw)?;

    let mut absorb_raw: Option<String> = None;
    let mut noabsorb = false;
    let mut d_var: Option<String> = None;
    let mut vce_builder = crate::estimation::VceOptionBuilder::<PpmlVce, Vec<String>>::default();
    let mut offset_spec: Option<OffsetSpec> = None;
    let mut tol = 1e-8f64;
    let mut maxiter = 10_000usize;

    for opt in opts {
        let lower = opt.name.to_ascii_lowercase();
        if "absorb".starts_with(&lower) && !lower.is_empty() {
            let arg = opt
                .arg
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| SessionError::syntax("absorb() requires fixed-effect variables"))?;
            if absorb_raw.is_some() {
                return Err(SessionError::syntax(
                    "multiple absorb() options not allowed",
                ));
            }
            absorb_raw = Some(arg.to_string());
        } else if lower == "noabsorb" || lower == "noa" {
            opt.no_arg()?;
            noabsorb = true;
        } else if lower == "d" {
            let name = opt
                .arg
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| SessionError::syntax("d() requires a new variable name"))?;
            if !is_valid_stata_varname(name) {
                return Err(SessionError::syntax(format!(
                    "invalid variable name `{name}` in d()"
                )));
            }
            d_var = Some(name.to_string());
        } else if abbrev(&lower, "offset", 3) && opt.arg.is_some() {
            let var = opt
                .arg
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.split_whitespace().count() == 1)
                .ok_or_else(|| SessionError::syntax("offset() requires one variable"))?;
            if offset_spec.is_some() {
                return Err(SessionError::runtime(
                    198,
                    "options offset() and exposure() may not be combined",
                ));
            }
            offset_spec = Some(OffsetSpec::Offset(var.to_string()));
        } else if abbrev(&lower, "exposure", 3) && opt.arg.is_some() {
            let var = opt
                .arg
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && s.split_whitespace().count() == 1)
                .ok_or_else(|| SessionError::syntax("exposure() requires one variable"))?;
            if offset_spec.is_some() {
                return Err(SessionError::runtime(
                    198,
                    "options offset() and exposure() may not be combined",
                ));
            }
            offset_spec = Some(OffsetSpec::Exposure(var.to_string()));
        } else if lower == "vce" {
            let arg = opt
                .arg
                .as_deref()
                .ok_or_else(|| SessionError::syntax("vce() requires an argument"))?;
            if arg.trim().is_empty() {
                continue;
            }
            let parsed = parse_ppml_vce(arg)?;
            vce_builder.set_vce(parsed)?;
        } else if "robust".starts_with(&lower) && !lower.is_empty() {
            opt.no_arg()?;
            vce_builder.set_robust()?;
        } else if "cluster".starts_with(&lower) && lower.len() >= 2 {
            let arg = opt
                .arg
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| SessionError::syntax("cluster() requires cluster variable(s)"))?;
            let vars: Vec<String> = arg.split_whitespace().map(str::to_string).collect();
            vce_builder.set_cluster(vars)?;
        } else if "tolerance".starts_with(&lower) && lower.len() >= 3 {
            let arg = opt
                .arg
                .as_deref()
                .ok_or_else(|| SessionError::syntax("tolerance() requires a numeric value"))?;
            tol = arg
                .trim()
                .parse::<f64>()
                .map_err(|_| SessionError::syntax(format!("invalid tolerance({arg})")))?;
        } else if "maxiterations".starts_with(&lower) && lower.len() >= 4 {
            let arg = opt
                .arg
                .as_deref()
                .ok_or_else(|| SessionError::syntax("maxiterations() requires an integer"))?;
            maxiter = arg
                .trim()
                .parse::<usize>()
                .map_err(|_| SessionError::syntax(format!("invalid maxiterations({arg})")))?;
        } else {
            return Err(SessionError::syntax(format!(
                "option {} not allowed on ppmlhdfe",
                opt.name
            )));
        }
    }
    let vce = vce_builder.finish(|| PpmlVce::Robust, PpmlVce::Cluster);

    if absorb_raw.is_some() && noabsorb {
        return Err(SessionError::runtime(
            198,
            "options absorb() and noabsorb may not be combined",
        ));
    }

    let absorb_terms: Vec<ParsedAbsorbTerm> = match absorb_raw.as_deref() {
        Some(raw) => parse_absorb_clause(&resolve_absorb_abbrevs(session.dataset(), raw))?.0,
        None => Vec::new(),
    };

    let (body_no_weight, weight) = crate::estimation::sample::extract_weight_clause_with_default(
        main_raw,
        WeightKind::Probability,
    )?;
    let (varlist_raw, if_expr, in_range) = extract_if_in(&body_no_weight)?;
    let varlist_trimmed = varlist_raw.trim();
    if varlist_trimmed.is_empty() {
        return Err(SessionError::syntax(
            "ppmlhdfe requires a dependent variable",
        ));
    }

    // Weight compatibility: `[aw]` -> `_rc = 101` (Stata `ppmlhdfe`); `[iw]` -> `_rc = 199`.
    if let Some(w) = &weight {
        match w.kind {
            WeightKind::Analytic => {
                return Err(SessionError::runtime(101, "aweights not allowed"));
            }
            WeightKind::Importance => {
                return Err(SessionError::not_implemented(
                    "iweight is not supported for ppmlhdfe",
                ));
            }
            WeightKind::Frequency | WeightKind::Probability => {}
        }
    }

    let effective_vce = vce.unwrap_or(PpmlVce::Robust);

    let (depvar, indepvars_raw) = split_first_var_token(varlist_trimmed)?;
    let depvar =
        crate::estimation::factor::strip_depvar_continuous_ops(session.dataset(), &depvar)?;
    let indepvars_expanded =
        crate::estimation::factor::expand_plain_wildcards(session.dataset(), indepvars_raw)?;
    let parsed_rhs = parse_factor_varlist(&indepvars_expanded)?;
    let offset_spec = offset_spec.map(|spec| match spec {
        OffsetSpec::Offset(v) => OffsetSpec::Offset(canonical_term(
            &crate::estimation::factor::resolve_term_abbrevs(session.dataset(), &v),
        )),
        OffsetSpec::Exposure(v) => OffsetSpec::Exposure(canonical_term(
            &crate::estimation::factor::resolve_term_abbrevs(session.dataset(), &v),
        )),
    });
    let mut ts_terms = vec![depvar.clone()];
    ts_terms.extend(parsed_rhs.referenced_variables());
    if let Some(OffsetSpec::Offset(v) | OffsetSpec::Exposure(v)) = &offset_spec {
        ts_terms.push(v.clone());
    }
    materialize_ts_columns(session, &ts_terms)?;

    // Check output variable names (`d()` and saved FEs) do not collide.
    // `savefe` replaces the effects of an earlier fit; a taken `absorb(name=...)` is r(3598).
    // Two outputs of this command never share a name (black-box Stata 19.5).
    let mut outputs: Vec<(String, Option<i32>)> = Vec::new();
    if let Some(dv) = &d_var {
        outputs.push((dv.clone(), Some(110)));
    }
    for term in &absorb_terms {
        let rc_if_taken = (!term.auto_generated_save).then_some(3598);
        let base_name = term.save_name.clone().filter(|_| term.intercept);
        let names = base_name.into_iter().chain(saved_slope_names(term));
        outputs.extend(names.map(|name| (name, rc_if_taken)));
    }
    // The name must be free also when the term saves only slopes.
    let named = absorb_terms
        .iter()
        .filter(|term| !term.auto_generated_save)
        .filter_map(|term| Some((term.save_name.as_ref()?, 3598)));
    let taken = outputs
        .iter()
        .filter_map(|(name, rc)| Some((name, (*rc)?)))
        .chain(named)
        .find(|(name, _)| session.dataset().variable_index(name).is_some());
    let twice = outputs.iter().enumerate().find_map(|(i, (name, _))| {
        let earlier = outputs[..i].iter().any(|(other, _)| other == name);
        earlier.then_some((name, 110))
    });
    if let Some((name, rc)) = taken.or(twice) {
        let message = format!("variable {name} already defined");
        return Err(SessionError::runtime(rc, message));
    }

    let mut required_numeric_vars = vec![depvar.clone()];
    required_numeric_vars.extend(parsed_rhs.referenced_variables());
    if let Some(OffsetSpec::Offset(v) | OffsetSpec::Exposure(v)) = &offset_spec {
        required_numeric_vars.push(v.clone());
    }
    let mut required_any_type_vars = Vec::new();
    for term in &absorb_terms {
        for fv in &term.factor_vars {
            required_any_type_vars.push(fv.clone());
        }
        for sv in &term.slope_vars {
            required_numeric_vars.push(sv.clone());
        }
    }
    if let PpmlVce::Cluster(cl_vars) = &effective_vce {
        for cl in cl_vars {
            for part in cl.split('#') {
                required_any_type_vars.push(part.trim().to_string());
            }
        }
    }

    let sample = build_estimation_sample(
        session,
        &SampleRoleSpec {
            if_expr,
            in_range,
            required_numeric_vars,
            required_any_type_vars,
            weight: weight.clone(),
        },
    )?;

    let n_kept = sample.n_kept();
    if n_kept == 0 {
        return Err(SessionError::runtime(2000, "no observations"));
    }
    if n_kept < 2 {
        return Err(SessionError::runtime(2001, "insufficient observations"));
    }

    let cancel = session.cancel_token().clone();
    let threads = session.processors();
    let want_any_fe = absorb_terms.iter().any(|t| t.save_name.is_some());
    let ctx = make_ctx(&cancel, threads);

    let (
        mut design_spec,
        cons_full_idx,
        active_x_full_indices,
        mut fr_session,
        rows_block,
        offset_row_order,
    ) = {
        let ds = session.dataset();
        let y_vals = extract_numeric_cow(ds, &depvar, sample.kept_rows())?;
        if y_vals.iter().any(|&v| v < 0.0) {
            return Err(SessionError::runtime(
                411,
                format!("{depvar} must be greater than or equal to zero"),
            ));
        }

        // Validate and compute per-kept-row offset (for `exposure(v)`, any non-positive value in the
        // estimation sample aborts with `_rc = 459` matching live SSC `ppmlhdfe`).
        let offset_kept: Option<Cow<'_, [f64]>> = match &offset_spec {
            None => None,
            Some(OffsetSpec::Offset(v)) => Some(extract_numeric_cow(ds, v, sample.kept_rows())?),
            Some(OffsetSpec::Exposure(v)) => {
                let vals = extract_numeric_cow(ds, v, sample.kept_rows())?;
                if vals.iter().any(|&x| x <= 0.0) {
                    return Err(SessionError::runtime(
                        459,
                        format!("exposure variable {v} must be strictly positive"),
                    ));
                }
                Some(Cow::Owned(vals.iter().map(|&x| x.ln()).collect()))
            }
        };

        // `ppmlhdfe` always reports `_cons`.
        let expanded = expand_design_matrix_borrowed(ds, &sample, &parsed_rhs, "", true)?;
        let cons_full_idx = Some(expanded.spec.n_cols() - 1);
        let active_x_full_indices: Vec<usize> = expanded
            .spec
            .active_col_indices()
            .into_iter()
            .filter(|&i| Some(i) != cons_full_idx)
            .collect();

        let mut factor_index_map: HashMap<String, usize> = HashMap::new();
        let mut owned_factors: Vec<BorrowedFactorValues<'_>> = Vec::new();
        let mut get_or_add_factor = |name: &str| -> Result<usize, SessionError> {
            if let Some(&idx) = factor_index_map.get(name) {
                return Ok(idx);
            }
            let fv = extract_factor_values_borrowed(ds, name, sample.kept_rows())?;
            let idx = owned_factors.len();
            owned_factors.push(fv);
            factor_index_map.insert(name.to_string(), idx);
            Ok(idx)
        };

        let mut slope_index_map: HashMap<String, usize> = HashMap::new();
        let mut owned_slopes: Vec<Cow<'_, [f64]>> = Vec::new();
        let mut get_or_add_slope = |name: &str| -> Result<usize, SessionError> {
            if let Some(&idx) = slope_index_map.get(name) {
                return Ok(idx);
            }
            let sv = extract_numeric_cow(ds, name, sample.kept_rows())?;
            let idx = owned_slopes.len();
            owned_slopes.push(sv);
            slope_index_map.insert(name.to_string(), idx);
            Ok(idx)
        };

        let mut fr_absorb = Vec::with_capacity(absorb_terms.len());
        for term in &absorb_terms {
            let mut f_indices = Vec::with_capacity(term.factor_vars.len());
            for fv in &term.factor_vars {
                f_indices.push(get_or_add_factor(fv)?);
            }
            let mut s_indices = Vec::with_capacity(term.slope_vars.len());
            for sv in &term.slope_vars {
                s_indices.push(get_or_add_slope(sv)?);
            }
            fr_absorb.push(AbsorbTerm {
                factors: f_indices,
                intercept: term.intercept,
                slopes: s_indices,
                save: term.save_name.is_some(),
            });
        }

        let fr_vce = match &effective_vce {
            PpmlVce::Robust => Vce::Robust,
            PpmlVce::Cluster(cl_vars) => {
                let mut dims = Vec::with_capacity(cl_vars.len());
                for cl in cl_vars {
                    let mut dim = Vec::new();
                    for part in cl.split('#') {
                        dim.push(get_or_add_factor(part.trim())?);
                    }
                    dims.push(dim);
                }
                Vce::Cluster(dims)
            }
        };

        let factor_views: Vec<_> = owned_factors.iter().map(|f| f.as_factor_values()).collect();
        let slope_views: Vec<&[f64]> = owned_slopes.iter().map(Cow::as_ref).collect();

        let prep = Prep {
            n: n_kept,
            factors: factor_views,
            absorb: fr_absorb,
            slope_vars: slope_views,
            weights: sample.weights(),
            weight_kind: to_fixreg_weight_kind(sample.weight_kind()),
            vce: fr_vce,
            drop_singletons: true,
            family: Family::Poisson,
            y_for_sep: Some(y_vals.as_ref()),
            sep_fe: true,
        };

        let fr_session = FrSession::prepare(prep, &ctx).map_err(map_fixreg_error)?;

        // Gather post-prepare kept rows (`[y, x...]`) zero-copy when no rows were dropped.
        let prep_dropped: Vec<usize> = fr_session
            .keep()
            .iter()
            .enumerate()
            .filter_map(|(idx, &kept)| (!kept).then_some(idx))
            .collect();
        let prep_map = sample.project_solver_drops(&prep_dropped)?;

        let y_solver_cow: Cow<'_, [f64]>;
        let x_solver_cows: Vec<Cow<'_, [f64]>>;
        if prep_dropped.is_empty() {
            y_solver_cow = Cow::Borrowed(y_vals.as_ref());
            x_solver_cows = active_x_full_indices
                .iter()
                .map(|&full_idx| {
                    Cow::Borrowed(
                        expanded.full_columns[full_idx]
                            .as_slice()
                            .expect("active regressor slice"),
                    )
                })
                .collect();
        } else {
            let solver_to_kept = prep_map.solver_to_kept();
            let src_cols: Vec<&[f64]> = std::iter::once(y_vals.as_ref())
                .chain(active_x_full_indices.iter().map(|&full_idx| {
                    expanded.full_columns[full_idx]
                        .as_slice()
                        .expect("active regressor slice")
                }))
                .collect();
            let gather_one =
                |src: &[f64]| -> Vec<f64> { solver_to_kept.iter().map(|&ki| src[ki]).collect() };
            #[cfg(not(target_arch = "wasm32"))]
            let mut gathered: Vec<Vec<f64>> = if threads > 1
                && src_cols.len() > 1
                && solver_to_kept.len() >= crate::parallel::PARALLEL_OLS_ROW_THRESHOLD
            {
                use rayon::prelude::*;
                crate::parallel::try_run_in_pool(threads, || {
                    src_cols.par_iter().map(|&s| gather_one(s)).collect()
                })
                .unwrap_or_else(|| src_cols.iter().map(|&s| gather_one(s)).collect())
            } else {
                src_cols.iter().map(|&s| gather_one(s)).collect()
            };
            #[cfg(target_arch = "wasm32")]
            let mut gathered: Vec<Vec<f64>> = src_cols.iter().map(|&s| gather_one(s)).collect();
            y_solver_cow = Cow::Owned(gathered.remove(0));
            x_solver_cows = gathered.into_iter().map(Cow::Owned).collect();
        }
        let mut col_slices: Vec<&[f64]> = Vec::with_capacity(1 + x_solver_cows.len());
        col_slices.push(y_solver_cow.as_ref());
        for col in &x_solver_cows {
            col_slices.push(col.as_ref());
        }

        let rows_block = fr_session
            .gather(&col_slices, &ctx)
            .map_err(map_fixreg_error)?;
        // `Session::glm` expects `offset` in `Session::row_order()` (single-column `gather`).
        let offset_row_order: Option<Vec<f64>> = match &offset_kept {
            Some(ok) => {
                let off_cow: Cow<'_, [f64]> = if prep_dropped.is_empty() {
                    Cow::Borrowed(ok.as_ref())
                } else {
                    Cow::Owned(prep_map.solver_to_kept().iter().map(|&ki| ok[ki]).collect())
                };
                Some(
                    fr_session
                        .gather(&[off_cow.as_ref()], &ctx)
                        .map_err(map_fixreg_error)?,
                )
            }
            None => None,
        };
        (
            expanded.spec,
            cons_full_idx,
            active_x_full_indices,
            fr_session,
            rows_block,
            offset_row_order,
        )
    };
    let layout = Layout::ols(active_x_full_indices.len());
    let spec = Spec {
        tol: 1e-8,
        maxiter: 16_000,
        dof: DofOptions::default(),
        noconstant: false,
        want_resid: false,
        want_d: d_var.is_some(),
        want_fe: want_any_fe,
        want_groupvar: false,
        ..Spec::default()
    };
    let glm_opts = GlmOptions {
        family: Family::Poisson,
        tol,
        maxiter,
        itol: 1e-10,
        separation: Separation {
            relu: true,
            mu: false,
        },
        guess: Guess::Simple,
        log: false,
        collinear: GlmCollinear::Ppmlhdfe,
    };

    let fr_res = fr_session
        .glm(
            rows_block,
            &layout,
            offset_row_order,
            &spec,
            &glm_opts,
            &ctx,
        )
        .map_err(map_fixreg_error)?;

    // CRITICAL: Re-read `fr_session.keep()` AFTER `Session::glm` because ReLU/`mu` separation
    // may drop additional observations beyond `Session::prepare`'s singleton + FE-separation drops!
    let final_dropped: Vec<usize> = fr_session
        .keep()
        .iter()
        .enumerate()
        .filter_map(|(idx, &kept)| (!kept).then_some(idx))
        .collect();
    let final_solver_map = sample.project_solver_drops(&final_dropped)?;

    let b_mat = fr_res
        .matrix("b")
        .ok_or_else(|| SessionError::runtime(198, "fixreg-core missing e(b)"))?;
    let v_mat = fr_res
        .matrix("V")
        .ok_or_else(|| SessionError::runtime(198, "fixreg-core missing e(V)"))?;

    let (b_full, v_full) = embed_fixreg_b_v(
        &mut design_spec,
        &active_x_full_indices,
        cons_full_idx,
        &fr_res.status,
        &b_mat.data,
        &v_mat.data,
    )?;

    let n_obs = session.dataset().n_obs();
    if let Some(dv) = &d_var {
        let d_vals = fr_res.d.as_deref().ok_or_else(|| {
            SessionError::runtime(198, "fixreg-core did not return requested FE sum d()")
        })?;
        write_solver_double_var(
            session,
            dv,
            "Sum of fixed effects",
            &final_solver_map,
            d_vals,
            n_obs,
        )?;
    }

    if want_any_fe {
        let mut fe_iter = fr_res.fe.iter();
        for term in &absorb_terms {
            let Some(base_name) = &term.save_name else {
                continue;
            };
            let group = term.factor_vars.join("#");
            if term.intercept {
                let fe_vals = fe_iter.next().ok_or_else(|| {
                    SessionError::runtime(198, "fixreg-core returned fewer FE vectors")
                })?;
                let label = format!("[FE] 1.{group}");
                write_solver_double_var(
                    session,
                    base_name,
                    &label,
                    &final_solver_map,
                    fe_vals,
                    n_obs,
                )?;
            }
            for (sv, name) in term.slope_vars.iter().zip(saved_slope_names(term)) {
                let fe_vals = fe_iter.next().ok_or_else(|| {
                    SessionError::runtime(198, "fixreg-core returned fewer FE slope vectors")
                })?;
                let label = format!("[FE] 1.{group}#c.{sv}");
                write_solver_double_var(session, &name, &label, &final_solver_map, fe_vals, n_obs)?;
            }
        }
    }

    // Populate `ppmlhdfe` `e()` scalars and macros.
    let mut scalars = BTreeMap::new();
    for (k, v) in &fr_res.scalars {
        if matches!(k.as_str(), "separation_complete" | "num_fe_separated") {
            continue;
        }
        if v.is_finite() {
            scalars.insert(k.clone(), StataScalar::from_f64(*v));
        } else if matches!(k.as_str(), "chi2" | "r2_p") {
            scalars.insert(k.clone(), StataScalar::Missing(StataMissing::Dot));
        }
    }
    let n_hdfe = absorb_terms.len().max(1) as f64;
    scalars.insert("N_hdfe".to_string(), StataScalar::from_f64(n_hdfe));
    scalars.insert("N_hdfe_extended".to_string(), StataScalar::from_f64(n_hdfe));
    scalars.insert("drop_singletons".to_string(), StataScalar::from_f64(1.0));

    let absvars_macro = if absorb_terms.is_empty() {
        "_cons".to_string()
    } else {
        absorb_terms
            .iter()
            .map(|t| t.raw_expr.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    };

    let mut macros = BTreeMap::new();
    macros.insert("cmd".to_string(), "ppmlhdfe".to_string());
    macros.insert("depvar".to_string(), depvar.clone());
    macros.insert("absvars".to_string(), absvars_macro.clone());
    macros.insert("extended_absvars".to_string(), absvars_macro);
    macros.insert("predict".to_string(), "ppmlhdfe_p".to_string());
    macros.insert("properties".to_string(), "b V".to_string());
    macros.insert("chi2type".to_string(), "Wald".to_string());
    let title = if absorb_terms.is_empty() {
        "PPML regression"
    } else {
        "HDFE PPML regression"
    };
    macros.insert("title".to_string(), title.to_string());
    if let Some(dv) = &d_var {
        macros.insert("d".to_string(), dv.clone());
    }
    match &offset_spec {
        Some(OffsetSpec::Offset(v)) => {
            macros.insert("offset".to_string(), v.clone());
        }
        Some(OffsetSpec::Exposure(v)) => {
            macros.insert("offset".to_string(), format!("ln({v})"));
        }
        None => {}
    }
    match &effective_vce {
        PpmlVce::Robust => {
            macros.insert("vce".to_string(), "robust".to_string());
            macros.insert("vcetype".to_string(), "Robust".to_string());
        }
        PpmlVce::Cluster(cl_vars) => {
            macros.insert("vce".to_string(), "cluster".to_string());
            macros.insert("vcetype".to_string(), "Robust".to_string());
            macros.insert("clustvar".to_string(), cl_vars.join(" "));
            for (i, cv) in cl_vars.iter().enumerate() {
                macros.insert(format!("clustvar{}", i + 1), cv.clone());
            }
        }
    }
    if let Some(w) = &weight {
        macros.insert("wtype".to_string(), w.kind.stata_name().to_string());
        macros.insert("wexp".to_string(), w.stata_wexp());
    }

    let stripes = design_spec.stripes();
    let result = EstimationResult {
        cmd: "ppmlhdfe".to_string(),
        depvar,
        title: title.to_string(),
        stripes,
        b: b_full,
        v: v_full,
        scalars,
        macros,
        extra_matrices: BTreeMap::new(),
        esample: final_solver_map.esample_mask(),
        design: design_spec,
        absorbed_fe: Vec::new(),
        absorbed_constant_shift: 0.0,
        prediction_link: PredictionLink::PoissonExp,
        use_t_dist: false,
        areg_sample_signature: None,
        ml_model: None,
        anova_state: None,
    };

    result.publish_to_session(session)
}

/// Execute `logit depvar [indepvars] [if] [in] [fw|pw|iw] [, vce(...) robust cluster(cl) noconstant offset(var) asis iterate(#) level(#) or]`.
pub fn exec_logit(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    crate::estimation::probit::exec_logit_mle(session, rest)
}

/// Execute `logistic depvar [indepvars] [if] [in] [weight] [, coef vce(...) robust cluster(cl) ...]`.
pub fn exec_logistic(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    crate::estimation::probit::exec_logistic_mle(session, rest)
}

fn parse_ppml_vce(arg: &str) -> Result<PpmlVce, SessionError> {
    let tokens: Vec<&str> = arg.split_whitespace().collect();
    if tokens.is_empty() {
        return Err(SessionError::syntax("vce() requires a variance type"));
    }
    let kind = tokens[0].to_ascii_lowercase();
    if "robust".starts_with(&kind) && !kind.is_empty() {
        if tokens.len() != 1 {
            return Err(SessionError::syntax("vce(robust) takes no arguments"));
        }
        return Ok(PpmlVce::Robust);
    }
    if "cluster".starts_with(&kind) && kind.len() >= 2 {
        if tokens.len() < 2 {
            return Err(SessionError::syntax(
                "vce(cluster ...) requires at least one cluster variable",
            ));
        }
        return Ok(PpmlVce::Cluster(
            tokens[1..].iter().map(|s| (*s).to_string()).collect(),
        ));
    }
    if kind == "conley" {
        return Err(SessionError::not_implemented("Conley VCE is not supported"));
    }
    Err(SessionError::syntax(format!(
        "vce({arg}) is not supported on ppmlhdfe"
    )))
}

fn split_first_var_token(raw: &str) -> Result<(String, &str), SessionError> {
    crate::estimation::factor::split_first_var_token(raw)
}

/// The names `absorb(name=...)` gives the saved slopes of `term`: `nameSlope1`, ... (black-box
/// Stata 19.5; `reghdfe` spells them differently).
fn saved_slope_names(term: &ParsedAbsorbTerm) -> Vec<String> {
    let base = term.save_name.iter();
    base.flat_map(|b| (1..=term.slope_vars.len()).map(move |i| format!("{b}Slope{i}")))
        .collect()
}

fn write_solver_double_var(
    session: &mut StataSession,
    name: &str,
    label: &str,
    solver_map: &crate::estimation::sample::SolverSampleMap,
    solver_values: &[f64],
    n_obs: usize,
) -> Result<(), SessionError> {
    let projected = solver_map.project_vector_to_original(solver_values)?;
    let mut col = ColumnData::empty_of_type(StataStorageType::Double, n_obs);
    for (row, opt_v) in projected.into_iter().enumerate() {
        if let Some(v) = opt_v
            && v.is_finite()
        {
            col.set_value(row, StataValue::Numeric(StataNum::from_f64(v)))?;
        }
    }
    if session.dataset().variable_index(name).is_some() {
        session.dataset_mut().replace_variable_data(name, col)?;
        return session
            .dataset_mut()
            .set_variable_label(name, Some(label.to_string()));
    }
    let mut var = StataVariable::new(name, col);
    var.label = Some(label.to_string());
    session.dataset_mut().add_variable(var)
}
