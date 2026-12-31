//! `margins` after results that a program posted with `ereturn post b V`.
//!
//! Black-box Stata 19.5: `margins` works from `e(b)`, `e(V)` and `e(sample)` and calls the
//! program in `e(predict)`. Without one the prediction is linear. This covers linear predictions:
//! the program is run once, and what it gives must be the linear prediction of `e(b)`.
//! Every other prediction is an error. There is no check for estimable functions.

use super::*;
use crate::estimation::postest::coefficient_components;
use crate::estimation::predict::{exec_inner_predict, program_of_predict};

/// The macro in `e()` with the variable label that the program gives its prediction. It is there
/// while `margins` runs.
pub(super) const OWN_LABEL: &str = "label of the prediction";

/// Runs a command line.
type Run<'a> = &'a mut dyn FnMut(&mut StataSession, &str) -> Result<(), SessionError>;

/// Execute standalone `margins`, after a built-in command or a program.
pub(crate) fn exec_margins(
    session: &mut StataSession,
    rest: &str,
    run: Run,
) -> Result<(), SessionError> {
    let e = session.e_returns();
    let is_posted = e.get_matrix("b").is_some() && e.get_matrix("V").is_some();
    // A program may also keep the results of a built-in command under another `e(cmd)` or
    // `e(predict)`.
    let is_native = session.active_estimation().is_some_and(|model| {
        let is_renamed = model.cmd == "regress"
            && e.get_macro("cmd") != Some("regress")
            && e.get_macro("predict") == Some("regres_p");
        !is_renamed && program_of_predict(session).is_none()
    });
    if is_native || !is_posted || replays_margins(e) {
        return super::exec_margins(session, rest);
    }
    crate::dataset::ts_ops::with_ts_columns(session, false, |session| {
        after_program(session, rest, run)
    })
}

fn after_program(session: &mut StataSession, typed: &str, run: Run) -> Result<(), SessionError> {
    let refused = |what: String| Err(SessionError::not_implemented(what));
    let (main, typed_options) = split_options(typed);
    let options = parse_margins_options(typed_options)?;
    let has_default = options.predict_specs.is_empty() && options.expression.is_none();
    session.materialize_deferred_esample();
    let e = session.e_returns().clone();
    let named = |name: &str| e.get_macro(name).unwrap_or_default().trim();
    let program = program_of_predict(session);
    // `regress` has t statistics by default, and the others with `predict(xb)`.
    let is_regress = named("predict") == "regres_p" && program.is_none();
    if program.is_none() && !is_regress && !named("predict").is_empty() {
        let predict = named("predict");
        return refused(format!("margins after results with e(predict) {predict}"));
    }
    let mut rest = typed.to_string();
    let mut is_xb = !options.predict_specs.is_empty();
    match named("marginsdefault") {
        "" => {}
        "predict(xb)" if has_default => {
            rest = format!("{main}, {typed_options} predict(xb)");
            is_xb = true;
        }
        _ if !has_default => {}
        other => return refused(format!("margins with e(marginsdefault) {other}")),
    }
    for spec in &options.predict_specs {
        if !matches!(spec.raw_arg.trim(), "" | "xb") {
            let spec = spec.expr_string();
            return refused(format!("margins, {spec} after results of a program"));
        }
        is_xb &= spec.raw_arg.trim() == "xb";
    }
    let of_xb = |text: &str| text.contains("xb");
    if (is_xb || options.expression.as_deref().is_some_and(of_xb))
        && named("marginsnotok").split_whitespace().any(|s| s == "xb")
    {
        let text = "prediction xb not allowed by e(marginsnotok)";
        return Err(SessionError::runtime(322, text));
    }

    let mut model = linear_model(session, &e)?;
    let has_sample = model.esample.len() == session.dataset().n_obs();
    let mut own_label = None;
    if let Some(program) = program.filter(|_| has_sample) {
        let text = options.expression.as_deref().unwrap_or_default();
        if !is_xb && (options.expression.is_none() || text.contains("predict(")) {
            own_label = Some(check_linear(session, run, &program, "", &options)?);
        }
        if is_xb || of_xb(text) || options.predict_specs.iter().any(|s| s.raw_arg == "xb") {
            let label = check_linear(session, run, &program, ", xb", &options)?;
            own_label.get_or_insert(label);
        }
    }

    // The model stands in for the results of the program while `margins` runs.
    let own = session.estimation_snapshot();
    let own_cmd = named("cmd").to_string();
    // `margins` treats `ivreghdfe` as a linear model that has no scores and needs no check.
    model.cmd = if is_regress { "regress" } else { "ivreghdfe" }.to_string();
    if !options.noestimcheck {
        if model.design.columns.iter().any(|column| column.is_omitted) {
            let warning = "warning: cannot perform check for estimable functions.";
            session.write_output_line(warning);
        }
        let has_options = !split_options(&rest).1.trim().is_empty();
        let comma = if has_options { "" } else { "," };
        rest = format!("{}{comma} noestimcheck", rest.trim_end());
    }
    let store = session.e_returns_mut();
    store.set_macro("cmd", model.cmd.clone());
    store.set_macro("predict", "");
    if let Some(label) = own_label {
        store.set_macro(OWN_LABEL, label);
    }
    for (name, matrix) in [("b", model.b_matrix()), ("V", model.v_matrix())] {
        store.set_matrix(name, matrix);
    }
    model.macros = store.macros.clone();
    session.set_active_estimation(Some(model));
    let own_line = format!("margins {}", typed.trim());
    let result = super::exec_margins(session, &rest);
    if result.is_err() || !replays_margins(session.e_returns()) {
        session.restore_estimation_snapshot(own);
    } else {
        // `margins, post`.
        let mut posted = session.active_estimation().cloned();
        if let Some(posted) = &mut posted {
            posted.macros.insert("est_cmd".into(), own_cmd.clone());
            posted.macros.insert("cmdline".into(), own_line.clone());
        }
        session.set_active_estimation(posted);
        let store = session.e_returns_mut();
        store.set_macro("est_cmd", own_cmd.clone());
        store.set_macro("cmdline", own_line.clone());
    }
    if result.is_ok() {
        let store = session.r_returns_mut();
        store.set_macro("est_cmd", own_cmd);
        store.set_macro("cmdline", own_line);
    }
    result
}

/// The linear model behind the first equation of `e(b)`, which must be the only one.
fn linear_model(
    session: &mut StataSession,
    e: &crate::session::ReturnStore,
) -> Result<EstimationResult, SessionError> {
    let (Some(b), Some(v)) = (e.get_matrix("b"), e.get_matrix("V")) else {
        return Err(SessionError::runtime(301, "last estimates not found"));
    };
    let equation = &b.col_stripes[0].0;
    if b.col_stripes.iter().any(|(own, _)| own != equation) {
        return Err(SessionError::not_implemented(
            "margins after results of a program with several equations",
        ));
    }
    let number = |cell: &MatrixCell| match cell {
        MatrixCell::Finite(value) => *value,
        MatrixCell::Missing(_) => f64::NAN,
    };
    let v: Vec<f64> = v.values.iter().map(number).collect();
    let k = b.cols;
    let mut columns: Vec<FittedColumnSpec> = Vec::with_capacity(k);
    let mut factor_levels: BTreeMap<String, Vec<i64>> = BTreeMap::new();
    let mut lagged = Vec::new();
    for (j, (_, term)) in b.col_stripes.iter().enumerate() {
        let components = coefficient_components(term)?;
        let has_tag = |tags: &[LevelTag]| {
            (components.iter()).any(
                |part| matches!(part, FittedComponent::FactorLevel { tag, .. } if tags.contains(tag)),
            )
        };
        let is_zero = number(&b.values[j]) == 0.0 && v[j * k + j] == 0.0;
        let is_base = has_tag(&[LevelTag::Base]);
        for part in &components {
            if let FittedComponent::FactorLevel { var, level, .. } = part {
                let levels = factor_levels.entry(var.clone()).or_default();
                if let Err(at) = levels.binary_search(level) {
                    levels.insert(at, *level);
                }
            }
            if let FittedComponent::FactorLevel { var, .. }
            | FittedComponent::Continuous { var, .. } = part
                && crate::dataset::ts_ops::is_ts_column_name(var)
            {
                lagged.push(var.clone());
            }
        }
        columns.push(FittedColumnSpec {
            stripe: (String::new(), term.clone()),
            is_base,
            is_empty: false,
            is_duplicate: false,
            is_omitted: is_zero,
            drops_predicted_obs: false,
            perfect_pred_kept_value: 0.0,
            components,
        });
    }
    if !lagged.is_empty() {
        crate::dataset::ts_ops::materialize_ts_columns(session, &lagged)?;
    }
    let esample = session.e_sample().map(<[bool]>::to_vec).unwrap_or_default();
    let design = FittedDesignSpec {
        equation: String::new(),
        include_constant: columns.iter().any(|column| column.stripe.1 == "_cons"),
        columns,
        factor_levels,
        aliases: None,
        alias_snapshot: None,
    };
    Ok(EstimationResult {
        cmd: String::new(),
        depvar: e.get_macro("depvar").unwrap_or_default().to_string(),
        title: String::new(),
        stripes: (design.columns.iter()).map(|c| c.stripe.clone()).collect(),
        b: b.values.iter().map(number).collect(),
        v,
        scalars: e.scalars.clone(),
        macros: BTreeMap::new(),
        extra_matrices: BTreeMap::new(),
        esample,
        design,
        absorbed_fe: Vec::new(),
        absorbed_constant_shift: 0.0,
        prediction_link: PredictionLink::Linear,
        use_t_dist: false,
        areg_sample_signature: None,
        ml_model: None,
        anova_state: None,
    })
}

/// An error unless `program` with these options gives the linear prediction of `e(b)`. Returns the
/// label of its variable.
fn check_linear(
    session: &mut StataSession,
    run: Run,
    program: &str,
    statistic: &str,
    options: &MarginsOptions,
) -> Result<String, SessionError> {
    let results = session.r_returns().clone();
    let was_dirty = session.dataset().is_dirty();
    let (own, linear) = (session.allocate_tempvar(), session.allocate_tempvar());
    let outcome = run(
        session,
        &format!("quietly {program} double {own}{statistic}"),
    )
    .and_then(|()| exec_inner_predict(session, &format!("double {linear}, xb")));
    let data = session.dataset();
    let column = |name: &str| data.variable(name).map(|var| var.data_arc());
    let label = data.variable(&own).and_then(|var| var.label.clone());
    let is_linear = match (column(&own), column(&linear)) {
        (Some(own), Some(linear)) => {
            let sample = session.e_sample().unwrap_or_default();
            let is_used = |row: usize| options.noesample || sample.get(row) == Some(&true);
            (0..data.n_obs()).filter(|&row| is_used(row)).all(|row| {
                match (own.get_num(row), linear.get_num(row)) {
                    (Some(StataNum::Finite(own)), Some(StataNum::Finite(linear))) => {
                        (own - linear).abs() <= 1e-9 * linear.abs().max(1.0)
                    }
                    (Some(StataNum::Finite(_)), _) | (_, Some(StataNum::Finite(_))) => false,
                    _ => true,
                }
            })
        }
        _ => false,
    };
    for name in [&own, &linear] {
        let _ = session.dataset_mut().remove_variable(name);
    }
    if !was_dirty {
        session.dataset_mut().mark_clean();
    }
    *session.r_returns_mut() = results;
    outcome?;
    if is_linear {
        return Ok(label.unwrap_or_default());
    }
    Err(SessionError::not_implemented(format!(
        "margins with the prediction of {program}, which is not the linear prediction of e(b)"
    )))
}
