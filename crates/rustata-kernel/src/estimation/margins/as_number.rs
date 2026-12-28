//! Variables that a model has as a factor and as a number, such as `g` in `i.g c.g#c.x`.

use super::random_part::check_level;
use super::{Cov, is_ts_sibling_of};
use crate::estimation::factor::{FittedColumnSpec, FittedComponent, FittedDesignSpec};
use crate::session::SessionError;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

/// Marks `c.g` where the model, in any equation, also has `i.g`. Black-box Stata 19.5: `c.g` is a
/// covariate of its own under the same name. `atmeans` puts it at the mean of `g`, `asbalanced`
/// leaves it in the data, `_continuous` means `c.g` and `_factor` means `i.g`.
pub(super) const AS_NUMBER: char = '\u{3}';

/// The name of a covariate in the data and in the results.
pub(super) fn plain_name(name: &str) -> &str {
    name.trim_start_matches(AS_NUMBER)
}

/// The covariates that the marginlist fixes. Black-box Stata 19.5: `i.g` fixes `c.g`, `L.g` and
/// `F.g` too, but only where `at()` or `atmeans` holds a covariate that the marginlist does not
/// name. `i.L.g` does not count as fixed by its own name.
pub(super) fn listed_covariates<'a>(
    covariates: &'a [String],
    marginlist: &'a [(String, i64)],
    held: &HashMap<String, Cov>,
) -> impl Fn(&str) -> bool + 'a {
    let is_named = |name: &str| marginlist.iter().any(|(var, _)| var == name);
    let is_held = |c: &&String| matches!(held.get(*c), Some(Cov::Value(_) | Cov::Mix(_)));
    let with_others = covariates.iter().any(|c| !is_named(c) && is_held(&c));
    move |c| {
        let follows =
            |var: &str| c.strip_prefix(AS_NUMBER) == Some(var) || is_ts_sibling_of(c, var);
        is_named(c) && !c.contains('.')
            || with_others && marginlist.iter().any(|(var, _)| follows(var))
    }
}

/// `design` with [`AS_NUMBER`] in front of the variables that `model` has in both ways.
pub(super) fn mark_numbers<'a>(
    design: Cow<'a, FittedDesignSpec>,
    model: &FittedDesignSpec,
) -> Cow<'a, FittedDesignSpec> {
    let (mut factors, mut numbers) = (HashSet::new(), HashSet::new());
    for part in model.columns.iter().flat_map(|c| &c.components) {
        match part {
            FittedComponent::FactorLevel { var, .. } => factors.insert(var),
            FittedComponent::Continuous { var, .. } => numbers.insert(var),
            FittedComponent::Constant => false,
        };
    }
    numbers.retain(|var| factors.contains(var));
    if numbers.is_empty() {
        return design;
    }
    let mut marked = design.into_owned();
    for part in marked.columns.iter_mut().flat_map(|c| &mut c.components) {
        if let FittedComponent::Continuous { var, .. } = part
            && numbers.contains(var)
        {
            var.insert(0, AS_NUMBER);
        }
    }
    Cow::Owned(marked)
}

/// Stops where `option` names one of these variables, which needs a level or `_continuous`.
pub(super) fn refuse_both(
    option: &str,
    var: &str,
    covariates: &[String],
) -> Result<(), SessionError> {
    if !covariates
        .iter()
        .any(|c| c.strip_prefix(AS_NUMBER) == Some(var))
    {
        return Ok(());
    }
    let text = format!(
        "invalid {option}() option;\nvariable {var} may not be present in model as factor and continuous predictor"
    );
    Err(SessionError::runtime(111, text))
}

/// Whether `i.name` has shares of its levels, so that it does not depend on the value of `name`.
fn has_shares(fixed: &HashMap<String, Cov>, name: &str) -> bool {
    matches!(fixed.get(name), Some(Cov::Mix(_) | Cov::Balanced(_)))
}

/// The `dydx()` variable of a slope, not of a contrast of two levels.
fn slope(deriv: Option<&(String, Option<(i64, i64)>)>) -> Option<&str> {
    deriv.and_then(|(x, levels)| levels.is_none().then_some(x.as_str()))
}

/// Whether the derivative is a contrast of levels of `name`, which then is not at a fixed value.
fn is_contrast(deriv: Option<&(String, Option<(i64, i64)>)>, name: &str) -> bool {
    deriv.is_some_and(|(x, levels)| levels.is_some() && x == name)
}

/// Whether the slope is by a level of the factor (`2.g` in a model without its base level).
fn is_by_level(slope: Option<&str>, name: &str) -> bool {
    let parts = slope.and_then(|x| x.split_once('.'));
    parts.is_some_and(|(level, var)| var == name && level.starts_with(|c: char| c.is_ascii_digit()))
}

/// Settle these variables after the marginlist. Black-box Stata 19.5: the marginlist and then a
/// value of `c.g` replace `g` in the data, where `i.g` finds it unless it has shares. A slope by
/// `2.g` leaves `i.g` in the data too.
pub(super) fn settle_numbers(
    fixed: &mut HashMap<String, Cov>,
    covariates: &[String],
    marginlist: &[(String, i64)],
    deriv: Option<&(String, Option<(i64, i64)>)>,
) {
    for marked in covariates {
        let Some(name) = marked.strip_prefix(AS_NUMBER) else {
            continue;
        };
        if let Some(value) = fixed.get(marked).cloned() {
            if !has_shares(fixed, name) && !is_by_level(slope(deriv), name) {
                fixed.insert(name.to_string(), value);
            }
        } else if let Some((_, level)) = marginlist.iter().find(|(listed, _)| listed == name) {
            fixed.insert(marked.clone(), Cov::Value(*level as f64));
        }
    }
}

/// Stops at margins of one of these variables if the model also has a lag or lead of it, as `i.g c.g
/// F.g` has: if the marginlist or the derivative names a term of `g`, or a value is held for some of
/// them only. `atmeans` holds all of them, so that none depends on another.
pub(super) fn refuse_lags(
    fixed: &HashMap<String, Cov>,
    covariates: &[String],
    marginlist: &[(String, i64)],
    deriv: Option<&(String, Option<(i64, i64)>)>,
) -> Result<(), SessionError> {
    let variable = |term: &str| plain_name(term).rsplit('.').next().map(str::to_string);
    let is_refused = |marked: &&String| {
        let same = |term: &str| variable(term) == variable(marked);
        let terms = || covariates.iter().filter(|c| same(c));
        let is_named =
            marginlist.iter().any(|(var, _)| same(var)) || deriv.is_some_and(|(x, _)| same(x));
        let held = terms().filter(|c| fixed.contains_key(*c)).count();
        let has_all = held == terms().count() && has_shares(fixed, plain_name(marked));
        marked.starts_with(AS_NUMBER)
            && terms().any(|c| c.contains('.'))
            && (is_named || held > 0 && !has_all)
    };
    match covariates.iter().find(is_refused) {
        Some(marked) => Err(SessionError::not_implemented(format!(
            "margins of {name}, a factor and a number in the model, beside a lag or lead",
            name = plain_name(marked)
        ))),
        None => Ok(()),
    }
}

/// Whether an interaction has `i.name`.
fn is_crossed(columns: &[FittedColumnSpec], name: &str) -> bool {
    let columns = columns.iter().filter(|c| c.components.len() > 1);
    let mut parts = columns.flat_map(|c| &c.components);
    parts.any(|part| matches!(part, FittedComponent::FactorLevel { var, .. } if var == name))
}

/// Stops where the derivative by `c.g` shifts the data (`nochainrule`, `expression()`): `i.g` then
/// finds no level. In a linear prediction only the interactions of `crossed` matter: the shift
/// jumps from one of their levels to the next.
pub(super) fn refuse_shift(
    fixed: &HashMap<String, Cov>,
    deriv: Option<&(String, Option<(i64, i64)>)>,
    crossed: Option<&[FittedColumnSpec]>,
) -> Result<(), SessionError> {
    match deriv.and_then(|(x, _)| x.strip_prefix(AS_NUMBER)) {
        Some(name)
            if !has_shares(fixed, name)
                && crossed.is_none_or(|columns| is_crossed(columns, name)) =>
        {
            Err(SessionError::not_implemented(format!(
                "a numerical derivative by {name}, a factor and a number in the model",
            )))
        }
        _ => Ok(()),
    }
}

/// Black-box Stata 19.5: the multilevel and random-effects commands stop with r(452) at a value of
/// `c.g` that is no level, and for a slope by `c.g` that `moves` the data, if `i.g` depends on it or
/// is in the random part.
pub(super) fn check_levels(
    fixed: &HashMap<String, Cov>,
    covariates: &[String],
    random_factors: &[String],
    deriv: Option<&(String, Option<(i64, i64)>)>,
    moves: bool,
) -> Result<(), SessionError> {
    let x = slope(deriv);
    let is_read = |marked: &&String| {
        marked.strip_prefix(AS_NUMBER).is_some_and(|name| {
            let own = fixed
                .get(name)
                .filter(|value| Some(*value) != fixed.get(*marked));
            let is_free = own.is_some() || is_by_level(x, name);
            !is_contrast(deriv, name) && (!is_free || random_factors.iter().any(|var| var == name))
        })
    };
    let mut read = covariates.iter().filter(is_read);
    read.try_for_each(|marked| check_level(marked, fixed, x.filter(|_| moves)))
}
