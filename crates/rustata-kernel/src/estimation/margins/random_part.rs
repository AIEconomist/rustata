//! The mean of a prediction over the random effects of `melogit`, `mepoisson` and `menbreg`.

use super::as_number::{AS_NUMBER, plain_name};
use super::{Cov, DesignPlan, Jet, add_scaled, dot, gh_normal_cached};
use crate::dataset::StataNum;
use crate::estimation::factor::{FittedColumnSpec, FittedComponent, FittedDesignSpec};
use crate::estimation::mixed_effects::{cholesky_lower, re_design};
use crate::session::{SessionError, StataSession};
use std::collections::HashMap;

/// Marks a variable of the random part that is a factor covariate of the fixed part. Black-box Stata
/// 19.5: it follows the marginlist and `dydx(g)`, but keeps its values in the data under `at()`,
/// `atmeans` and `asbalanced`.
pub(super) const IN_RANDOM_PART: char = '\u{2}';

/// A variance or covariance of `e(b)`: its place there and the two effects.
struct Covariance {
    at: usize,
    value: f64,
    effects: [usize; 2],
}

/// Effects at a node of the quadrature, with their derivatives in each [`Covariance`].
struct Node {
    weight: f64,
    u: Vec<f64>,
    u_b: Vec<Vec<f64>>,
}

/// The random effects of a model. Black-box Stata 19.5: with a log link the mean is in closed form,
/// with a logit one a sum over the product of as many nodes per effect as `e(n_quad)`.
pub(super) struct RandomPart {
    /// What each effect is multiplied with.
    columns: Vec<FittedColumnSpec>,
    covariances: Vec<Covariance>,
    /// Empty with a log link.
    nodes: Vec<Node>,
    /// The variables with [`IN_RANDOM_PART`], without it.
    factors: Vec<String>,
}

/// `x` and `id` of `x[id]`.
fn effect_and_level(text: &str) -> Option<(&str, &str)> {
    text.strip_suffix(']')?.split_once('[')
}

/// `x` and `id` of each `var(x[id])` after the first `first` parameters of `e(b)`.
fn effects_of(stripes: &[(String, String)], first: usize) -> Vec<(&str, &str)> {
    let names = stripes.iter().skip(first).map(|(_, name)| name);
    names
        .filter_map(|name| effect_and_level(name.strip_prefix("var(")?.strip_suffix(')')?))
        .collect()
}

/// The columns that the effects are multiplied with.
fn columns_of(effects: &[(&str, &str)]) -> Vec<FittedColumnSpec> {
    let names: Vec<String> = effects.iter().map(|(name, _)| name.to_string()).collect();
    re_design(&names).columns
}

/// The variables of `i.g` in the random part.
pub(super) fn random_factors(stripes: &[(String, String)], first: usize) -> Vec<String> {
    let columns = columns_of(&effects_of(stripes, first)).into_iter();
    columns
        .flat_map(|column| column.components)
        .filter_map(|part| match part {
            FittedComponent::FactorLevel { var, .. } => Some(var),
            _ => None,
        })
        .collect()
}

/// Black-box Stata 19.5: a variable that is continuous in the fixed part and a factor in the random
/// one must be a level where `at()` or `atmeans` fix it, and has no slope. Only `predict(xb)` does
/// without the random part.
pub(super) fn check_level(
    var: &str,
    fixed: &HashMap<String, Cov>,
    x: Option<&str>,
) -> Result<(), SessionError> {
    let kind = match fixed.get(var) {
        _ if x == Some(var) => "noninteger",
        Some(Cov::Value(v)) if v.fract() != 0.0 => "noninteger",
        Some(Cov::Value(v)) if *v < 0.0 => "negative",
        _ => return Ok(()),
    };
    let var = plain_name(var);
    let text = format!("{var}:  factor variables may not contain {kind} values");
    Err(SessionError::runtime(452, text))
}

/// Whether a design has a variable as a number, or as a factor.
fn is_used(design: &FittedDesignSpec, name: &str, as_number: bool) -> bool {
    let mut parts = design.columns.iter().flat_map(|c| &c.components);
    parts.any(|part| match part {
        FittedComponent::Constant => false,
        FittedComponent::Continuous { var, .. } => as_number && var == name,
        FittedComponent::FactorLevel { var, .. } => !as_number && var == name,
    })
}

/// The variables of a column.
fn variables_of(column: &FittedColumnSpec) -> impl Iterator<Item = &String> {
    column.components.iter().filter_map(|part| match part {
        FittedComponent::Constant => None,
        FittedComponent::Continuous { var, .. } | FittedComponent::FactorLevel { var, .. } => {
            Some(var)
        }
    })
}

/// A value in the data, if it is not missing.
fn finite_value(session: &StataSession, var: &str, row: usize) -> Option<f64> {
    match session.dataset().variable(var)?.data().get_num(row) {
        Some(StataNum::Finite(v)) => Some(v),
        _ => None,
    }
}

impl RandomPart {
    /// From the parameters after the first `first` of `e(b)`. `n_quad` is for a logit link,
    /// `fixed` is the design of the fixed part.
    pub fn new(
        session: &StataSession,
        (stripes, b): (&[(String, String)], &[f64]),
        first: usize,
        n_quad: Option<usize>,
        fixed: &FittedDesignSpec,
    ) -> Result<Self, SessionError> {
        let unknown = |name: &str| {
            SessionError::not_implemented(format!("margins after a model with {name}"))
        };
        let effects = effects_of(stripes, first);
        if (1..effects.len()).any(|i| effects[..i].contains(&effects[i])) {
            return Err(unknown("two random effects of one name"));
        }
        let place = |effect| effects.iter().position(|known| *known == effect);
        let mut covariances = Vec::new();
        for (at, (_, name)) in stripes.iter().enumerate().skip(first) {
            let inner = |kind: &str| name.strip_prefix(kind)?.strip_suffix(')');
            let pair = if matches!(name.as_str(), "lnalpha" | "lndelta") {
                continue;
            } else if let Some(effect) = inner("var(").and_then(effect_and_level) {
                place(effect).map(|at| [at; 2])
            } else {
                let parts = inner("cov(").and_then(|text| text.split_once("],"));
                parts.and_then(|(one, other)| {
                    let one = place(one.split_once('[')?)?;
                    Some([one, place(effect_and_level(other)?)?])
                })
            };
            covariances.push(Covariance {
                at,
                value: b[at],
                effects: pair.ok_or_else(|| unknown(name))?,
            });
        }
        let mut columns = columns_of(&effects);
        // Operators, and crossed effects.
        let is_odd = |c: &&FittedColumnSpec| variables_of(c).any(|var| var.contains('.'));
        if let Some(column) = columns.iter().find(is_odd) {
            return Err(unknown(&column.stripe.1));
        }
        if effects.iter().any(|(_, level)| level.contains("_all")) {
            return Err(unknown("crossed random effects"));
        }
        let largest = |var: &String| {
            let values =
                (0..session.dataset().n_obs()).filter_map(|r| finite_value(session, var, r));
            values.fold(0.0, |max, v| v.abs().max(max))
        };
        let scales: Vec<f64> = match n_quad {
            Some(_) => columns.iter().map(|c| scale_of(c, largest)).collect(),
            None => Vec::new(),
        };
        let mut factors = Vec::new();
        for part in columns.iter_mut().flat_map(|c| &mut c.components) {
            if let FittedComponent::Continuous { var, .. }
            | FittedComponent::FactorLevel { var, .. } = part
                && is_used(fixed, var, false)
            {
                if is_used(fixed, var, true) {
                    var.insert(0, AS_NUMBER);
                } else {
                    factors.push(var.clone());
                    var.insert(0, IN_RANDOM_PART);
                }
            }
        }
        let mut part = Self {
            columns,
            covariances,
            nodes: Vec::new(),
            factors,
        };
        if let Some(n_quad) = n_quad {
            part.nodes = part.quadrature(n_quad, &scales)?;
        }
        Ok(part)
    }

    /// The product rule for `u = L z`, where `L` is the Cholesky factor of the covariance matrix.
    /// `scales` are the sizes of what the effects are multiplied with.
    fn quadrature(&self, n_quad: usize, scales: &[f64]) -> Result<Vec<Node>, SessionError> {
        let q = self.columns.len();
        let n_nodes = u32::try_from(q).ok().and_then(|q| n_quad.checked_pow(q));
        let n_nodes = n_nodes.filter(|n| *n <= 1 << 14).ok_or_else(|| {
            SessionError::not_implemented(format!(
                "margins with {n_quad} integration points for each of {q} random effects"
            ))
        })?;
        let mut sigma = vec![0.0; q * q];
        for c in &self.covariances {
            let [i, j] = c.effects;
            (sigma[i * q + j], sigma[j * q + i]) = (c.value, c.value);
        }
        for (i, scale) in scales.iter().enumerate() {
            // The derivative of the factor is infinite at a variance of 0.
            sigma[i * q + i] = sigma[i * q + i].max(1e-10 / scale.powi(2));
        }
        let l = cholesky_lower(&sigma, q).ok_or_else(|| {
            SessionError::not_implemented("margins with a singular matrix of random effects")
        })?;
        let slopes = self.covariances.iter();
        let l_b: Vec<Vec<f64>> = slopes.map(|c| cholesky_slope(&l, q, c.effects)).collect();
        let rule = gh_normal_cached(n_quad);
        let nodes = (0..n_nodes).map(|node| {
            let (mut weight, mut rest) = (1.0, node);
            let mut z = vec![0.0; q];
            for z in &mut z {
                *z = rule.0[rest % n_quad];
                weight *= rule.1[rest % n_quad];
                rest /= n_quad;
            }
            let times =
                |m: &Vec<f64>| -> Vec<f64> { (0..q).map(|i| dot(&m[i * q..][..=i], &z)).collect() };
            Node {
                weight,
                u: times(&l),
                u_b: l_b.iter().map(times).collect(),
            }
        });
        Ok(nodes.collect())
    }

    /// The variables of the random slopes.
    pub fn variables(&self) -> impl Iterator<Item = String> + '_ {
        let marked = self.columns.iter().flat_map(variables_of);
        marked.map(|var| plain_name(var.trim_start_matches(IN_RANDOM_PART)).to_string())
    }

    /// Hold the factors of the fixed part at the levels of the marginlist, and otherwise at the
    /// first row of the dataset if the margin is evaluated there.
    pub fn hold_factors(
        &self,
        fixed: &mut HashMap<String, Cov>,
        marginlist: &[(String, i64)],
        one_row: bool,
        session: &StataSession,
    ) -> Result<(), SessionError> {
        for var in &self.factors {
            let level = marginlist.iter().find(|(listed, _)| listed == var);
            let held = match level {
                Some((_, level)) => *level as f64,
                None if one_row => finite_value(session, var, 0).ok_or_else(|| {
                    SessionError::not_implemented(format!(
                        "margins with a random slope of {var}, which is missing in the first row",
                    ))
                })?,
                None => continue,
            };
            fixed.insert(format!("{IN_RANDOM_PART}{var}"), Cov::Value(held));
        }
        Ok(())
    }

    /// `design` with the random slopes at its end.
    pub fn extend(&self, design: &FittedDesignSpec) -> FittedDesignSpec {
        let mut design = design.clone();
        design.columns.extend(self.columns.iter().cloned());
        design
    }

    /// The mean at an observation loaded in `plan`, with the linear prediction `eta` and its slope
    /// `eta_x`. The first `width` columns of the design are those of the fixed part.
    pub fn jet(&self, b: &[f64], plan: &DesignPlan, width: usize, (eta, eta_x): (f64, f64)) -> Jet {
        let part = width..width + self.columns.len();
        let (z, dz) = (&plan.active[part.clone()], &plan.deriv[part]);
        let mut jet = Jet {
            y: 0.0,
            y_b: vec![0.0; b.len()],
            slope: 0.0,
            slope_b: vec![0.0; b.len()],
        };
        // The derivatives of value and slope by `eta`.
        let (mut by_eta, mut slope_by_eta) = (0.0, 0.0);
        if self.nodes.is_empty() {
            // `exp(eta + z' S z / 2)`
            let half = |c: &Covariance, other: &[f64]| match c.effects {
                [i, j] if i == j => 0.5 * z[i] * other[i],
                [i, j] => 0.5 * (z[i] * other[j] + z[j] * other[i]),
            };
            let (mut shift, mut shift_x) = (0.0, 0.0);
            for c in &self.covariances {
                shift += c.value * half(c, z);
                shift_x += 2.0 * c.value * half(c, dz);
            }
            let slope = eta_x + shift_x;
            jet.y = (eta + shift).exp();
            jet.slope = jet.y * slope;
            (by_eta, slope_by_eta) = (jet.y, jet.slope);
            for c in &self.covariances {
                jet.y_b[c.at] = jet.y * half(c, z);
                jet.slope_b[c.at] = jet.y * (slope * half(c, z) + 2.0 * half(c, dz));
            }
        }
        for node in &self.nodes {
            let p = 1.0 / (1.0 + (-(eta + dot(z, &node.u))).exp());
            let slope = eta_x + dot(dz, &node.u);
            let first = node.weight * p * (1.0 - p);
            let second = first * (1.0 - 2.0 * p) * slope;
            jet.y += node.weight * p;
            jet.slope += first * slope;
            by_eta += first;
            slope_by_eta += second;
            for (c, u_b) in self.covariances.iter().zip(&node.u_b) {
                let of_z = dot(z, u_b);
                jet.y_b[c.at] += first * of_z;
                jet.slope_b[c.at] += second * of_z + first * dot(dz, u_b);
            }
        }
        let (row, row_x) = (&plan.active[..width], &plan.deriv[..width]);
        add_scaled(&mut jet.y_b[..width], row, by_eta);
        add_scaled(&mut jet.slope_b[..width], row, slope_by_eta);
        add_scaled(&mut jet.slope_b[..width], row_x, by_eta);
        jet
    }
}

/// The size of a column, where `largest` is that of a variable.
fn scale_of(column: &FittedColumnSpec, largest: impl Fn(&String) -> f64) -> f64 {
    let sizes = column.components.iter().map(|part| match part {
        FittedComponent::Continuous { var, .. } => largest(var),
        _ => 1.0,
    });
    let scale = sizes.product::<f64>();
    if scale > 0.0 { scale } else { 1.0 }
}

/// The derivative of the Cholesky factor `l` of a matrix in its elements `[i, j]` and `[j, i]`:
/// `L phi(L^-1 S L'^-1)`, where `phi` keeps the lower triangle and half of the diagonal.
fn cholesky_slope(l: &[f64], q: usize, [i, j]: [usize; 2]) -> Vec<f64> {
    // A column of the inverse.
    let inverse = |column: usize| -> Vec<f64> {
        let mut x = vec![0.0; q];
        for r in 0..q {
            let unit = if r == column { 1.0 } else { 0.0 };
            x[r] = (unit - dot(&l[r * q..][..r], &x)) / l[r * q + r];
        }
        x
    };
    let (x, y) = (inverse(i), inverse(j));
    let inner = |r: usize, c: usize| match i == j {
        true => x[r] * x[c],
        false => x[r] * y[c] + y[r] * x[c],
    };
    let mut out = vec![0.0; q * q];
    for r in 0..q {
        for c in 0..=r {
            let below = (c + 1..=r).map(|k| l[r * q + k] * inner(k, c)).sum::<f64>();
            out[r * q + c] = 0.5 * l[r * q + c] * inner(c, c) + below;
        }
    }
    out
}
