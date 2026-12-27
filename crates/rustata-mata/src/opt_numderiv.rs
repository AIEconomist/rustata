//! Numerical derivatives for evaluators that return only values: `d0`, `gf0` and `v0` in `ml` and in
//! Mata's `optimize()`, `lf` and `lf0` in `ml`.
//!
//! Every value is one run of a user-written program, so the number of values decides the cost.
//! Black-box Stata 19.5 contracts, read from the points at which it runs an evaluator:
//! - Gradient and Hessian share their values. Parameter `i` needs `f(b - h_i)` and `f(b + h_i)`, a
//!   pair `(i, j)` needs `f(b + h_i + h_j)` and `f(b - h_i - h_j)`: `k^2 + k` values in all. `bfgs`,
//!   `dfp` and `bhhh` do without the pairs until the end of the fit.
//! - `h_i = s_i (|b_i| + 1e-3) / 1e3`, with `s_i = 1` at first and kept from one call to the next;
//!   rounded to single precision only where it is used. It is searched until the value moves by
//!   `1e-8` to `1e-7` of its size (`1e-4` to `1e-3` in the first call), see [`Search`].
//! - A missing value halves `h_i`; from there on, and after 21 steps that do not fit, both sides
//!   count and their mean change has to fit, see [`both_sides`]. A parameter that moves
//!   nothing is `r(430)`.
//! - The scores are the slopes of the observations over the same steps, so that they add up to the
//!   gradient. `bhhh` depends on that where they are nearly collinear.
//! - A pair value that is missing leaves the whole Hessian missing, and the search of
//!   [`crate::opt_core`] tries again from the same point.
//! - Under linear constraints the parameters are the coordinates of the space that these leave free.
//! - For `lf` and `lf0` the parameters are the equations, with or without constraints: a step moves an
//!   equation in all observations, `h_i = s_i (|m_i| + 1e-4) / 1e4` with its weighted mean `m_i`, and
//!   the first call has no larger steps, see [`EquationSteps`]. A missing pair value leaves the
//!   likelihood missing, the gradient by the equations after the pair, and zeros in the Hessian from
//!   there on.

use std::marker::PhantomData;

use crate::opt_core::{EvalOutput, OptConfig, OptEvaluator};

/// The change of the value that a step should cause: anything from `low` to `high`, best `aim`.
#[derive(Clone, Copy)]
struct Target {
    low: f64,
    high: f64,
    aim: f64,
    /// Up to here a change is none.
    none: f64,
}

impl Target {
    /// Each bound `e` is relative to the value, and stays above zero where the value is zero.
    fn new(f0: f64, [none, low, high]: [f64; 3]) -> Self {
        let [none, low, high] = [none, low, high].map(|e| (f0.abs() + e) * e);
        Self {
            low,
            high,
            aim: 0.5 * (low + high),
            none,
        }
    }

    /// Every change fits where the value itself is missing.
    fn fits(&self, change: f64) -> bool {
        change.is_nan() || (self.low..=self.high).contains(&change)
    }
}

/// Finds the step for a target change: through the last three (step, change) points, step as a
/// quadratic function of change; doubled or halved where that leads the wrong way.
struct Search {
    target: Target,
    points: Vec<(f64, f64)>,
}

impl Search {
    fn new(target: Target) -> Self {
        Self {
            target,
            points: vec![(0.0, 0.0)],
        }
    }

    fn next(&mut self, step: f64, change: f64) -> f64 {
        self.points.push((step, change));
        let aim = self.target.aim;
        let last = &self.points[self.points.len().saturating_sub(3)..];
        let mut found = 0.0;
        if last.len() == 2 {
            // The rounding of this form decides: it gives zero, thus half a step, for a huge change
            found = step * (1.0 - (change - aim) / change);
        } else {
            for (i, &(x, d)) in last.iter().enumerate() {
                let others = last.iter().enumerate().filter(|&(j, _)| j != i);
                found += others.fold(x, |p, (_, &(_, e))| p * (aim - e) / (d - e));
            }
        }
        let up = change < self.target.low;
        let usable = if up {
            found > step && found.is_finite() && change > self.target.none
        } else {
            found < step && found > 0.0
        };
        let fallback = if up { 2.0 * step } else { 0.5 * step };
        if usable { found } else { fallback }
    }
}

/// How much the value is to change, relative to itself.
pub(crate) const BOUNDS: [f64; 2] = [1e-8, 1e-7];

/// The largest number of Stata's `float`. A larger step is missing, and halving it can bring it back.
pub const MAX_STEP: f64 = f32::MAX as f64 / 2.0;

/// Stata takes the steps in single precision.
#[allow(clippy::cast_possible_truncation)]
pub fn single(x: f64) -> f64 {
    f64::from(x as f32)
}

/// A unit vector of the parameter space, by its non-zero entries.
type Direction = Vec<(usize, f64)>;

/// The values on both sides of a point, `step` (not rounded yet) away in one direction.
#[derive(Clone, Copy)]
pub struct Sides {
    pub step: f64,
    pub below: f64,
    pub above: f64,
}

/// What Stata says where a parameter has no usable step, with error 5 and return code 430.
pub const NO_DERIVATIVES: &str = "could not calculate numerical derivatives -- discontinuous region with missing values encountered";

/// Why there are no derivatives: no step is usable, or the evaluator stopped.
#[derive(Debug)]
pub enum Stop<E> {
    Flat,
    Eval(E),
}

/// The value of a function after a step, `None` if that is missing.
pub trait Along<E>: FnMut(f64) -> Result<Option<f64>, Stop<E>> {}
impl<E, F: FnMut(f64) -> Result<Option<f64>, Stop<E>>> Along<E> for F {}

/// The values `step` away on both sides, unless one is missing; `known` is the one below.
fn pair<E>(
    at: &mut impl Along<E>,
    step: f64,
    known: Option<f64>,
) -> Result<Option<Sides>, Stop<E>> {
    let below = match known {
        Some(_) => known,
        None => at(-step)?,
    };
    let Some(below) = below else {
        return Ok(None);
    };
    let above = at(step)?;
    Ok(above.map(|above| Sides { step, below, above }))
}

/// Step and values for one direction. The change is to lie within `bounds` or, in the second search,
/// within `then`; without a second search the first step counts. With `still_is_flat` the step is 0 if
/// the second to the sixth step change nothing.
pub fn sides<E>(
    at: &mut impl Along<E>,
    f0: f64,
    start: f64,
    bounds: [f64; 2],
    then: Option<[f64; 2]>,
    still_is_flat: bool,
) -> Result<Sides, Stop<E>> {
    let none = (bounds[0] * 1e-2).min(1e-10);
    let target = Target::new(f0, [none, bounds[0], bounds[1]]);
    let mut search = Search::new(target);
    let (mut step, mut still) = (start, still_is_flat);
    let mut known = None;
    for n in 0..21 {
        let Some(below) = at(-step)? else {
            return both_sides(at, f0, 0.5 * step, None, then.unwrap_or(bounds));
        };
        if n == 0 {
            known = Some(below);
        }
        let change = (below - f0).abs();
        if target.fits(change) {
            return match at(step)? {
                Some(above) => Ok(Sides { step, below, above }),
                None => both_sides(at, f0, 0.5 * step, None, then.unwrap_or(bounds)),
            };
        }
        still &= n == 0 || change == 0.0;
        if still && n == 5 {
            let (step, above) = (0.0, below);
            return Ok(Sides { step, below, above });
        }
        step = search.next(step, change);
    }
    match then {
        Some(then) => both_sides(at, f0, start, known, then),
        None => pair(at, start, known)?.ok_or(Stop::Flat),
    }
}

/// The second search of the module notes, from `step` on; `known` is the value below it. Up to 50
/// missing values halve the step, 41 pairs may miss the target, and a missing value after a pair
/// ends the search. Then the pair with the largest change counts and is run again, where 10% in
/// the change weigh less than a smaller step.
fn both_sides<E>(
    at: &mut impl Along<E>,
    f0: f64,
    mut step: f64,
    mut known: Option<f64>,
    bounds: [f64; 2],
) -> Result<Sides, Stop<E>> {
    let target = Target::new(f0, [1e-12, bounds[0], bounds[1]]);
    let mut search = Search::new(target);
    let mut best: Option<(f64, f64)> = None;
    let (mut missing, mut pairs) = (0, 0);
    while missing < 50 && pairs < 41 {
        let Some(now) = pair(at, step, known.take())? else {
            if best.is_some() {
                break;
            }
            missing += 1;
            step *= 0.5;
            continue;
        };
        pairs += 1;
        let change = 0.5 * ((now.below - f0).abs() + (now.above - f0).abs());
        if target.fits(change) {
            return Ok(now);
        }
        if best.is_none_or(|(s, c)| change > c * if step > s { 1.1 } else { 0.9 }) {
            best = Some((step, change));
        }
        step = search.next(step, change);
    }
    let last = match best {
        Some((step, change)) if change > target.none => pair(at, step, None)?,
        _ => None,
    };
    last.ok_or(Stop::Flat)
}

/// Adds the derivatives to an evaluator that has none.
pub(crate) struct ValueOnly<'a, E, Ev> {
    eval: &'a mut Ev,
    /// The means of the equations if these are the parameters.
    means: Option<&'a [f64]>,
    free: Vec<Direction>,
    /// `s_i` of the module notes, by direction.
    scale: Vec<f64>,
    /// The steps of the last derivatives, by direction.
    steps: Vec<f64>,
    /// The first call allows larger steps.
    first: bool,
    /// See [`OptEvaluator::stuck`].
    stuck: Option<f64>,
    error: PhantomData<E>,
}

/// The gradient, the Hessian (row by row), and whether a pair value was missing.
struct Derivatives {
    grad: Vec<f64>,
    hess: Vec<f64>,
    gap: bool,
}

impl<'a, E, Ev: OptEvaluator<E>> ValueOnly<'a, E, Ev> {
    pub(crate) fn new(eval: &'a mut Ev, cfg: &OptConfig) -> Self {
        let free: Vec<Direction> = match &cfg.constraints {
            None => (0..eval.dim()).map(|i| vec![(i, 1.0)]).collect(),
            Some(c) => (0..c.q)
                .map(|i| c.t_mat.iter().skip(i).step_by(c.q).copied().enumerate())
                .map(|column| column.filter(|(_, x)| *x != 0.0).collect())
                .collect(),
        };
        Self {
            eval,
            means: None,
            scale: vec![1.0; free.len()],
            steps: Vec::new(),
            free,
            first: true,
            stuck: None,
            error: PhantomData,
        }
    }

    /// The point after steps from `b` in some directions.
    fn point(&self, b: &[f64], steps: &[(usize, f64)]) -> Vec<f64> {
        let mut at = b.to_vec();
        for &(i, step) in steps {
            let step = if step.abs() > MAX_STEP {
                f64::NAN // a missing parameter for the evaluator
            } else {
                single(step)
            };
            for &(j, x) in &self.free[i] {
                at[j] += step * x;
            }
        }
        at
    }

    /// The value after steps from `b` in some directions.
    fn moved(&mut self, b: &[f64], steps: &[(usize, f64)]) -> Result<Option<f64>, Stop<E>> {
        let at = self.point(b, steps);
        let out = self.eval.eval(&at, 0).map_err(Stop::Eval)?;
        Ok(out.value.filter(|v| v.is_finite()))
    }

    /// The scale that the steps in direction `i` are relative to.
    fn unit(&self, b: &[f64], i: usize) -> f64 {
        let (at, least): (f64, f64) = match self.means {
            Some(means) => (means[i], 1e-4),
            None => (self.free[i].iter().map(|&(j, x)| b[j] * x).sum(), 1e-3),
        };
        (at.abs() + least) * least
    }

    /// The gradient and, if there are `pairs`, the Hessian at `b`, where the value is `f0`. What a missing
    /// pair value leaves of them is in the module notes.
    fn derivatives(&mut self, b: &[f64], f0: f64, pairs: bool) -> Result<Derivatives, Stop<E>> {
        let k = b.len();
        let (mut grad, mut hess, mut gap) = (vec![0.0; k], vec![0.0; k * k], false);
        let by_equation = self.means.is_some();
        let mut done: Vec<Sides> = Vec::with_capacity(self.free.len());
        for i in 0..self.free.len() {
            let unit = self.unit(b, i);
            let start = self.scale[i] * unit;
            let bounds = if self.first { [1e-4, 1e-3] } else { BOUNDS };
            let p = sides(
                &mut |step| self.moved(b, &[(i, step)]),
                f0,
                start,
                bounds,
                Some(BOUNDS),
                false,
            )?;
            self.scale[i] = p.step / unit;
            let step = single(p.step);
            let slope = (p.above - p.below) / (2.0 * step);
            for &(r, x) in &self.free[i] {
                grad[r] += x * if gap && by_equation { f64::NAN } else { slope };
            }
            done.push(p);
            for j in std::iter::once(i).chain(0..i).filter(|_| pairs) {
                let q = done[j];
                let area = step * single(q.step);
                let h = if gap {
                    if by_equation { 0.0 } else { f64::NAN }
                } else if j == i {
                    (p.above - 2.0 * f0 + p.below) / area
                } else {
                    let above = self.moved(b, &[(j, q.step), (i, p.step)])?;
                    let below = self.moved(b, &[(j, -q.step), (i, -p.step)])?;
                    // The order decides about the last digits, and Stata's is this one
                    let single = 2.0 * f0 - p.below - p.above - q.below - q.above;
                    match above.zip(below) {
                        Some((a, z)) => (a + z + single) / (2.0 * area),
                        None => {
                            gap = true;
                            if by_equation { 0.0 } else { f64::NAN }
                        }
                    }
                };
                for &(r, x) in &self.free[i] {
                    for &(c, y) in &self.free[j] {
                        hess[r * k + c] += h * x * y;
                        if j != i {
                            hess[c * k + r] += h * x * y;
                        }
                    }
                }
            }
        }
        self.first = false;
        self.steps = done.iter().map(|p| single(p.step)).collect();
        Ok(Derivatives { grad, hess, gap })
    }
}

impl<E, Ev: OptEvaluator<E>> OptEvaluator<E> for ValueOnly<'_, E, Ev> {
    fn dim(&self) -> usize {
        self.eval.dim()
    }

    fn eval(&mut self, b: &[f64], todo: u8) -> Result<EvalOutput, E> {
        let mut out = self.eval.eval(b, 0)?;
        self.stuck = None;
        if let Some(f0) = out.value.filter(|v| todo >= 1 && v.is_finite()) {
            match self.derivatives(b, f0, todo >= 2) {
                Ok(found) => {
                    (out.grad, out.hess) = (Some(found.grad), (todo >= 2).then_some(found.hess));
                }
                Err(Stop::Flat) => (out.value, self.stuck) = (None, Some(f0)),
                Err(Stop::Eval(e)) => return Err(e),
            }
        }
        Ok(out)
    }

    fn stuck(&self) -> Option<f64> {
        self.stuck
    }

    fn has_grad(&self) -> bool {
        true
    }

    fn has_hess(&self) -> bool {
        true
    }

    fn has_scores(&self) -> bool {
        self.eval.has_scores()
    }

    fn eval_obs_values(&mut self, b: &[f64]) -> Result<Option<Vec<f64>>, E> {
        self.eval.eval_obs_values(b)
    }

    fn scores(&mut self, b: &[f64]) -> Result<Option<(usize, Vec<f64>)>, E> {
        let (mut n_obs, mut scores) = (0, Vec::new());
        for (i, step) in std::mem::take(&mut self.steps).into_iter().enumerate() {
            let above = self.eval.eval_obs_values(&self.point(b, &[(i, step)]))?;
            let below = self.eval.eval_obs_values(&self.point(b, &[(i, -step)]))?;
            let Some((above, below)) = above.zip(below) else {
                return Ok(None);
            };
            n_obs = above.len();
            scores.resize(n_obs * b.len(), 0.0);
            for (n, (a, z)) in above.iter().zip(&below).enumerate() {
                for &(j, x) in &self.free[i] {
                    scores[n * b.len() + j] += x * (a - z) / (2.0 * step);
                }
            }
        }
        Ok((n_obs > 0).then_some((n_obs, scores)))
    }

    fn compute_opg(&self, scores: &[f64], n_obs: usize) -> Vec<f64> {
        self.eval.compute_opg(scores, n_obs)
    }

    fn check_cancel(&self) -> Result<(), E> {
        self.eval.check_cancel()
    }
}

/// The values of the observations under a move of the equations, or none if one is missing.
pub type ObsValues = Option<Vec<f64>>;

/// The derivatives of the likelihood of each observation by the equations of `lf` or `lf0`.
pub struct EquationDerivatives {
    /// By equation; missing behind a missing pair value.
    pub slopes: Vec<Vec<f64>>,
    /// By pair `(i, j)`, `j <= i`; pairs behind a missing value are left out.
    pub curves: Vec<(usize, usize, Vec<f64>)>,
    /// Whether a pair value was missing.
    pub gap: bool,
}

/// The steps of `lf` and `lf0` from one call to the next.
#[derive(Default)]
pub struct EquationSteps {
    scale: Vec<f64>,
}

impl EquationSteps {
    /// Derivatives where the equations have the weighted means `means` and the observations the values
    /// `own`. `run` gives their values after a move of each equation, `total` adds them up.
    pub fn derivatives<E>(
        &mut self,
        means: &[f64],
        own: &[f64],
        pairs: bool,
        run: impl FnMut(&[f64]) -> Result<ObsValues, E>,
        total: impl Fn(&[f64]) -> f64,
    ) -> Result<EquationDerivatives, Stop<E>> {
        let k = means.len();
        self.scale.resize(k, 1.0);
        let mut moves = Moves {
            k,
            run,
            total,
            kept: Vec::new(),
        };
        let f0 = (moves.total)(own);
        let mut values = ValueOnly {
            eval: &mut moves,
            means: Some(means),
            free: (0..k).map(|i| vec![(i, 1.0)]).collect(),
            scale: self.scale.clone(),
            steps: Vec::new(),
            first: false,
            stuck: None,
            error: PhantomData,
        };
        let found = values.derivatives(&vec![0.0; k], f0, pairs)?;
        let steps = values.steps;
        self.scale = values.scale;
        let at = |i: usize, j: usize, sign: f64| {
            let mut by = vec![0.0; k];
            (by[i], by[j]) = (sign * steps[i], sign * steps[j]);
            let mut kept = moves.kept.iter().rev();
            kept.find(|(moved, _)| *moved == by).map(|(_, v)| &v[..])
        };
        let mut out = EquationDerivatives {
            slopes: vec![vec![f64::NAN; own.len()]; k],
            curves: Vec::new(),
            gap: found.gap,
        };
        for i in (0..k).filter(|&i| !found.grad[i].is_nan()) {
            let h = steps[i];
            let both = |i: usize| at(i, i, 1.0).zip(at(i, i, -1.0)).ok_or(Stop::Flat);
            let (above, below) = both(i)?;
            let slopes = above.iter().zip(below).map(|(a, z)| (a - z) / (2.0 * h));
            out.slopes[i] = slopes.collect();
            if !pairs {
                continue;
            }
            let curve = (0..own.len()).map(|n| (above[n] - 2.0 * own[n] + below[n]) / (h * h));
            out.curves.push((i, i, curve.collect()));
            for (j, step) in steps.iter().enumerate().take(i) {
                let Some((a, z)) = at(i, j, 1.0).zip(at(i, j, -1.0)) else {
                    break;
                };
                let (p, q) = both(j)?;
                let area = 2.0 * h * step;
                let single = |n: usize| 2.0 * own[n] - below[n] - above[n] - q[n] - p[n];
                let curve = (0..own.len()).map(|n| (a[n] + z[n] + single(n)) / area);
                out.curves.push((i, j, curve.collect()));
            }
        }
        Ok(out)
    }
}

/// `lf` as an evaluator whose parameters are moves of the equations. It keeps the values of the
/// observations that the derivatives need.
struct Moves<Run, Total> {
    k: usize,
    run: Run,
    total: Total,
    kept: Vec<(Vec<f64>, Vec<f64>)>,
}

impl<E, Run, Total> OptEvaluator<E> for Moves<Run, Total>
where
    Run: FnMut(&[f64]) -> Result<ObsValues, E>,
    Total: Fn(&[f64]) -> f64,
{
    fn dim(&self) -> usize {
        self.k
    }

    fn eval(&mut self, moved: &[f64], _: u8) -> Result<EvalOutput, E> {
        let values = (self.run)(moved)?;
        let value = values.as_ref().map(|v| (self.total)(v));
        if let Some(values) = values {
            // A search ends with its last run on each side or, below, with its first one
            let side = |by: &[f64]| -> Vec<bool> {
                by.iter().flat_map(|x| [*x > 0.0, *x < 0.0]).collect()
            };
            let mut same = (0..self.kept.len()).filter(|&n| side(&self.kept[n].0) == side(moved));
            if let (Some(_), Some(last)) = (same.next(), same.next()) {
                self.kept.remove(last);
            }
            self.kept.push((moved.to_vec(), values));
        }
        Ok(EvalOutput {
            value,
            grad: None,
            hess: None,
            scores: None,
            opg: None,
        })
    }

    fn has_grad(&self) -> bool {
        false
    }

    fn has_hess(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use crate::opt_core::{ConstraintSystem, TechniqueSchedule, optimize_derivative};

    use super::*;

    /// `f` as an evaluator that notes the points it is run at.
    struct Noted<F> {
        k: usize,
        f: F,
        points: Vec<Vec<f64>>,
    }

    impl<F: Fn(&[f64], usize) -> f64> OptEvaluator<()> for Noted<F> {
        fn dim(&self) -> usize {
            self.k
        }
        fn eval(&mut self, b: &[f64], _: u8) -> Result<EvalOutput, ()> {
            self.points.push(b.to_vec());
            Ok(EvalOutput {
                value: Some((self.f)(b, self.points.len())),
                grad: None,
                hess: None,
                scores: None,
                opg: None,
            })
        }
        fn has_grad(&self) -> bool {
            false
        }
        fn has_hess(&self) -> bool {
            false
        }
    }

    /// `noted` as an `lf0` program with one observation and an equation for each parameter.
    struct Equations<'a, F> {
        noted: &'a mut Noted<F>,
        steps: EquationSteps,
    }

    impl<F: Fn(&[f64], usize) -> f64> OptEvaluator<()> for Equations<'_, F> {
        fn dim(&self) -> usize {
            self.noted.k
        }
        fn eval(&mut self, b: &[f64], todo: u8) -> Result<EvalOutput, ()> {
            let mut out = self.noted.eval(b, 0)?;
            let Some(own) = out.value.filter(|v| todo > 0 && v.is_finite()) else {
                return Ok(out);
            };
            let run = |by: &[f64]| {
                let at: Vec<f64> = b.iter().zip(by).map(|(x, d)| x + d).collect();
                let value = self.noted.eval(&at, 0)?.value;
                Ok(value.filter(|v| v.is_finite()).map(|v| vec![v]))
            };
            let found = self.steps.derivatives(b, &[own], todo > 1, run, |v| v[0]);
            let found = found.map_err(|_: Stop<()>| ())?;
            out.grad = Some(found.slopes.concat());
            let mut hess = vec![0.0; b.len().pow(2)];
            for (i, j, curve) in &found.curves {
                (hess[i * b.len() + j], hess[j * b.len() + i]) = (curve[0], curve[0]);
            }
            out.hess = (todo > 1).then_some(hess);
            out.value = out.value.filter(|_| !found.gap);
            Ok(out)
        }
        fn has_grad(&self) -> bool {
            true
        }
        fn has_hess(&self) -> bool {
            true
        }
    }

    fn equations<F>(noted: &mut Noted<F>) -> Equations<'_, F> {
        Equations {
            noted,
            steps: EquationSteps::default(),
        }
    }

    /// The first call of Stata at `b = 2`, `f = -100` for changes that are given by the number of the
    /// run (then `50 (b - 1)^2 - 50`), as distances from `b`.
    #[test]
    fn steps_follow_the_recorded_search() {
        const M: f64 = f64::NAN;
        let cases: [(&[f64], &[f64]); 10] = [
            (&[0.05], &[-2.001e-3, 2.001e-3]),
            (
                &[0.0],
                &[
                    -2.001e-3,
                    -4.002e-3,
                    -2.001e-3,
                    -1.80086121e-3,
                    -5.50160708e-4,
                ],
            ),
            (
                &[1e-9, 1e-6],
                &[-2.001e-3, -4.002e-3, -8.004e-3, -4.002e-3, -3.7629602e-3],
            ),
            (
                &[50.0, 20.0, 10.0],
                &[-2.001e-3, -2.2011202e-6, -1.1005601e-6, -5.5028005e-7],
            ),
            (
                &[50.0, 1e-6],
                &[
                    -2.001e-3,
                    -2.2011202e-6,
                    -0.12092956,
                    -7.5823814e-4,
                    7.5823814e-4,
                ],
            ),
            (&[M], &[-2.001e-3, -1.0005e-3, 1.0005e-3, -5.5e-8, 5.5e-8]),
            (&[1e15, 0.05], &[-2.001e-3, -1.0005e-3, 1.0005e-3]),
            // A missing value after some pairs: back to one of them
            (
                &[M, 1e-7, 2e-7, 3e-7, 5e-7, 2e-7, 6.7e-7, M],
                &[
                    -2.0010001e-3,
                    -1.0005e-3,
                    1.0005e-3,
                    -0.0366850011,
                    0.0366850011,
                    -10.0461874,
                    10.0461874,
                    -27366.4707,
                    -0.0366850011,
                    0.0366850011,
                ],
            ),
            (
                &[M, 3.0, 5.0, 3.5, 3.8, M],
                &[
                    -2.0010001e-3,
                    -1.0005e-3,
                    1.0005e-3,
                    -1.37568756e-9,
                    1.37568756e-9,
                    -6.87843782e-10,
                    -1.37568756e-9,
                    1.37568756e-9,
                ],
            ),
            (
                &[M, 2e-9, 2e-9, M],
                &[
                    -2.0010001e-3,
                    -1.0005e-3,
                    1.0005e-3,
                    -2.7513845,
                    -1.0005e-3,
                    1.0005e-3,
                ],
            ),
        ];
        for (changes, expected) in cases {
            let f = |b: &[f64], run: usize| {
                let own = 50.0 * ((b[0] - 1.0).powi(2) - 1.0);
                -100.0 - changes.get(run.wrapping_sub(2)).copied().unwrap_or(own)
            };
            let mut noted = Noted {
                k: 1,
                f,
                points: Vec::new(),
            };
            ValueOnly::new(&mut noted, &OptConfig::default())
                .eval(&[2.0], 2)
                .unwrap();
            for (n, want) in expected.iter().enumerate() {
                let got = noted.points[n + 1][0] - 2.0;
                assert!(
                    (got / want - 1.0).abs() < 1e-5,
                    "{changes:?} {n}: {got} {want}"
                );
            }
        }
    }

    /// Both calls of a fit with one iteration in Stata (without the trial between them), digit for
    /// digit: rounding the steps between two trials or between the calls moves the points, and
    /// another order of adding up the values changes the cross derivative.
    #[test]
    fn recorded_calls_are_met_exactly() {
        const SECOND: usize = 9;
        let runs = [
            (-0.0472447383956539, -0.1452708682881709, -8.028828271723953),
            (
                -0.04729298313509999,
                -0.1452708682881709,
                -8.028889461639794,
            ),
            (
                -0.050726785398416456,
                -0.1452708682881709,
                -8.03325061058405,
            ),
            (
                -0.043762691392891344,
                -0.1452708682881709,
                -8.024418057515184,
            ),
            (
                -0.0472447383956539,
                -0.14541713916329144,
                -8.028977442591566,
            ),
            (-0.0472447383956539, -0.1496013711111661, -8.033253691783456),
            (-0.0472447383956539, -0.14094036546517572, -8.02442160491915),
            (
                -0.043762691392891344,
                -0.14094036546517572,
                -8.020015914414694,
            ),
            (
                -0.050726785398416456,
                -0.1496013711111661,
                -8.037680554347867,
            ),
            (1.0103080422928998, 0.5572163405355348, -7.0),
            (0.9373172448328206, 0.5572163405355348, -7.002663828260784),
            (1.0102974930174697, 0.5572163405355348, -7.0000000000556435),
            (1.0102869437420396, 0.5572163405355348, -7.000000000222576),
            (1.0102658451911795, 0.5572163405355348, -7.0000000008903),
            (1.010223648089459, 0.5572163405355348, -7.000000003561196),
            (1.0101392538860183, 0.5572163405355348, -7.0000000142447725),
            (1.0099704654791368, 0.5572163405355348, -7.00000005697907),
            (1.0096328886653738, 0.5572163405355348, -7.000000227916246),
            (1.0109831959204258, 0.5572163405355348, -7.000000227916175),
            (1.0103080422928998, 0.5406897588160171, -7.0001365639537765),
            (1.0103080422928998, 0.5571697489264005, -7.000000001085395),
            (1.0103080422928998, 0.5407361777957811, -7.000135797884069),
            (1.0103080422928998, 0.5571002880511622, -7.000000006734105),
            (1.0103080422928998, 0.5524618614923491, -7.000011302536094),
            (1.0103080422928998, 0.5569353357765174, -7.000000039481874),
            (1.0103080422928998, 0.5552486277643873, -7.000001935947027),
            (1.0103080422928998, 0.5565998729194797, -7.000000190016239),
            (1.0103080422928998, 0.55783280815159, -7.000000190016082),
            (1.0109831959204258, 0.55783280815159, -7.000000542795361),
            (1.0096328886653738, 0.5565998729194797, -7.00000054279559),
        ];
        let mut noted = Noted {
            k: 2,
            f: |_: &[f64], run: usize| runs[run - 1].2,
            points: Vec::new(),
        };
        let cfg = OptConfig::default();
        let mut values = ValueOnly::new(&mut noted, &cfg);
        values.eval(&[runs[0].0, runs[0].1], 2).unwrap();
        let out = values.eval(&[runs[SECOND].0, runs[SECOND].1], 2);
        let hess = out.unwrap().hess.unwrap();
        assert_eq!(noted.points, runs.map(|(x, y, _)| vec![x, y]));
        // From `e(V)`
        for (got, want) in hess.iter().zip([
            -0.9999999998611472,
            -0.2999999992475238,
            -0.2999999992475238,
            -0.9999999987449911,
        ]) {
            assert!((got / want - 1.0).abs() < 1e-14, "{hess:?}");
        }
    }

    /// At a maximum the first call still takes large steps, but only without equations.
    #[test]
    fn only_the_first_call_takes_large_steps() {
        let f = |b: &[f64], _: usize| {
            -100.0 - 50.0 * (b[0] - 1.0).powi(2) - 500.0 * (b[0] - 1.0).powi(4)
        };
        for by_equation in [false, true] {
            let mut noted = Noted {
                k: 1,
                f,
                points: Vec::new(),
            };
            let twice = |values: &mut dyn OptEvaluator<()>| {
                [(); 2].map(|()| values.eval(&[1.0], 2).unwrap().hess.unwrap()[0])
            };
            let [first, second] = if by_equation {
                twice(&mut equations(&mut noted))
            } else {
                twice(&mut ValueOnly::new(&mut noted, &OptConfig::default()))
            };
            let bias = if by_equation { 0.0 } else { 0.3209 };
            assert!((first + 100.0 + bias).abs() < 1e-3, "{first}");
            assert!((second + 100.0).abs() < 1e-3, "{second}");
            let (step, unit) = (
                1.0 - noted.points[1][0],
                if by_equation { 1e-4 } else { 1e-3 },
            );
            assert!((step / ((1.0 + unit) * unit) - 1.0).abs() < 1e-6, "{step}");
        }
    }

    #[test]
    fn a_parameter_without_effect_is_an_error_unless_it_is_constrained() {
        let f = |b: &[f64], _: usize| -100.0 - (b[0] - 1.0).powi(2);
        let mut noted = Noted {
            k: 2,
            f,
            points: Vec::new(),
        };
        let cfg = OptConfig::default();
        let mut values = ValueOnly::new(&mut noted, &cfg);
        assert_eq!(values.eval(&[2.0, 0.0], 2).unwrap().value, None);
        assert_eq!(values.stuck(), Some(-101.0));
        noted.points.clear();
        let zero = OptConfig {
            constraints: ConstraintSystem::from_cns_matrix(&[0.0, 1.0, 0.0], 1, 2).ok(),
            ..OptConfig::default()
        };
        let out = ValueOnly::new(&mut noted, &zero)
            .eval(&[2.0, 0.0], 2)
            .unwrap();
        assert!((out.grad.unwrap()[0] + 2.0).abs() < 1e-7);
        assert!(noted.points.iter().all(|b| b[1] == 0.0));
    }

    /// Return code or iterations, `c` for converged and the rank.
    fn ending(
        f: impl Fn(&[f64], usize) -> f64,
        b0: &[f64],
        technique: &str,
        max_iter: usize,
        by_equation: bool,
        ignore_nrtol: bool,
    ) -> String {
        let mut noted = Noted {
            k: b0.len(),
            f,
            points: Vec::new(),
        };
        let cfg = OptConfig {
            schedule: TechniqueSchedule::parse(technique).unwrap(),
            max_iter,
            ignore_nrtol,
            ..OptConfig::default()
        };
        let res = if by_equation {
            optimize_derivative(&mut equations(&mut noted), b0, &cfg)
        } else {
            optimize_derivative(&mut noted, b0, &cfg)
        };
        let Ok(res) = res else {
            return "430".into();
        };
        if res.return_code != 0 {
            return res.return_code.to_string();
        }
        assert_eq!(res.ilog.len(), res.iterations + 1);
        let converged = if res.converged { "c" } else { "" };
        format!("{}{converged} {}", res.iterations, res.rank_oim)
    }

    /// How Stata ends fits where the value is missing if both parameters are above some point, by
    /// default and with `nonrtolerance`.
    #[test]
    fn a_missing_pair_value_ends_the_fit_as_in_stata() {
        // This point, the start and the second coordinate of the maximum, whose first one is 1
        let at_maximum = ([1.00001, 1e-5], [0.0, -1.0], 0.0);
        let at_start = ([0.0, 0.0], [0.0, 0.0], 1.0);
        // Only the first, large steps reach it
        let near_start = ([0.003, -0.997], [0.0, -1.0], -2.0);
        let (d0, lf0) = (false, true);
        let cases = [
            (d0, at_maximum, "nr", 0, "0 2", "0 2"),
            (d0, at_maximum, "nr", 1, "1 0", "1 0"),
            (d0, at_maximum, "nr", 2, "430", "2c 0"),
            (d0, at_maximum, "nr", 9, "430", "2c 0"),
            (d0, at_maximum, "bfgs", 1, "1 0", "1 0"),
            (d0, at_maximum, "bfgs", 2, "430", "2c 0"),
            (d0, at_maximum, "dfp", 9, "430", "2c 0"),
            (d0, at_maximum, "nr 1 bfgs 5", 1, "1 0", "1 0"),
            (d0, at_maximum, "nr 1 bfgs 5", 2, "430", "2c 0"),
            (d0, at_maximum, "bfgs 1 nr 5", 1, "1 0", "1 0"),
            (d0, at_maximum, "bfgs 1 nr 5", 2, "430", "2c 0"),
            (lf0, at_maximum, "bfgs", 1, "1 2", "1 2"),
            (lf0, at_maximum, "bfgs", 9, "2c 2", "2c 2"),
            (lf0, at_maximum, "nr", 9, "430", "430"),
            // No step leads anywhere
            (d0, at_start, "nr", 0, "0 0", "0 0"),
            (d0, at_start, "nr", 1, "430", "1c 0"),
            (d0, at_start, "nr", 9, "430", "1c 0"),
            (d0, at_start, "bfgs", 1, "1 0", "1c 0"),
            (d0, at_start, "bfgs", 10, "10 0", "1c 0"),
            (d0, at_start, "dfp", 11, "430", "1c 0"),
            (d0, at_start, "nr 1 bfgs 5", 1, "430", "430"),
            (d0, at_start, "bfgs 1 nr 5", 1, "430", "1c 0"),
            (d0, at_start, "bfgs 3 nr 5", 2, "2 0", "1c 0"),
            (d0, at_start, "bfgs 3 nr 5", 3, "430", "1c 0"),
            (lf0, at_start, "nr", 0, "1400", "1400"),
            (lf0, at_start, "bfgs", 0, "0 2", "0 2"),
            (lf0, at_start, "bfgs", 3, "3 2", "1c 2"),
            (lf0, at_start, "bfgs", 20, "430", "1c 2"),
            (lf0, at_start, "bfgs 1 nr 5", 1, "430", "430"),
            (d0, near_start, "nr", 0, "0 0", "0 0"),
            (d0, near_start, "nr", 1, "1 2", "1c 2"),
            (d0, near_start, "nr", 9, "3c 2", "1c 2"),
            (d0, near_start, "bfgs", 0, "0 2", "0 2"),
            (d0, near_start, "nr 1 bfgs 5", 9, "430", "430"),
        ];
        for (by_equation, (gap, b0, top), technique, max_iter, strict, loose) in cases {
            let f = |b: &[f64], _: usize| {
                let missing = b[0] > gap[0] && b[1] > gap[1];
                let value = -100.0 - 0.5 * (b[0] - 1.0).powi(2) - 0.5 * (b[1] - top).powi(2);
                if missing { f64::NAN } else { value }
            };
            let end = |loose| ending(f, &b0, technique, max_iter, by_equation, loose);
            let case = format!("{by_equation} {gap:?} {technique} {max_iter}");
            assert_eq!((&*end(false), &*end(true)), (strict, loose), "{case}");
        }
    }

    /// Once the value hardly changes, a missing Hessian is an error in the last iteration, too.
    #[test]
    fn a_small_change_without_a_hessian_is_an_error() {
        let f = |b: &[f64], _: usize| {
            let t = b[0] - 1.0;
            let missing = t > 1.5e-3 && b[1] > 1.5e-3;
            let value = -100.0 - ((-t).exp() + t - 1.0) - 0.5 * b[1].powi(2);
            if missing { f64::NAN } else { value }
        };
        for (max_iter, loose, want) in [
            (3, false, "3 2"),
            (4, false, "430"),
            (9, false, "430"),
            (4, true, "4c 0"),
        ] {
            let got = ending(f, &[-0.5, -1.0], "nr", max_iter, false, loose);
            assert_eq!(got, want, "{max_iter} {loose}");
        }
    }

    /// The step of 1e39 is missing in Stata, whose evaluator then runs without the parameter, and an
    /// eighth of it comes back.
    #[test]
    fn steps_beyond_single_precision_are_halved() {
        let fit = |start: f64| {
            let f = |b: &[f64], _: usize| -100.0 - 1e4 * ((b[0] - 1.005 * start) / start).powi(2);
            let mut noted = Noted {
                k: 1,
                f,
                points: Vec::new(),
            };
            let out = ValueOnly::new(&mut noted, &OptConfig::default()).eval(&[start], 2);
            let steps: Vec<f64> = noted.points.iter().map(|b| start - b[0]).collect();
            (out.unwrap().grad.map(|g| g[0]), steps)
        };
        let (slope, steps) = fit(1e42);
        assert!((slope.unwrap() / 1e-40 - 1.0).abs() < 1e-3);
        assert_eq!(steps.len(), 8);
        assert!(steps[1..4].iter().all(|x| x.is_nan()));
        assert!((steps[4] / 1.25e38 - 1.0).abs() < 1e-3);
        // 50 halvings are not enough
        let (slope, steps) = fit(1e60);
        assert!(slope.is_none() && steps.len() == 52);
    }

    #[test]
    fn constraints_leave_directions() {
        // b0 = b2, 2 b1 + b4 = 1, b5 = 0 for six parameters
        let rows = [
            [1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0],
            [0.0, 2.0, 0.0, 0.0, 1.0, 0.0, 1.0],
            [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        ];
        let c = ConstraintSystem::from_cns_matrix(&rows.concat(), 3, 6).unwrap();
        let cfg = OptConfig {
            constraints: Some(c),
            ..OptConfig::default()
        };
        let mut noted = Noted {
            k: 6,
            f: |_: &[f64], _: usize| -1.0,
            points: Vec::new(),
        };
        let (half, fifth) = (0.5f64.sqrt(), 0.2f64.sqrt());
        let expected = [
            vec![(3, 1.0)],
            vec![(0, half), (2, half)],
            vec![(1, -fifth), (4, 2.0 * fifth)],
        ];
        let free = ValueOnly::new(&mut noted, &cfg).free;
        assert_eq!(free.len(), 3, "{free:?}");
        for (got, want) in free.iter().zip(&expected) {
            assert_eq!(got.len(), want.len(), "{free:?}");
            for (g, w) in got.iter().zip(want) {
                assert!(g.0 == w.0 && (g.1 - w.1).abs() < 1e-12, "{free:?}");
            }
        }
    }

    /// The first two parameters have no pair value: what is left of the derivatives by them and by the
    /// third one, and of the value. A gradient alone does not need the pair.
    #[test]
    fn a_missing_pair_value_leaves_a_part_for_equations_only() {
        let f = |b: &[f64], _: usize| {
            let value = -100.0 - 0.5 * (b[0].powi(2) + b[1].powi(2) + b[2].powi(2));
            if b[0] > 0.0 && b[1] > 0.0 {
                f64::NAN
            } else {
                value
            }
        };
        let near = |got: &[f64], want: &[f64]| {
            let same = |(g, w): (&f64, &f64)| g.is_nan() && w.is_nan() || (g - w).abs() < 1e-3;
            assert!(got.iter().zip(want).all(same), "{got:?} {want:?}");
        };
        for by_equation in [false, true] {
            let mut noted = Noted {
                k: 3,
                f,
                points: Vec::new(),
            };
            let calls = |values: &mut dyn OptEvaluator<()>| {
                [1, 2].map(|todo| values.eval(&[0.0; 3], todo).unwrap())
            };
            let [slopes, out] = if by_equation {
                calls(&mut equations(&mut noted))
            } else {
                calls(&mut ValueOnly::new(&mut noted, &OptConfig::default()))
            };
            assert!(slopes.value.is_some() && slopes.hess.is_none());
            near(&slopes.grad.unwrap(), &[0.0; 3]);
            let gap = if by_equation { 0.0 } else { f64::NAN };
            assert_eq!(out.value.is_none(), by_equation);
            let last = if by_equation { f64::NAN } else { 0.0 };
            near(&out.grad.unwrap(), &[0.0, 0.0, last]);
            let curves = [-1.0, gap, gap, gap, -1.0, gap, gap, gap, gap];
            near(&out.hess.unwrap(), &curves);
        }
    }

    /// `lf` with two equations and three observations. The means of the equations set the first steps,
    /// the second call goes on with the steps of the first, and every observation has derivatives.
    #[test]
    fn equations_move_in_all_observations() {
        let at = [[1.0, -1.0, 0.0], [2.0, 0.0, -2.0]];
        let value = |by: &[f64]| -> Vec<f64> {
            let form = |a: f64, b: f64| -40.0 - 2.0 * a * a - b * b - 0.5 * a * b;
            let one = |n: usize| form(at[0][n] + by[0], at[1][n] + by[1]);
            (0..3).map(one).collect()
        };
        let own = value(&[0.0; 2]);
        let mut steps = EquationSteps::default();
        let mut call = |blocked: bool| {
            let mut runs = Vec::new();
            let run = |by: &[f64]| -> Result<ObsValues, ()> {
                runs.push(by.to_vec());
                let missing = blocked && by.iter().all(|x| *x > 0.0);
                Ok((!missing).then(|| value(by)))
            };
            let total = |v: &[f64]| v.iter().sum();
            let out = steps.derivatives(&[3.0, -1.0], &own, true, run, total);
            (out.unwrap(), runs)
        };
        let ((first, tried), (second, runs)) = (call(false), call(false));
        assert_eq!(tried[0], [-single(3.0001 * 1e-4), 0.0]);
        assert!(tried.len() > 6 && runs.len() == 6, "{tried:?} {runs:?}");
        assert!(tried.contains(&runs[0]) && runs[2][1] == -runs[3][1]);
        for out in [&first, &second] {
            for (n, (a, b)) in at[0].iter().zip(at[1]).enumerate() {
                assert!((out.slopes[0][n] + 4.0 * a + 0.5 * b).abs() < 1e-6);
                assert!((out.slopes[1][n] + 2.0 * b + 0.5 * a).abs() < 1e-6);
            }
            let pairs: Vec<_> = out.curves.iter().map(|(i, j, _)| (*i, *j)).collect();
            assert!(pairs == [(0, 0), (1, 1), (1, 0)] && !out.gap);
            for ((_, _, curve), want) in out.curves.iter().zip([-4.0, -2.0, -0.5]) {
                assert!(curve.iter().all(|x| (x - want).abs() < 1e-5), "{curve:?}");
            }
        }
        let (left, _) = call(true);
        assert!(left.gap && left.curves.len() == 2 && !left.slopes[1][0].is_nan());
    }

    #[test]
    fn derivatives_of_a_quadratic_form() {
        let f = |b: &[f64], _: usize| {
            -300.0 - 40.0 * b[0].powi(2) - 3.0 * b[0] * b[1] - 0.5 * b[1].powi(2)
                + 7.0 * b[2] * b[1]
                - 90.0 * b[2].powi(2)
        };
        let mut noted = Noted {
            k: 3,
            f,
            points: Vec::new(),
        };
        let cfg = OptConfig::default();
        let mut values = ValueOnly::new(&mut noted, &cfg);
        // Later calls take small steps, which are only exact enough near the maximum.
        for (b, slope) in [
            ([0.3, -2.0, 0.1], [-18.0, 1.8, -32.0]),
            ([0.0; 3], [0.0; 3]),
        ] {
            let out = values.eval(&b, 2).unwrap();
            let (grad, hess) = (out.grad.unwrap(), out.hess.unwrap());
            for (got, want) in grad.iter().zip(slope) {
                assert!((got - want).abs() < 1e-5, "{grad:?}");
            }
            let curves = [-80.0, -3.0, 0.0, -3.0, -1.0, 7.0, 0.0, 7.0, -180.0];
            for (got, want) in hess.iter().zip(curves) {
                assert!((got - want).abs() < 1e-4, "{hess:?}");
            }
        }
        // The centre and 12 values, and at most 10 for the search
        assert!(
            noted.points.len() <= 2 * (13 + 10),
            "{}",
            noted.points.len()
        );
    }
}
