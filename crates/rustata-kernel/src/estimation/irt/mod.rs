//! `irt`: item response models with one latent trait. So far there is the one-parameter logistic
//! model, `irt 1pl`.
//!
//! From the published manual ([IRT] irt, irt 1pl, irt hybrid, irt group) and black-box runs of Stata
//! 19.5. The likelihood is in [`kernel`], the starting values are in [`starts`], and the steps of the
//! optimizer are those of `ml` ([`crate::estimation::zero_inflated::maximize`]). Together they
//! reproduce `e(ilog)`, `e(b)` and `e(V)` to rounding.

mod kernel;
mod model;
mod parse;
mod predict;
mod report;
mod sample;
mod starts;

use std::collections::{BTreeMap, HashSet};

use kernel::Kernel;
use model::{Groups, Layout, Model, TRAIT};
use parse::{Command, parse, parse_replay, take_display_option};
pub(crate) use predict::predict_irt;
use report::{Display, report};
use sample::{Sample, read_sample};
use starts::{Responses, starts};

use crate::commands::result_tables::show;
use crate::commands::split_options;
use crate::estimation::factor::FittedDesignSpec;
use crate::estimation::ml_common::{
    MlDerivs, MlFit, MlProblem, abbrev, invert_sym, put, put_macros, sym_invsym_pivoted,
};
use crate::estimation::result::{DisplayOptions, EstimationResult, PredictionLink};
use crate::estimation::zero_inflated::maximize;
use crate::runtime::ado_loader::split_option_tokens;
use crate::session::{MatrixCell, SessionError, StataMatrix, StataScalar, StataSession};

const TITLE: &str = "One-parameter logistic model";

fn invalid(text: impl Into<String>) -> SessionError {
    SessionError::runtime(198, text)
}

/// The estimates, as `e()` has them.
struct Fitted {
    model: Model,
    layout: Layout,
    b: Vec<f64>,
    v: Vec<f64>,
    n: f64,
    ll: f64,
    points: usize,
}

impl Fitted {
    fn from_session(session: &StataSession) -> Result<Self, SessionError> {
        let fitted = session.active_estimation().and_then(Self::from_results);
        fitted.ok_or_else(|| SessionError::runtime(301, "last estimates not found"))
    }

    fn from_results(est: &EstimationResult) -> Option<Self> {
        let text = |name: &str| est.macros.get(name).map(String::as_str);
        if text("cmd2") != Some("irt") || text("models") != Some("1pl") {
            return None;
        }
        let number = |name: &str| match est.scalars.get(name) {
            Some(StataScalar::Float(value)) => Some(*value),
            _ => None,
        };
        let groups = text("groupvar").map(|var| {
            let levels = text("group_levels").unwrap_or_default().split_whitespace();
            Groups {
                var: var.to_string(),
                levels: levels.filter_map(|level| level.parse().ok()).collect(),
            }
        });
        let items = text("item_list")?.split_whitespace();
        let model = Model {
            items: items.map(str::to_string).collect(),
            groups,
        };
        if model.items.is_empty() || model.group_count() == 0 {
            return None;
        }
        let layout = model.layout();
        if layout.names.len() != est.b.len() {
            return None;
        }
        Some(Self {
            model,
            layout,
            b: est.b.clone(),
            v: est.v.clone(),
            n: number("N")?,
            ll: number("ll")?,
            points: number("n_quad")? as usize,
        })
    }

    /// The value label of a group, or its level.
    fn group_label(&self, session: &StataSession, groups: &Groups, at: usize) -> String {
        let level = groups.levels[at];
        let data = session.dataset();
        let label = data.variable(&groups.var).and_then(|var| {
            let labels = data.value_labels().get(var.value_label_name.as_deref()?)?;
            labels.get(&i32::try_from(level).ok()?).cloned()
        });
        label.unwrap_or_else(|| level.to_string())
    }
}

/// `irt`
pub(crate) fn exec_irt(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (main, options) = split_options(rest);
    if main.trim().is_empty() {
        let display = parse_replay(options)?;
        let fitted = Fitted::from_session(session)?;
        return report(session, &fitted, display, false);
    }
    let command = parse(session, main, options)?;
    estimate(session, rest, &command)
}

/// `estat report`; `None` after other commands and for other words.
pub(crate) fn estat_irt(
    session: &mut StataSession,
    word: &str,
    rest: &str,
) -> Option<Result<(), SessionError>> {
    let words = [("report", 3), ("greport", 4)];
    let (word, _) = words
        .into_iter()
        .find(|(full, least)| abbrev(word, full, *least))?;
    let fitted = Fitted::from_session(session).ok()?;
    let refused = |what: &str| SessionError::not_implemented(format!("estat {word}{what}"));
    if word == "greport" {
        // Black-box Stata 19.5: `r(321)` without `group()`.
        return Some(Err(match fitted.model.groups {
            Some(_) => refused(" after irt"),
            None => SessionError::runtime(321, "estat greport requires option group()"),
        }));
    }
    let (items, options) = split_options(rest);
    if !items.trim().is_empty() {
        return Some(Err(refused(" with items")));
    }
    let mut display = Display::default();
    for option in split_option_tokens(options) {
        match take_display_option(&mut display, &option) {
            Ok(true) => {}
            Ok(false) => {
                let name = option.name.as_str();
                let known = [
                    "sort", "byparm", "seqlabel", "verbose", "post", "alabel", "blabel",
                ];
                return Some(Err(if known.contains(&name) {
                    refused(&format!(", {name}"))
                } else {
                    parse::refused(&option)
                }));
            }
            Err(error) => return Some(Err(error)),
        }
    }
    Some(report(session, &fitted, display, true))
}

/// The model in terms of numbers that weigh the same in `e(b)`: an orthonormal basis of what the
/// constraints allow. Black-box Stata 19.5: `difficult` takes its eigenvectors there.
struct Scaled<'a> {
    kernel: &'a Kernel,
    scales: Vec<f64>,
}

impl Scaled<'_> {
    fn unscaled(&self, b: &[f64]) -> Vec<f64> {
        let b = b.iter().zip(&self.scales);
        b.map(|(b, scale)| b / scale).collect()
    }

    /// A matrix over the products of two scales.
    fn unscale_matrix(&self, matrix: &mut [f64]) {
        let k = self.scales.len();
        for (cell, value) in matrix.iter_mut().enumerate() {
            *value /= self.scales[cell / k] * self.scales[cell % k];
        }
    }
}

impl MlProblem for Scaled<'_> {
    fn dim(&self) -> usize {
        self.scales.len()
    }

    fn loglik(&self, b: &[f64]) -> f64 {
        self.kernel.loglik(&self.unscaled(b))
    }

    fn derivs(&self, b: &[f64]) -> MlDerivs {
        let mut at = self.kernel.derivs(&self.unscaled(b));
        at.grad = self.unscaled(&at.grad);
        self.unscale_matrix(&mut at.neg_h);
        at
    }
}

/// How the optimizer went.
struct Path<'a> {
    log: &'a [f64],
    iterations: usize,
    converged: bool,
    hybrid: bool,
    rank: usize,
}

/// Counts of persons.
struct Persons {
    /// Those with an answer, by group and then by item.
    answers: Vec<f64>,
    in_groups: Vec<f64>,
    /// How many different rows of answers there are. Black-box Stata 19.5: not with `group()`.
    patterns: Option<usize>,
    listwise: bool,
}

impl Persons {
    fn of(responses: &Responses, model: &Model, listwise: bool) -> Self {
        let (k, groups) = (responses.items, model.group_count());
        let (mut answers, mut in_groups) = (vec![0.0; groups * k], vec![0.0; groups]);
        for (group, own) in responses.persons() {
            in_groups[group] += 1.0;
            for (count, answer) in answers[group * k..].iter_mut().zip(own) {
                *count += f64::from(u8::from(answer.is_some()));
            }
        }
        let patterns = || responses.persons().map(|(_, own)| own);
        let patterns = model.groups.is_none().then(|| patterns().collect());
        Self {
            answers,
            in_groups,
            patterns: patterns.map(|own: HashSet<_>| own.len()),
            listwise,
        }
    }
}

fn estimate(session: &mut StataSession, rest: &str, command: &Command) -> Result<(), SessionError> {
    let Sample {
        responses,
        esample,
        groups,
    } = read_sample(session, command)?;
    let model = Model {
        items: command.items.clone(),
        groups,
    };
    let options = &command.options;
    let persons = Persons::of(&responses, &model, options.listwise);
    // Black-box Stata 19.5: `r(2000)` also for an item that nobody in one of the groups answered.
    if persons.answers.contains(&0.0) {
        return Err(SessionError::runtime(2000, "an item has no observations"));
    }
    let layout = model.layout();
    let kernel = Kernel::new(
        model.items.len(),
        model.group_count(),
        responses.persons(),
        options.points,
        session.processors(),
    );
    let problem = Scaled {
        kernel: &kernel,
        scales: layout.lengths(),
    };
    let start = starts(&model, &layout, &responses);
    let start = start.iter().zip(&problem.scales);
    let start = start.map(|(b, scale)| b * scale).collect();
    let (fit, log) = maximize(&problem, start, options.stop, session.cancel_token())?;
    if !options.no_log {
        show_log(session, &log, fit.iterations);
    }
    let MlFit {
        b,
        derivs,
        converged,
        iterations,
    } = fit;
    // Black-box Stata 19.5: a parameter without positive curvature, given the others, has the
    // variance 0 and no part in the rank.
    let (mut v, rank) = sym_invsym_pivoted(&derivs.neg_h, layout.free);
    if rank == layout.free {
        v = invert_sym(&derivs.neg_h, layout.free).unwrap_or(v);
    }
    problem.unscale_matrix(&mut v);
    let fitted = Fitted {
        b: layout.all_of(&problem.unscaled(&b)),
        v: layout.variance_of_all(&v),
        n: responses.groups.len() as f64,
        ll: derivs.ll,
        points: options.points,
        model,
        layout,
    };
    let path = Path {
        log: &log,
        iterations,
        converged,
        hybrid: options.stop.hybrid,
        rank,
    };
    let result = results(&fitted, rest, esample, &path, &persons);
    publish(session, result)?;
    if !converged {
        session.write_output_line("convergence not achieved");
    }
    report(session, &fitted, options.display, false)
}

/// Puts the results into `e()` without showing them.
fn publish(session: &mut StataSession, result: EstimationResult) -> Result<(), SessionError> {
    let quiet = DisplayOptions {
        noheader: true,
        notable: true,
        ..Default::default()
    };
    let shown = session.output_enabled();
    session.set_output_enabled(false);
    let level = crate::runtime::ado_spine::confidence_level(session);
    let published = result.publish_owned_with_display(session, level, quiet);
    session.set_output_enabled(shown);
    published.map(|_| ())
}

fn show_log(session: &mut StataSession, log: &[f64], iterations: usize) {
    session.write_output_line("");
    session.write_output_line("Fitting full model:");
    session.write_output_line("");
    // Only the last steps are left.
    let first = (iterations + 1).saturating_sub(log.len());
    for (i, ll) in (first..=iterations).zip(log) {
        let name = format!("Iteration {i}:");
        session.write_output_line(&format!(
            "{name:<14}Log likelihood = {}",
            show(*ll, "%10.0g").trim()
        ));
    }
}

fn row_matrix(names: Vec<(String, String)>, values: &[f64]) -> StataMatrix {
    let cells = values.iter().map(|value| MatrixCell::Finite(*value));
    let row = vec![(String::new(), "r1".to_string())];
    StataMatrix::new(1, names.len(), row, names, cells.collect())
}

fn results(
    fitted: &Fitted,
    rest: &str,
    esample: Vec<bool>,
    path: &Path<'_>,
    persons: &Persons,
) -> EstimationResult {
    let Fitted { model, layout, .. } = fitted;
    let (k, groups) = (model.items.len(), model.group_count());
    // Each item has an equation, and so has each number of the trait.
    let of_trait = layout.names.iter().filter(|(equation, _)| equation == "/");
    let equations = k + of_trait.count();
    let mut scalars = BTreeMap::new();
    for (name, value) in [
        ("N", fitted.n),
        ("ll", fitted.ll),
        ("N_groups", groups as f64),
        ("k", layout.names.len() as f64),
        ("k_eq", equations as f64),
        ("k_dv", (k * groups) as f64),
        ("irt_k_eq", 1.0),
        ("k_items1", k as f64),
        ("rank", path.rank as f64),
        ("ic", path.iterations as f64),
        ("rc", 0.0),
        ("converged", f64::from(u8::from(path.converged))),
        ("n_quad", fitted.points as f64),
        ("adapt_tol", kernel::PREDICTED),
        ("adapt_maxiter", kernel::MOST_PASSES as f64),
        ("listwise", f64::from(u8::from(persons.listwise))),
    ] {
        put(&mut scalars, name, value);
    }
    if let Some(patterns) = persons.patterns {
        put(&mut scalars, "N_patterns", patterns as f64);
    }
    let items = model.items.join(" ");
    let depvar = vec![items.as_str(); groups].join(" ");
    let method = if path.hybrid { "hybrid" } else { "m-marquardt" };
    let mut macros = BTreeMap::new();
    put_macros(
        &mut macros,
        &[
            ("cmd", "gsem"),
            ("cmd2", "irt"),
            ("cmdline", &format!("irt {}", rest.trim())),
            ("title", TITLE),
            ("depvar", &depvar),
            ("covariates", "_NONE"),
            ("llabel", TRAIT),
            ("crittype", "log likelihood"),
            ("vce", "oim"),
            ("intmethod", "mvaghermite"),
            ("method", "ml"),
            ("technique", "nr"),
            ("opt", "moptimize"),
            ("which", "max"),
            ("ml_method", "gf2"),
            ("singularHmethod", method),
            ("item_list", &items),
            ("model_list", &vec!["1pl"; k].join(" ")),
            ("models", "1pl"),
            ("model1", "1pl"),
            ("items1", &items),
            ("marginsnotok", "_ALL"),
            ("predict", "irt_p"),
            ("estat_cmd", "irt_estat"),
            ("properties", "b V"),
        ],
    );
    let plain = |name: String| (String::new(), name);
    let mut matrices = BTreeMap::new();
    for i in 1..=k {
        let rows = vec![plain("r1".to_string()), plain("r2".to_string())];
        let codes = vec![MatrixCell::Finite(0.0), MatrixCell::Finite(1.0)];
        let codes = StataMatrix::new(2, 1, rows, vec![plain("c1".to_string())], codes);
        matrices.insert(format!("item_{i}_values"), codes);
    }
    let mut answered: Vec<(String, String)> = Vec::new();
    match &model.groups {
        None => answered.extend(model.items.iter().cloned().map(plain)),
        Some(own) => {
            let levels: Vec<String> = own.levels.iter().map(i64::to_string).collect();
            macros.insert("groupvar".to_string(), own.var.clone());
            macros.insert("group_levels".to_string(), levels.join(" "));
            let terms: Vec<_> = (0..groups).map(|at| plain(own.term(at))).collect();
            let values: Vec<f64> = own.levels.iter().map(|level| *level as f64).collect();
            matrices.insert("groupvalue".to_string(), row_matrix(terms.clone(), &values));
            matrices.insert("nobs".to_string(), row_matrix(terms, &persons.in_groups));
            for level in &levels {
                let equation = format!("{level}.{}", own.var);
                let items = model.items.iter().cloned();
                answered.extend(items.map(|item| (equation.clone(), item)));
            }
        }
    }
    matrices.insert("_N".to_string(), row_matrix(answered, &persons.answers));
    let steps = (1..=path.log.len()).map(|i| plain(format!("c{i}")));
    matrices.insert("ilog".to_string(), row_matrix(steps.collect(), path.log));
    EstimationResult {
        cmd: "gsem".to_string(),
        depvar,
        title: TITLE.to_string(),
        stripes: layout.names.clone(),
        b: fitted.b.clone(),
        v: fitted.v.clone(),
        scalars,
        macros,
        extra_matrices: matrices,
        esample,
        design: FittedDesignSpec {
            equation: String::new(),
            columns: Vec::new(),
            factor_levels: BTreeMap::new(),
            include_constant: false,
            aliases: None,
            alias_snapshot: None,
        },
        absorbed_fe: Vec::new(),
        absorbed_constant_shift: 0.0,
        prediction_link: PredictionLink::Unsupported,
        use_t_dist: false,
        areg_sample_signature: None,
        ml_model: None,
        anova_state: None,
    }
}
