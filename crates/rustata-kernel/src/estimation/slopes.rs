//! Exact derivatives of `nlcom` and `testnl` expressions, from the rules of differentiation.

use super::heavy_math::digamma;
use crate::dataset::StataNum;
use crate::runtime::expr::{BinaryOp, Expr, UnaryOp, eval_expr, parse_expr};
use crate::session::StataSession;
use rustata_mata::stdlib::elementary;
use std::f64::consts::{LN_10, PI};

/// The value of a part of the expression and its slopes, one for each coefficient. None: constant.
struct Part {
    value: f64,
    slopes: Option<Vec<f64>>,
}

impl Part {
    /// Whether the part, as a condition, changes here between true and false.
    fn turns(&self) -> bool {
        let moves = |slopes: &Vec<f64>| slopes.iter().any(|slope| *slope != 0.0);
        self.value == 0.0 && self.slopes.as_ref().is_some_and(moves)
    }
}

/// The slopes of `term` with respect to the scalars `names`, at their values in `session`. `None`:
/// a function without a rule here, or a place without a slope, such as a kink.
pub(super) fn exact_slopes(
    session: &StataSession,
    term: &str,
    names: &[String],
) -> Option<Vec<f64>> {
    let rules = Rules { session, names };
    let slopes = rules.part(&parse_expr(term).ok()?)?.slopes?;
    slopes.iter().all(|s| s.is_finite()).then_some(slopes)
}

struct Rules<'a> {
    session: &'a StataSession,
    names: &'a [String],
}

impl Rules<'_> {
    /// The coefficient that `expr` stands for.
    fn coefficient(&self, expr: &Expr) -> Option<usize> {
        match expr {
            // What else the parser puts into `args` is for the errors of unknown names.
            Expr::Call { name, args } if name == "scalar" => match &args[..] {
                [Expr::Ident(scalar), ..] => self.names.iter().position(|name| name == scalar),
                _ => None,
            },
            _ => None,
        }
    }

    fn is_constant(&self, expr: &Expr) -> bool {
        self.coefficient(expr).is_none()
            && match expr {
                Expr::Call { args, .. } => args.iter().all(|arg| self.is_constant(arg)),
                Expr::Unary { expr, .. } => self.is_constant(expr),
                Expr::Binary { left, right, .. } => {
                    self.is_constant(left) && self.is_constant(right)
                }
                Expr::Subscript { index, .. } => self.is_constant(index),
                _ => true,
            }
    }

    fn value(&self, expr: &Expr) -> Option<f64> {
        match eval_expr(expr, self.session, None).ok()?.as_num().ok()? {
            StataNum::Finite(value) => Some(value),
            StataNum::Missing(_) => None,
        }
    }

    fn part(&self, expr: &Expr) -> Option<Part> {
        if self.is_constant(expr) {
            let (value, slopes) = (self.value(expr)?, None);
            return Some(Part { value, slopes });
        }
        if let Some(at) = self.coefficient(expr) {
            let mut slopes = vec![0.0; self.names.len()];
            slopes[at] = 1.0;
            let (value, slopes) = (self.value(expr)?, Some(slopes));
            return Some(Part { value, slopes });
        }
        match expr {
            Expr::Unary { op, expr } => {
                let part = self.part(expr)?;
                match op {
                    UnaryOp::Plus => Some(part),
                    UnaryOp::Neg => Some(join(-part.value, &[(-1.0, &part)])),
                    UnaryOp::Not => flat(f64::from(part.value == 0.0), part.turns(), &[&part]),
                }
            }
            Expr::Binary { op, left, right } => self.binary(*op, left, right),
            Expr::Call { name, args } => {
                let parts: Option<Vec<Part>> = args.iter().map(|arg| self.part(arg)).collect();
                self.call(name, parts?)
            }
            _ => None,
        }
    }

    fn binary(&self, op: BinaryOp, left: &Expr, right: &Expr) -> Option<Part> {
        let (a, b) = (self.part(left)?, self.part(right)?);
        let number = |part: &Part| Box::new(Expr::Num(StataNum::Finite(part.value)));
        let (left, whole, right) = (number(&a), right, number(&b));
        let mut value = self.value(&Expr::Binary { op, left, right })?;
        let (x, y) = (a.value, b.value);
        Some(match op {
            BinaryOp::Add => join(value, &[(1.0, &a), (1.0, &b)]),
            BinaryOp::Sub => {
                if let (1.0, None, Expr::Call { name, args }) = (x, &a.slopes, whole)
                    && let [arg] = &args[..]
                {
                    value = complement(name, self.part(arg)?.value).unwrap_or(value);
                }
                join(value, &[(1.0, &a), (-1.0, &b)])
            }
            BinaryOp::Mul => join(value, &[(y, &a), (x, &b)]),
            BinaryOp::Div => join(value, &[(1.0 / y, &a), (-value / y, &b)]),
            BinaryOp::Pow => join(value, &[(y * x.powf(y - 1.0), &a), (value * x.ln(), &b)]),
            BinaryOp::And | BinaryOp::Or => {
                return flat(value, a.turns() || b.turns(), &[&a, &b]);
            }
            _ => return flat(value, x == y, &[&a, &b]),
        })
    }

    fn call(&self, name: &str, mut parts: Vec<Part>) -> Option<Part> {
        match (name, &parts[..]) {
            ("cond", [test, _, _]) => {
                let (kink, at) = (test.turns(), if test.value != 0.0 { 1 } else { 2 });
                (!kink).then(|| parts.swap_remove(at))
            }
            ("min" | "max", [_, _, ..]) => {
                let sign = if name == "min" { 1.0 } else { -1.0 };
                parts.sort_by(|p, q| (sign * p.value).total_cmp(&(sign * q.value)));
                (parts[0].value != parts[1].value).then(|| parts.swap_remove(0))
            }
            (_, [part]) => {
                let args = vec![Expr::Num(StataNum::Finite(part.value))];
                let called = name.to_string();
                let value = self.value(&Expr::Call { name: called, args })?;
                Some(join(value, &[(slope(name, part.value, value)?, part)]))
            }
            _ => None,
        }
    }
}

/// A part with the value `value` and the sum of the slopes of `parts`, each times its factor.
fn join(value: f64, parts: &[(f64, &Part)]) -> Part {
    let mut sum: Option<Vec<f64>> = None;
    for (factor, part) in parts {
        let Some(slopes) = &part.slopes else { continue };
        let sum = sum.get_or_insert_with(|| vec![0.0; slopes.len()]);
        // A slope of 0 stays 0, whatever the factor.
        for (sum, slope) in sum
            .iter_mut()
            .zip(slopes)
            .filter(|(_, slope)| **slope != 0.0)
        {
            *sum += factor * slope;
        }
    }
    Part { value, slopes: sum }
}

/// A part with slopes of 0, unless it `jumps` here.
fn flat(value: f64, jumps: bool, parts: &[&Part]) -> Option<Part> {
    let zeros: Vec<(f64, &Part)> = parts.iter().map(|part| (0.0, *part)).collect();
    (!jumps).then(|| join(value, &zeros))
}

/// `1 - name(x)` with all of its digits, where `name(x)` is close to 1.
fn complement(name: &str, x: f64) -> Option<f64> {
    match name {
        "normal" | "normprob" => Some(elementary::normal(-x)),
        "invlogit" => Some(1.0 / (1.0 + x.exp())),
        "exp" => Some(-x.exp_m1()),
        _ => None,
    }
}

/// The slope of the function `name` at `x`, where it has the value `y`.
fn slope(name: &str, x: f64, y: f64) -> Option<f64> {
    let root = (2.0 * PI).sqrt();
    Some(match name {
        "exp" => y,
        "expm1" => x.exp(),
        "ln" | "log" => 1.0 / x,
        "ln1p" | "log1p" => 1.0 / (1.0 + x),
        "ln1m" | "log1m" => -1.0 / (1.0 - x),
        "log10" => 1.0 / (x * LN_10),
        "sqrt" => 0.5 / y,
        "abs" if x != 0.0 => x.signum(),
        "invlogit" => {
            let small = (-x.abs()).exp();
            small / (1.0 + small).powi(2)
        }
        "logit" => 1.0 / (x * (1.0 - x)),
        "cloglog" => -1.0 / ((1.0 - x) * (-x).ln_1p()),
        "invcloglog" => (x - x.exp()).exp(),
        "normal" | "normprob" => (-0.5 * x * x).exp() / root,
        "normalden" => -x * y,
        "lnnormal" if x < -1e4 => -x - 1.0 / x,
        "lnnormal" => (-0.5 * x * x - y).exp() / root,
        "lnnormalden" => -x,
        "invnormal" | "invnorm" => (0.5 * y * y).exp() * root,
        "lngamma" => digamma(x),
        "sin" => x.cos(),
        "cos" => -x.sin(),
        "tan" => 1.0 + y * y,
        "asin" => 1.0 / ((1.0 - x) * (1.0 + x)).sqrt(),
        "acos" => -1.0 / ((1.0 - x) * (1.0 + x)).sqrt(),
        "atan" => 1.0 / (1.0 + x * x),
        "sinh" => x.cosh(),
        "cosh" => x.sinh(),
        "tanh" => x.cosh().powi(-2),
        "asinh" => 1.0 / x.hypot(1.0),
        "acosh" => 1.0 / ((x - 1.0) * (x + 1.0)).sqrt(),
        "atanh" => 1.0 / ((1.0 - x) * (1.0 + x)),
        _ => return None,
    })
}
