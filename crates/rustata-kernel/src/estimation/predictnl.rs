//! The values and derivatives behind `predictnl`, a whole column at a time.
//!
//! The derivatives are differences of the expression at `b - h` and `b + h`, for one coefficient
//! after the other. Only what depends on the coefficient is computed again: nothing for one that
//! the expression does not name, and for `xb()` only the rows where its regressor is not zero.

use std::collections::HashMap;

use super::factor::FittedComponent;
use super::postest::cell_value;

use crate::dataset::{
    ColumnData, MAX_STATA_DOUBLE, PackedCol, PackedDouble, StataNum, StataValue, StataVariable,
};
use crate::runtime::expr::{BoundEvalCtx, BoundNumExpr, Expr, eval_coef_reference, parse_expr};
use crate::session::{MatrixCell, SessionError, StataSession};

/// A name no user can have typed: it takes the place of `xb()` in the expression.
const INDEX_NAME: &str = "__linear_index_of_predictnl__";

/// The linear index of the first equation as an expression.
pub(super) struct LinearIndex {
    terms: Vec<IndexTerm>,
    /// Every factor variable of the equation; without its value a row has no index.
    factor_vars: Vec<String>,
    /// A variable or `ln(varname)`.
    offset: Option<String>,
}

struct IndexTerm {
    /// `_b[...]` or `[eq]_b[...]`.
    coefficient: String,
    factors: Vec<Factor>,
}

enum Factor {
    Variable(String),
    Level(String, i64),
}

impl LinearIndex {
    /// `None` without a model or without a regressor in its first equation.
    pub(super) fn of(session: &StataSession) -> Option<Self> {
        let model = session.active_estimation()?;
        let first_eq = (model.design.columns.first()).map_or("", |c| c.stripe.0.as_str());
        // The coefficients are looked up in `e(b)`, whose names `ereturn repost` may have changed.
        let posted = session
            .e_returns()
            .get_matrix("b")
            .map(|b| b.col_stripes.as_slice())
            .filter(|stripes| stripes.len() >= model.design.columns.len());
        let mut terms = Vec::new();
        let mut factor_vars: Vec<String> = Vec::new();
        for (at, col) in model.design.columns.iter().enumerate() {
            if col.stripe.0 != first_eq
                || col.stripe.0.starts_with('/')
                || col.stripe.1.starts_with('/')
            {
                continue;
            }
            let mut factors = Vec::new();
            for component in &col.components {
                match component {
                    FittedComponent::Constant => {}
                    FittedComponent::Continuous { var, .. } => {
                        factors.push(Factor::Variable(var.clone()));
                    }
                    FittedComponent::FactorLevel { var, level, .. } => {
                        if !factor_vars.contains(var) {
                            factor_vars.push(var.clone());
                        }
                        factors.push(Factor::Level(var.clone(), *level));
                    }
                }
            }
            if col.is_omitted {
                continue;
            }
            let (eq, term) = posted.map_or(&col.stripe, |stripes| &stripes[at]);
            let coefficient = if eq.is_empty() {
                format!("_b[{term}]")
            } else {
                format!("[{eq}]_b[{term}]")
            };
            terms.push(IndexTerm {
                coefficient,
                factors,
            });
        }
        // `zip` and `zinb` keep the offset of equation 1 in `e(offset1)`.
        let offset = ["offset", "offset1"]
            .iter()
            .find_map(|name| model.macros.get(*name));
        let offset = offset.map(|o| o.trim().to_string());
        (!terms.is_empty()).then(|| Self {
            terms,
            factor_vars,
            offset: offset.filter(|o| !o.is_empty()),
        })
    }

    /// `exp` with `index` in the place of `xb()`, and the offset added for `predict(xb)`.
    fn insert(&self, exp: &str, index: &str) -> String {
        let predicted = match &self.offset {
            Some(offset) => format!("({index}+{offset})"),
            None => index.to_string(),
        };
        exp.replace("xb()", index)
            .replace("predict(xb)", &predicted)
    }

    /// `exp` with the sum of all terms in the place of `xb()`.
    fn expand(&self, exp: &str) -> String {
        let mut terms = Vec::with_capacity(self.terms.len() + self.factor_vars.len());
        for term in &self.terms {
            let mut factors = String::new();
            for factor in &term.factors {
                factors.push('*');
                match factor {
                    Factor::Variable(var) => factors.push_str(var),
                    Factor::Level(var, level) => {
                        factors += &format!("cond(missing({var}),.,({var}=={level}))");
                    }
                }
            }
            terms.push(match factors.is_empty() {
                true => term.coefficient.clone(),
                false => format!("({}{factors})", term.coefficient),
            });
        }
        for var in &self.factor_vars {
            terms.push(format!("cond(missing({var}),.,0)"));
        }
        self.insert(exp, &format!("({})", terms.join("+")))
    }
}

/// The values of an expression in the wanted rows, not a number where it is missing, and its
/// derivatives by the coefficients.
#[derive(Debug, PartialEq)]
pub(super) struct Values {
    pub(super) base: Vec<f64>,
    derivatives: Derivatives,
}

#[derive(Debug, Default, PartialEq)]
struct Derivatives {
    /// The coefficients whose derivatives are known for all rows.
    everywhere: Vec<(usize, Vec<f64>)>,
    /// Those that only some rows have: the entries of row `i` are `starts[i]..starts[i + 1]`.
    starts: Vec<usize>,
    entries: Vec<(usize, f64)>,
    /// The other coefficients that were changed. They do nothing: 0, or missing with the value.
    without_effect: Vec<bool>,
}

impl Values {
    /// The derivatives of row `i` that are not zero, in the order of the coefficients. The value
    /// of the row must be a number.
    pub(super) fn gradient(&self, i: usize, out: &mut Vec<(usize, f64)>) {
        let known = &self.derivatives;
        out.clear();
        out.extend(known.everywhere.iter().map(|(j, d)| (*j, d[i])));
        if !known.starts.is_empty() {
            out.extend_from_slice(&known.entries[known.starts[i]..known.starts[i + 1]]);
        }
        out.retain(|(_, d)| *d != 0.0);
        out.sort_unstable_by_key(|(j, _)| *j);
    }

    /// The derivatives by coefficient `j` in every row.
    pub(super) fn derivatives_by(&self, j: usize) -> Vec<f64> {
        let known = &self.derivatives;
        if let Some((_, d)) = known.everywhere.iter().find(|(at, _)| *at == j) {
            return d.clone();
        }
        let changed = known.without_effect.get(j).is_some_and(|c| *c);
        let nothing = |v: &f64| {
            if changed && !v.is_finite() {
                f64::NAN
            } else {
                0.0
            }
        };
        let mut out: Vec<f64> = self.base.iter().map(nothing).collect();
        for (i, range) in known.starts.windows(2).enumerate() {
            let entries = &known.entries[range[0]..range[1]];
            if let Some((_, d)) = entries.iter().find(|(at, _)| *at == j) {
                out[i] = *d;
            }
        }
        out
    }
}

/// `steps[j]` is how far coefficient `j` is moved, `None` if it stays. Without `steps` there are
/// no derivatives.
pub(super) fn evaluate(
    session: &mut StataSession,
    exp: &str,
    rows: &[usize],
    steps: Option<&[Option<f64>]>,
) -> Result<Values, SessionError> {
    let index = (exp.contains("xb(") || exp.contains("predict("))
        .then(|| LinearIndex::of(session))
        .flatten();
    if let Some(values) = by_columns(session, exp, index.as_ref(), rows, steps) {
        return Ok(values);
    }
    let expanded = index.map_or_else(|| exp.to_string(), |index| index.expand(exp));
    by_rows(session, &expanded, rows, steps)
}

fn number(value: StataNum) -> f64 {
    match value {
        StataNum::Finite(v) => v,
        StataNum::Missing(_) => f64::NAN,
    }
}

/// `(high - low) / 2h`, not a number if one of them is missing.
fn slope(high: f64, low: f64, h: f64) -> f64 {
    if high.is_finite() && low.is_finite() {
        (high - low) / (2.0 * h)
    } else {
        f64::NAN
    }
}

/// Runs `f` for `b - h` and `b + h` of one coefficient after the other in `e(b)`, which is as
/// before in the end.
fn with_moved_coefficients(
    session: &mut StataSession,
    steps: &[Option<f64>],
    mut f: impl FnMut(&StataSession) -> Result<Vec<f64>, SessionError>,
) -> Result<Vec<(usize, Vec<f64>)>, SessionError> {
    let Some(b) = session.e_returns().get_matrix("b").cloned() else {
        return Err(SessionError::runtime(301, "last estimates not found"));
    };
    let mut moved = b.clone();
    let mut out = Vec::new();
    let mut run = || {
        for (j, h) in steps.iter().enumerate() {
            let Some(h) = *h else { continue };
            let bj = cell_value(&b.values[j]);
            let mut at = |value: f64| {
                moved.values[j] = MatrixCell::Finite(value);
                session.e_returns_mut().set_matrix("b", moved.clone());
                f(session)
            };
            let (high, low) = (at(bj + h)?, at(bj - h)?);
            moved.values[j] = b.values[j];
            let slopes = high.iter().zip(&low).map(|(a, b)| slope(*a, *b, h));
            out.push((j, slopes.collect()));
        }
        Ok(())
    };
    let result = run();
    session.e_returns_mut().set_matrix("b", b);
    result.map(|()| out)
}

/// Any expression, one row after the other.
fn by_rows(
    session: &mut StataSession,
    exp: &str,
    rows: &[usize],
    steps: Option<&[Option<f64>]>,
) -> Result<Values, SessionError> {
    let exp = parse_expr(exp)?;
    let mut references = Vec::new();
    let plain = coefficient_references(&exp, &mut references);
    let all_rows = |session: &StataSession| -> Result<Vec<f64>, SessionError> {
        // A coefficient is the same in every row. One that is not there is only an error in a row
        // that needs it.
        let known = plain.then(|| coefficient_values(session, &references));
        let known = known.flatten().map(|values| substitute(&exp, &values));
        let exp = known.as_ref().unwrap_or(&exp);
        let value = |&row: &usize| match crate::runtime::expr::eval_expr(exp, session, Some(row))? {
            StataValue::Numeric(value) => Ok(number(value)),
            StataValue::Str(_) | StataValue::StrBytes(_) | StataValue::StrL(_) => {
                Err(SessionError::runtime(109, "type mismatch in predictnl"))
            }
        };
        rows.iter().map(value).collect()
    };
    let base = all_rows(session)?;
    let everywhere = match steps {
        Some(steps) => with_moved_coefficients(session, steps, all_rows)?,
        None => Vec::new(),
    };
    Ok(Values {
        base,
        derivatives: Derivatives {
            everywhere,
            ..Derivatives::default()
        },
    })
}

/// Collects the references to coefficients. False if `exp` can read `e(b)` in another way.
fn coefficient_references(exp: &Expr, out: &mut Vec<String>) -> bool {
    match exp {
        Expr::Num(_) | Expr::Str(_) | Expr::Ident(_) | Expr::TsVar { .. } => true,
        Expr::Coef(name) => {
            let is_coefficient = ["_b[", "_coef[", "_se["].iter().any(|p| name.contains(p));
            if is_coefficient && !out.contains(name) {
                out.push(name.clone());
            }
            is_coefficient
        }
        Expr::Subscript { index, .. } => coefficient_references(index, out),
        Expr::Unary { expr, .. } => coefficient_references(expr, out),
        Expr::Binary { left, right, .. } => {
            coefficient_references(left, out) && coefficient_references(right, out)
        }
        Expr::Call { name, args } => {
            const OTHER: [&str; 17] = [
                "e",
                "r",
                "s",
                "matrix",
                "return",
                "get",
                "el",
                "rowsof",
                "colsof",
                "rownumb",
                "colnumb",
                "trace",
                "det",
                "issymmetric",
                "matmissing",
                "mreldif",
                "diag0cnt",
            ];
            !OTHER.iter().any(|other| name.eq_ignore_ascii_case(other))
                && args.iter().all(|arg| coefficient_references(arg, out))
        }
    }
}

type References = HashMap<String, StataNum>;

/// The values of all references, `None` if one is an error.
fn coefficient_values(session: &StataSession, references: &[String]) -> Option<References> {
    let value = |name: &String| match eval_coef_reference(session, name) {
        Ok(StataValue::Numeric(value)) => Some((name.clone(), value)),
        _ => None,
    };
    references.iter().map(value).collect()
}

/// `exp` with numbers in the place of the references.
fn substitute(exp: &Expr, values: &References) -> Expr {
    let boxed = |exp: &Expr| Box::new(substitute(exp, values));
    match exp {
        Expr::Num(_) | Expr::Str(_) | Expr::Ident(_) | Expr::TsVar { .. } => exp.clone(),
        Expr::Coef(name) => values
            .get(name)
            .map_or_else(|| exp.clone(), |v| Expr::Num(*v)),
        Expr::Subscript { name, index } => Expr::Subscript {
            name: name.clone(),
            index: boxed(index),
        },
        Expr::Call { name, args } => Expr::Call {
            name: name.clone(),
            args: args.iter().map(|arg| substitute(arg, values)).collect(),
        },
        Expr::Unary { op, expr } => Expr::Unary {
            op: *op,
            expr: boxed(expr),
        },
        Expr::Binary { op, left, right } => Expr::Binary {
            op: *op,
            left: boxed(left),
            right: boxed(right),
        },
    }
}

/// How often `exp` names the linear index. `None` if other than as a plain number.
fn index_uses(exp: &Expr) -> Option<usize> {
    match exp {
        Expr::Num(_) | Expr::Str(_) | Expr::Coef(_) => Some(0),
        Expr::Ident(name) => Some(usize::from(name == INDEX_NAME)),
        Expr::TsVar { var, .. } => (!var.contains(INDEX_NAME)).then_some(0),
        Expr::Subscript { name, index } => index_uses(index).filter(|_| !name.contains(INDEX_NAME)),
        Expr::Unary { expr, .. } => index_uses(expr),
        Expr::Binary { left, right, .. } => Some(index_uses(left)? + index_uses(right)?),
        Expr::Call { args, .. } => args.iter().map(index_uses).sum(),
    }
}

/// The values of `exp` in the rows of `mask`, `None` if the compiled form does not know it, or if
/// it draws random numbers.
fn column(session: &StataSession, exp: &Expr, mask: Option<&[bool]>) -> Option<Vec<StataNum>> {
    let bound = BoundNumExpr::compile(exp, session, None, false)?;
    let context = BoundEvalCtx::from_session(session);
    Some(bound.eval_pure_vec(&context, mask, session.processors()))
}

/// The same as [`by_rows`] for expressions that can be compiled, `None` for the others.
fn by_columns(
    session: &mut StataSession,
    exp: &str,
    index: Option<&LinearIndex>,
    rows: &[usize],
    steps: Option<&[Option<f64>]>,
) -> Option<Values> {
    if rows.is_empty() {
        return None;
    }
    let text = match index {
        Some(index) => index.insert(exp, &format!("({INDEX_NAME})")),
        None => exp.to_string(),
    };
    let exp = parse_expr(&text).ok()?;
    let uses = index_uses(&exp)?;
    if uses != text.matches(INDEX_NAME).count() {
        return None;
    }
    let mut references = Vec::new();
    if !coefficient_references(&exp, &mut references) {
        return None;
    }
    let index = index.filter(|_| uses > 0);
    let direct = references.len();
    let terms = index.map_or(&[][..], |index| index.terms.as_slice());
    references.extend(terms.iter().map(|term| term.coefficient.clone()));
    let coefficients = Coefficients::find(session, &references, steps)?;
    let n = session.dataset().n_obs();
    let mask = (rows.len() < n).then(|| {
        let mut mask = vec![false; n];
        rows.iter().for_each(|&row| mask[row] = true);
        mask
    });
    let index = match index {
        Some(index) => {
            let coefficients = &coefficients.0[direct..];
            Some(IndexColumns::new(
                session,
                index,
                coefficients,
                mask.as_deref(),
            )?)
        }
        None => None,
    };
    let mut work = Work {
        exp,
        rows,
        mask: mask.as_deref(),
        direct: references[..direct].iter().zip(&coefficients.0).collect(),
        index,
    };
    if work.index.is_none() {
        return work.values(session, steps);
    }
    if session.dataset().variable(INDEX_NAME).is_some() {
        return None;
    }
    let was_dirty = session.dataset().is_dirty();
    let values = work.values(session, steps);
    if session.dataset().variable(INDEX_NAME).is_some() {
        session.dataset_mut().remove_variable(INDEX_NAME).ok()?;
        if !was_dirty {
            session.dataset_mut().mark_clean();
        }
    }
    values
}

/// A number behind a reference, and its place in `e(b)` if it is a coefficient.
#[derive(Clone, Copy)]
struct Coefficient {
    value: StataNum,
    at: Option<usize>,
}

struct Coefficients(Vec<Coefficient>);

impl Coefficients {
    /// Looks up every reference, and once more with other numbers in `e(b)`: what is still the
    /// same is no coefficient, the others say where they come from.
    fn find(
        session: &mut StataSession,
        references: &[String],
        steps: Option<&[Option<f64>]>,
    ) -> Option<Self> {
        let look_up = |session: &StataSession| -> Option<Vec<StataNum>> {
            let value = |name: &String| match eval_coef_reference(session, name) {
                Ok(StataValue::Numeric(value)) => Some(value),
                _ => None,
            };
            references.iter().map(value).collect()
        };
        let values = look_up(session)?;
        let constant = |value: &StataNum| Coefficient {
            value: *value,
            at: None,
        };
        if steps.is_none() || references.is_empty() {
            return Some(Self(values.iter().map(constant).collect()));
        }
        let b = session.e_returns().get_matrix("b")?.clone();
        let k = b.values.len();
        // No coefficient is one of these numbers.
        let mut first = 1_048_577.0_f64;
        let near = |first: f64| {
            let range = first..first + k as f64;
            b.values.iter().any(|v| range.contains(&cell_value(v)))
        };
        while near(first) {
            first *= 2.0;
        }
        let mut marked = b.clone();
        for (j, value) in marked.values.iter_mut().enumerate() {
            *value = MatrixCell::Finite(first + j as f64);
        }
        session.e_returns_mut().set_matrix("b", marked);
        let marks = look_up(session);
        let mut found = Vec::with_capacity(values.len());
        for (value, mark) in values.iter().zip(marks.iter().flatten()) {
            if value == mark {
                found.push(constant(value));
                continue;
            }
            let at = match mark {
                StataNum::Finite(mark) => mark - first,
                StataNum::Missing(_) => -1.0,
            };
            if at < 0.0 || at >= k as f64 || at.fract() != 0.0 {
                break;
            }
            let at = at as usize;
            if *value != StataNum::from_f64(cell_value(&b.values[at])) {
                break;
            }
            found.push(Coefficient {
                value: *value,
                at: Some(at),
            });
        }
        session.e_returns_mut().set_matrix("b", b);
        (found.len() == values.len()).then_some(Self(found))
    }
}

/// Another value for the coefficient at a place in `e(b)`.
#[derive(Clone, Copy)]
struct Move {
    at: usize,
    to: f64,
}

/// So many moved sums are kept at a time, up to 32 MB.
const SUMS_AT_ONCE: usize = 1 << 22;

/// The regressors of the linear index.
struct IndexColumns {
    /// Every variable of the terms once, for all rows.
    columns: Vec<Vec<StataNum>>,
    terms: Vec<TermColumns>,
    /// The terms without a factor variable.
    in_every_row: Vec<usize>,
    /// For the first factor variable of the others: its column, and the terms of each level.
    by_level: Vec<(usize, HashMap<i64, Vec<usize>>)>,
}

struct TermColumns {
    value: f64,
    at: Option<usize>,
    /// The columns to multiply by.
    variables: Vec<usize>,
    /// The levels that a row must have.
    levels: Vec<(usize, f64)>,
}

impl IndexColumns {
    fn new(
        session: &StataSession,
        index: &LinearIndex,
        coefficients: &[Coefficient],
        mask: Option<&[bool]>,
    ) -> Option<Self> {
        let mut names: HashMap<&str, usize> = HashMap::new();
        let mut columns = Vec::new();
        let mut out = Self {
            columns: Vec::new(),
            terms: Vec::with_capacity(index.terms.len()),
            in_every_row: Vec::new(),
            by_level: Vec::new(),
        };
        let mut add = |name| -> Option<usize> {
            if let Some(at) = names.get(name) {
                return Some(*at);
            }
            columns.push(column(session, &parse_expr(name).ok()?, mask)?);
            names.insert(name, columns.len() - 1);
            Some(columns.len() - 1)
        };
        for var in &index.factor_vars {
            add(var.as_str())?;
        }
        for (k, (term, coefficient)) in index.terms.iter().zip(coefficients).enumerate() {
            let StataNum::Finite(value) = coefficient.value else {
                return None;
            };
            let (mut variables, mut levels) = (Vec::new(), Vec::new());
            for factor in &term.factors {
                match factor {
                    Factor::Variable(var) => variables.push(add(var.as_str())?),
                    Factor::Level(var, level) => levels.push((add(var.as_str())?, *level)),
                }
            }
            match levels.first() {
                None => out.in_every_row.push(k),
                Some((at, level)) => {
                    let known = out.by_level.iter().position(|(column, _)| column == at);
                    let known = known.unwrap_or_else(|| {
                        out.by_level.push((*at, HashMap::new()));
                        out.by_level.len() - 1
                    });
                    (out.by_level[known].1).entry(*level).or_default().push(k);
                }
            }
            out.terms.push(TermColumns {
                value,
                at: coefficient.at,
                variables,
                levels: levels.iter().map(|(at, l)| (*at, *l as f64)).collect(),
            });
        }
        out.columns = columns;
        Some(out)
    }

    /// The terms of a row that are not zero because of a factor variable, in their order. False
    /// if the row has no index because a value is missing.
    fn terms_of(&self, row: usize, out: &mut Vec<usize>) -> bool {
        out.clear();
        if self.columns.iter().any(|column| column[row].is_missing()) {
            return false;
        }
        out.extend_from_slice(&self.in_every_row);
        for (column, levels) in &self.by_level {
            let value = number(self.columns[*column][row]);
            // A level is a whole number.
            let level = value as i64;
            if level as f64 != value {
                continue;
            }
            let has_all = |k: &&usize| {
                let levels = &self.terms[**k].levels;
                (levels.iter()).all(|(at, level)| number(self.columns[*at][row]) == *level)
            };
            out.extend(levels.get(&level).into_iter().flatten().filter(has_all));
        }
        out.sort_unstable();
        true
    }

    /// A term of a row, with `coefficient`. `None` beyond the largest number.
    fn product(&self, row: usize, term: &TermColumns, coefficient: f64) -> Option<f64> {
        let mut product = coefficient;
        for &column in &term.variables {
            product = finite(product * number(self.columns[column][row]))?;
        }
        Some(product)
    }

    /// The sum of `terms`. `None` beyond the largest number.
    fn sum(&self, row: usize, terms: &[usize]) -> Option<f64> {
        let mut sum = 0.0;
        for &k in terms {
            let term = &self.terms[k];
            sum = finite(sum + self.product(row, term, term.value)?)?;
        }
        Some(sum)
    }

    /// The sum of `terms` for each of the `moves`, side by side. `None` beyond the largest number.
    fn moved_sums(
        &self,
        row: usize,
        terms: &[usize],
        moves: &[Move],
        sums: &mut [f64],
    ) -> Option<()> {
        sums.fill(0.0);
        let mut too_large = 0;
        for &k in terms {
            let term = &self.terms[k];
            let product = self.product(row, term, term.value)?;
            let own = match term.at {
                Some(at) => {
                    let first = moves.partition_point(|m| m.at < at);
                    let others = moves[first..].iter().position(|m| m.at != at);
                    first..others.map_or(moves.len(), |count| first + count)
                }
                None => 0..0,
            };
            // Each coefficient moves up and down.
            let mut before = [0.0; 2];
            before[..own.len()].copy_from_slice(&sums[own.clone()]);
            for sum in sums.iter_mut() {
                *sum += product;
            }
            for (lane, before) in own.zip(before) {
                sums[lane] = before + self.product(row, term, moves[lane].to)?;
            }
            for sum in sums.iter() {
                too_large |= u64::from(sum.abs() > MAX_STATA_DOUBLE);
            }
        }
        (too_large == 0).then_some(())
    }

    /// The places in `e(b)` of the coefficients of `terms`.
    fn places(&self, terms: &[usize], out: &mut Vec<usize>) {
        out.clear();
        out.extend(terms.iter().filter_map(|&k| self.terms[k].at));
        out.sort_unstable();
        out.dedup();
    }
}

fn finite(value: f64) -> Option<f64> {
    match StataNum::from_f64(value) {
        StataNum::Finite(value) => Some(value),
        StataNum::Missing(_) => None,
    }
}

struct Work<'a> {
    /// With [`INDEX_NAME`] for the linear index.
    exp: Expr,
    rows: &'a [usize],
    mask: Option<&'a [bool]>,
    /// The references in `exp` itself.
    direct: Vec<(&'a String, &'a Coefficient)>,
    index: Option<IndexColumns>,
}

impl Work<'_> {
    /// `exp` with the coefficient at `moved.0` changed to `moved.1`.
    fn with_numbers(&self, moved: Option<(usize, f64)>) -> Expr {
        let value = |(name, coefficient): &(&String, &Coefficient)| {
            let value = match moved {
                Some((at, value)) if coefficient.at == Some(at) => StataNum::from_f64(value),
                _ => coefficient.value,
            };
            ((*name).clone(), value)
        };
        substitute(&self.exp, &self.direct.iter().map(value).collect())
    }

    /// Makes `index` the variable [`INDEX_NAME`].
    fn set_index(session: &mut StataSession, index: Vec<PackedDouble>) -> Option<()> {
        if session.dataset().variable(INDEX_NAME).is_some() {
            session.dataset_mut().remove_variable(INDEX_NAME).ok()?;
        }
        let column = ColumnData::Double(PackedCol::from(index));
        let variable = StataVariable::new(INDEX_NAME, column);
        session.dataset_mut().add_variable(variable).ok()
    }

    /// The values of `exp` in the wanted rows.
    fn results(&self, session: &StataSession, exp: &Expr) -> Option<Vec<f64>> {
        let all = column(session, exp, self.mask)?;
        Some(self.rows.iter().map(|&row| number(all[row])).collect())
    }

    /// The linear index in the wanted rows, missing in all others.
    fn index_of_rows(&self, index: &IndexColumns, n: usize) -> Option<Vec<PackedDouble>> {
        let mut out = vec![PackedDouble::MISSING_DOT; n];
        let mut terms = Vec::new();
        for &row in self.rows {
            if index.terms_of(row, &mut terms) {
                out[row] = PackedDouble::from_f64_lossy(index.sum(row, &terms)?);
            }
        }
        Some(out)
    }

    /// `lanes` linear indexes for each wanted row, one for each move that `moves_of` puts into the
    /// list for the `i`-th of them, in the order of `at`. Where there is no move or no index: not
    /// a number.
    fn moved_indexes(
        &self,
        index: &IndexColumns,
        lanes: usize,
        moves_of: impl Fn(usize, &mut Vec<Move>),
    ) -> Option<Vec<f64>> {
        let mut out = vec![f64::NAN; self.rows.len() * lanes];
        let (mut terms, mut moves) = (Vec::new(), Vec::new());
        for (i, (&row, sums)) in self.rows.iter().zip(out.chunks_mut(lanes)).enumerate() {
            moves.clear();
            moves_of(i, &mut moves);
            if !moves.is_empty() && index.terms_of(row, &mut terms) {
                index.moved_sums(row, &terms, &moves, &mut sums[..moves.len()])?;
            }
        }
        Some(out)
    }

    /// `unmoved` with one lane of [`Self::moved_indexes`].
    fn with_lane(
        &self,
        unmoved: &[PackedDouble],
        moved: &[f64],
        lanes: usize,
        lane: usize,
    ) -> Vec<PackedDouble> {
        let mut out = unmoved.to_vec();
        for (&row, sums) in self.rows.iter().zip(moved.chunks(lanes)) {
            if sums[lane].is_finite() {
                out[row] = PackedDouble::from_f64_lossy(sums[lane]);
            }
        }
        out
    }

    fn values(
        &mut self,
        session: &mut StataSession,
        steps: Option<&[Option<f64>]>,
    ) -> Option<Values> {
        let n = session.dataset().n_obs();
        let index = self.index.take();
        let plain = self.with_numbers(None);
        let mut unmoved = Vec::new();
        if let Some(index) = &index {
            unmoved = self.index_of_rows(index, n)?;
            Self::set_index(session, unmoved.clone())?;
        }
        let base = self.results(session, &plain)?;
        let Some(steps) = steps else {
            return Some(Values {
                base,
                derivatives: Derivatives::default(),
            });
        };
        let b = session.e_returns().get_matrix("b")?;
        let b: Vec<f64> = b.values.iter().map(cell_value).collect();
        let moved = |j: usize| steps[j].map(|h| (h, b[j] + h, b[j] - h));
        let push_moves = |j: usize, moves: &mut Vec<Move>| {
            let ends = moved(j).map(|(_, high, low)| [high, low]);
            moves.extend(ends.into_iter().flatten().map(|to| Move { at: j, to }));
        };
        let at_once = (SUMS_AT_ONCE / (2 * self.rows.len())).clamp(1, 32);

        // The coefficients that the expression names: every row again.
        let mut named: Vec<usize> = self.direct.iter().filter_map(|(_, c)| c.at).collect();
        named.sort_unstable();
        named.dedup();
        let moving: Vec<usize> = (named.iter().copied())
            .filter(|&j| moved(j).is_some())
            .collect();
        let mut everywhere = Vec::with_capacity(moving.len());
        for batch in moving.chunks(at_once) {
            let lanes = 2 * batch.len();
            let sums = match &index {
                Some(index) => self.moved_indexes(index, lanes, |_, moves| {
                    batch.iter().for_each(|&j| push_moves(j, moves));
                })?,
                None => Vec::new(),
            };
            for (place, &j) in batch.iter().enumerate() {
                let (h, high, low) = moved(j)?;
                let mut at = |value: f64, lane: usize| {
                    if index.is_some() {
                        let moved = self.with_lane(&unmoved, &sums, lanes, lane);
                        Self::set_index(session, moved)?;
                    }
                    self.results(session, &self.with_numbers(Some((j, value))))
                };
                let (high, low) = (at(high, 2 * place)?, at(low, 2 * place + 1)?);
                let slopes = high.iter().zip(&low).map(|(a, b)| slope(*a, *b, h));
                everywhere.push((j, slopes.collect()));
            }
        }

        // Those of the linear index alone: in one pass, each row moves another one of its own.
        let (mut starts, mut entries) = (Vec::new(), Vec::new());
        if let Some(index) = &index {
            let (mut terms, mut places) = (Vec::new(), Vec::new());
            starts.push(0);
            for &row in self.rows {
                if index.terms_of(row, &mut terms) {
                    index.places(&terms, &mut places);
                    places.retain(|j| moved(*j).is_some() && named.binary_search(j).is_err());
                    entries.extend(places.iter().map(|j| (*j, 0.0)));
                }
                starts.push(entries.len());
            }
            let passes = starts.windows(2).map(|r| r[1] - r[0]).max().unwrap_or(0);
            for first in (0..passes).step_by(at_once) {
                let count = (passes - first).min(at_once);
                let sums = self.moved_indexes(index, 2 * count, |i, moves| {
                    let own = &entries[starts[i]..starts[i + 1]];
                    for (j, _) in own.iter().skip(first).take(count) {
                        push_moves(*j, moves);
                    }
                })?;
                for pass in 0..count {
                    let mut at = |lane: usize| {
                        let moved = self.with_lane(&unmoved, &sums, 2 * count, lane);
                        Self::set_index(session, moved)?;
                        self.results(session, &plain)
                    };
                    let (high, low) = (at(2 * pass)?, at(2 * pass + 1)?);
                    for (i, range) in starts.windows(2).enumerate() {
                        if let Some((j, d)) = entries[range[0]..range[1]].get_mut(first + pass) {
                            *d = slope(high[i], low[i], steps[*j]?);
                        }
                    }
                }
            }
        }
        let known = |j: usize| everywhere.iter().any(|(at, _): &(usize, _)| *at == j);
        let without_effect = (0..steps.len()).map(|j| steps[j].is_some() && !known(j));
        Some(Values {
            base,
            derivatives: Derivatives {
                without_effect: without_effect.collect(),
                everywhere,
                starts,
                entries,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `by_columns` and `by_rows` on `exp`, every number as its bits. All missing values are one.
    fn both(session: &mut StataSession, exp: &str, rows: &[usize]) -> [Option<Vec<u64>>; 2] {
        let b = session.e_returns().get_matrix("b").unwrap().clone();
        let steps: Vec<Option<f64>> = (b.values.iter().enumerate())
            .map(|(j, v)| (j % 7 != 5).then(|| (1e-6 * cell_value(v).abs()).max(1e-8)))
            .collect();
        let bits = |values: Values| {
            let bit = |v: &f64| if v.is_nan() { u64::MAX } else { v.to_bits() };
            let mut out: Vec<u64> = values.base.iter().map(bit).collect();
            let mut gradient = Vec::new();
            for (i, _) in values.base.iter().enumerate().filter(|(_, v)| !v.is_nan()) {
                values.gradient(i, &mut gradient);
                for (j, d) in &gradient {
                    out.extend([i as u64, *j as u64, bit(d)]);
                }
            }
            (0..steps.len()).for_each(|j| out.extend(values.derivatives_by(j).iter().map(bit)));
            out
        };
        let index = LinearIndex::of(session);
        let fast = by_columns(session, exp, index.as_ref(), rows, Some(&steps)).map(bits);
        assert!(session.dataset().variable(INDEX_NAME).is_none());
        assert_eq!(
            session.e_returns().get_matrix("b").unwrap().values,
            b.values
        );
        let expanded = index.map_or_else(|| exp.to_string(), |index| index.expand(exp));
        let slow = by_rows(session, &expanded, rows, Some(&steps))
            .ok()
            .map(bits);
        assert_eq!(
            session.e_returns().get_matrix("b").unwrap().values,
            b.values
        );
        [fast, slow]
    }

    #[test]
    fn whole_columns_give_the_numbers_of_single_rows() {
        let dir = tempfile::tempdir().unwrap();
        let mut session = StataSession::new(dir.path().to_path_buf());
        session
            .run_script(
                "set seed 3\n\
                 set obs 160\n\
                 gen g = mod(_n, 9)\n\
                 gen h = mod(_n, 4) + 1\n\
                 gen x = rnormal()\n\
                 gen z = cond(mod(_n, 11), rnormal(), .)\n\
                 replace g = . in 17\n\
                 gen y = x + rnormal() + g/5\n\
                 gen d = runiform() < invlogit(x)\n\
                 gen c = rpoisson(exp(.3*x))\n",
            )
            .unwrap();
        let everything: Vec<usize> = (0..160).collect();
        let some: Vec<usize> = (0..160).filter(|i| i % 3 != 1).collect();
        let index = [
            "xb()",
            "exp(xb()) + xb()*x",
            "predict(xb)/2",
            "normal(predict(xb)) - _b[x]",
            "cond(xb() > .5, xb(), .)",
            "_b[x]*xb()/_se[x]",
        ];
        let named = [
            "_b[x]",
            "_b[x] + _b[_cons]*x[_n-1]",
            "exp(_b[x])/(1 + exp(_b[x]*x))",
            "_se[x]*x",
            "x",
            "1/(x > 0)",
        ];
        let levels = ["_b[3.g] - _b[2.g]*x", "_b[1.g]*(g == 1) + xb()"];
        let models = [
            ("regress y x z", false),
            ("regress y x i.g z", true),
            ("regress y i.g##c.x i.h", true),
            ("regress y x i.g#i.h, noconstant", false),
            ("logit d x i.h", false),
            ("poisson c x i.g, exposure(h)", true),
            ("nbreg c x i.h", false),
        ];
        for (model, has_levels) in models {
            session.run_script(&format!("quietly {model}\n")).unwrap();
            let levels = levels.iter().filter(|_| has_levels);
            for exp in index.iter().chain(&named).chain(levels) {
                if exp.contains("_cons") && model.contains("noconstant") {
                    continue;
                }
                for rows in [&everything, &some] {
                    let [fast, slow] = both(&mut session, exp, rows);
                    assert!(fast.is_some(), "{model}: {exp}");
                    assert!(fast == slow, "{model}: {exp}");
                }
            }
            // Not for the fast way: a coefficient that is not there, and random numbers.
            for exp in ["_b[nothing]*x", "xb() + runiform()"] {
                let index = LinearIndex::of(&session);
                assert!(by_columns(&mut session, exp, index.as_ref(), &some, None).is_none());
            }
            // A value that is no level any more: the fast way says no more than the other one.
            session
                .run_script("quietly replace g = 2.5 in 40\n")
                .unwrap();
            for exp in index {
                let [fast, slow] = both(&mut session, exp, &everything);
                assert!(fast.is_none() || fast == slow, "{model}: {exp}");
            }
            session.run_script("quietly replace g = 4 in 40\n").unwrap();
        }
    }
}
