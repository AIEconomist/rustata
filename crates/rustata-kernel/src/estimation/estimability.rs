//! Estimability of linear functionals of `e(b)` (`margins`), fixed at estimation time.
//!
//! Black-box Stata 19.5 (`estimtolerance()`): with `z` a margin's average prediction design row
//! over the `e(b)` columns (base and omitted columns at their actual values) and `H = G X'X`
//! (`X` the fitted design over `e(sample)`, `G` its generalized inverse that is zero on the
//! omitted columns), the margin is not estimable when
//! `mreldif(z, zH) = max_j |z_j - (zH)_j| / (|(zH)_j| + 1)` exceeds the tolerance. `zH` equals
//! `z` on the active columns; on an omitted column `j` it is `z_A a_j`, `a_j` the coefficients
//! of column `j` on the active columns over `e(sample)` ([`DesignAliases`]).
//!
//! The coefficients describe the FITTED design, so they are computed when the estimation is
//! posted and stored with it (and with `estimates store`): a later `replace x2 = 3*x` after
//! `regress y x x2` (`x2 = 2x` omitted) leaves `margins, at(x=3 x2=6)` estimable and makes
//! `at(x=3 x2=9)` not estimable, as in Stata.
//!
//! They are computed in a scale- and offset-stable way: continuous columns are centered at
//! their exact `e(sample)` means before any cross-product is formed (indicator columns are
//! centered algebraically, which never cancels catastrophically), the constant is solved for
//! last, and the centered cross-products are equilibrated to unit diagonal before the solve.
//! So `x = 1e6 + mod(_n,7)` with `i.g` has a centered condition number near 1, and the base
//! level `0b.g = _cons - 1.g` is recovered to rounding (`margins` is estimable, `7.44`), where
//! uncentered normal equations square a condition number of ~1e6.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use faer::traits::pulp::{Arch, Simd, WithSimd};
use serde::{Deserialize, Serialize};

use crate::dataset::{ColumnData, StataDataset, StataNum};
use crate::estimation::factor::{FittedColumnSpec, FittedComponent, FittedDesignSpec};
use crate::estimation::tiled_sums::{FEW_COLUMNS, OuterSums};

/// Smallest equilibrated pivot of the active block accepted by the solve; below it the active
/// columns are numerically dependent and no alias structure is formed.
const PIVOT_TOL: f64 = 1e-13;

/// O(1) CoW snapshot of the estimation-time columns and `e(sample)` mask referenced by a fitted
/// design so [`DesignAliases`] can be computed lazily when `margins` or `estimates save` actually
/// needs it, while staying 100% immune to later dataset mutations (e.g. `replace x2 = 3*x`).
#[derive(Debug, Clone)]
pub struct DesignAliasSnapshot {
    pub n_obs: usize,
    pub columns: Vec<(String, Arc<ColumnData>)>,
    pub esample: Arc<Vec<bool>>,
    /// Estimation weights used by Stata's weighted `H = G X' W X` projection (present for
    /// weighted fits whose estimator posts a weighted `e(H)` such as `regress`, `areg`, `logit`,
    /// `probit`, `poisson`, `glm`, `mlogit`; `None` for unweighted fits and estimators such as
    /// `reghdfe`/`ivregress`/`ivreg2` whose `H` projection is unweighted).
    pub weights: Option<Arc<Vec<f64>>>,
}

/// Whether `e_cmd` forms Stata's `margins` estimability projection `H = G X' W X` with the
/// model's estimation weights (black-box StataNow/SE 19.5 verified: `regress`, `areg`, `logit`,
/// `probit`, `poisson`, `glm`, `mlogit` use weighted `H`, whereas `reghdfe`, `ivregress`,
/// `ivreg2` form unweighted `H`).
#[must_use]
pub fn uses_weighted_alias_projection(e_cmd: &str) -> bool {
    matches!(
        e_cmd,
        "regress"
            | "areg"
            | "logit"
            | "logistic"
            | "probit"
            | "poisson"
            | "glm"
            | "mlogit"
            | "rreg"
            | "xtreg"
    )
}

/// Capture estimation-time row weights for [`DesignAliasSnapshot`] when `e_cmd` uses a weighted
/// `H` projection and `wtype`/`wexp` specify positive weights.
#[must_use]
pub fn capture_weights_for_estimation(
    session: &crate::session::StataSession,
    e_cmd: &str,
    wtype: Option<&str>,
    wexp: Option<&str>,
) -> Option<Arc<Vec<f64>>> {
    if !uses_weighted_alias_projection(e_cmd) {
        return None;
    }
    let wt = wtype?.trim();
    if wt.is_empty() {
        return None;
    }
    let raw = wexp?.trim();
    let rhs = raw.strip_prefix('=').unwrap_or(raw).trim();
    if rhs.is_empty() {
        return None;
    }
    let dataset = session.dataset();
    let n_obs = dataset.n_obs();
    let mut weights = vec![0.0; n_obs];
    if let Some(var) = dataset.variable(rhs)
        && var.storage_type().is_numeric()
    {
        let col = var.data();
        for (row, slot) in weights.iter_mut().enumerate() {
            if let Some(StataNum::Finite(w)) = col.get_num(row)
                && w.is_finite()
                && w > 0.0
            {
                *slot = w;
            }
        }
        return Some(Arc::new(weights));
    }
    let ast = crate::runtime::expr::parse_expr(rhs).ok()?;
    for (row, slot) in weights.iter_mut().enumerate() {
        if let Ok(crate::dataset::StataValue::Numeric(StataNum::Finite(w))) =
            crate::runtime::expr::eval_expr(&ast, session, Some(row))
            && w.is_finite()
            && w > 0.0
        {
            *slot = w;
        }
    }
    Some(Arc::new(weights))
}

impl DesignAliasSnapshot {
    /// Capture O(1) CoW references to every numeric variable referenced by `design`. Returns `None`
    /// when `esample.len() != dataset.n_obs()` or any referenced variable is missing/non-numeric.
    #[must_use]
    pub fn capture(
        design: &FittedDesignSpec,
        dataset: &StataDataset,
        esample: &[bool],
    ) -> Option<Self> {
        if esample.len() != dataset.n_obs() {
            return None;
        }
        let mut seen: HashSet<&str> = HashSet::new();
        let mut columns = Vec::new();
        for col in &design.columns {
            for comp in &col.components {
                let var_name = match comp {
                    FittedComponent::Constant => continue,
                    FittedComponent::Continuous { var, .. }
                    | FittedComponent::FactorLevel { var, .. } => var.as_str(),
                };
                if !seen.insert(var_name) {
                    continue;
                }
                let var = dataset.variable(var_name)?;
                if !var.storage_type().is_numeric() {
                    return None;
                }
                columns.push((var_name.to_string(), var.data_arc()));
            }
        }
        Some(Self {
            n_obs: dataset.n_obs(),
            columns,
            esample: Arc::new(esample.to_vec()),
            weights: None,
        })
    }

    /// Attach estimation-time weights to this snapshot.
    #[must_use]
    pub fn with_weights(mut self, weights: Option<Arc<Vec<f64>>>) -> Self {
        self.weights = weights;
        self
    }

    /// Capture O(K) CoW references to every numeric variable referenced by `design` without
    /// allocating an `e(sample)` mask yet. Used inside deferred `by:` loops so temporary
    /// time-series columns (such as `L.x`) stay pinned before `with_ts_columns` drops them, and
    /// `StataSession::materialize_deferred_esample` attaches the final `e(sample)` mask on exit.
    #[must_use]
    pub(crate) fn capture_columns_deferred(
        design: &FittedDesignSpec,
        dataset: &StataDataset,
    ) -> Option<Self> {
        let mut seen: HashSet<&str> = HashSet::new();
        let mut columns = Vec::new();
        for col in &design.columns {
            for comp in &col.components {
                let var_name = match comp {
                    FittedComponent::Constant => continue,
                    FittedComponent::Continuous { var, .. }
                    | FittedComponent::FactorLevel { var, .. } => var.as_str(),
                };
                if !seen.insert(var_name) {
                    continue;
                }
                let var = dataset.variable(var_name)?;
                if !var.storage_type().is_numeric() {
                    return None;
                }
                columns.push((var_name.to_string(), var.data_arc()));
            }
        }
        Some(Self {
            n_obs: dataset.n_obs(),
            columns,
            esample: Arc::new(Vec::new()),
            weights: None,
        })
    }

    fn column(&self, name: &str) -> Option<&ColumnData> {
        self.columns
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, data)| data.as_ref())
    }
}

/// The alias structure of a fitted design over its estimation sample: every omitted `e(b)`
/// column (base level, empty cell, collinear drop, perfect-prediction drop) as a linear
/// combination of the active columns (see the module docs).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DesignAliases {
    /// Active (non-omitted) `e(b)` columns.
    pub active: Vec<usize>,
    /// Every omitted column with its coefficients on `active` (in `active` order).
    pub omitted: Vec<(usize, Vec<f64>)>,
}

// Every coefficient is finite (non-finite solves yield no alias structure), so equality is
// reflexive.
impl Eq for DesignAliases {}

/// A design variable with the columns that each of its values keeps alive.
struct DesignVar<'a> {
    data: &'a ColumnData,
    /// Levels the design tests this variable for, ascending.
    levels: Vec<i64>,
    /// One bit set of columns per level, then one for every other value: a column is
    /// missing from the set when it tests this variable for a different level.
    alive: Vec<u64>,
}

/// Design columns resolved against the data, evaluated one row at a time: every variable is
/// read once per row, and only the columns whose factor levels match are visited.
struct RowDesign<'a> {
    vars: Vec<DesignVar<'a>>,
    /// The variables whose values multiply each column, in component order.
    factors: Vec<Vec<usize>>,
    /// The bit set of every column.
    all: Vec<u64>,
}

/// Calls `f` with the index of every set bit, ascending.
#[inline]
fn for_each_bit(set: &[u64], mut f: impl FnMut(usize)) {
    for (w, &word) in set.iter().enumerate() {
        let mut rest = word;
        while rest != 0 {
            f(w * 64 + rest.trailing_zeros() as usize);
            rest &= rest - 1;
        }
    }
}

impl<'a> RowDesign<'a> {
    fn resolve(
        columns: &[&FittedColumnSpec],
        lookup: impl Fn(&str) -> Option<&'a ColumnData>,
    ) -> Option<Self> {
        let words = columns.len().div_ceil(64);
        let mut all = vec![0u64; words];
        for j in 0..columns.len() {
            all[j / 64] |= 1 << (j % 64);
        }
        let mut index: HashMap<&str, usize> = HashMap::new();
        let mut vars: Vec<DesignVar<'a>> = Vec::new();
        let mut factors = vec![Vec::new(); columns.len()];
        let mut tests: Vec<(usize, i64, usize)> = Vec::new();
        for (j, col) in columns.iter().enumerate() {
            for comp in &col.components {
                let (name, level) = match comp {
                    FittedComponent::Constant => continue,
                    FittedComponent::Continuous { var, .. } => (var.as_str(), None),
                    FittedComponent::FactorLevel { var, level, .. } => (var.as_str(), Some(*level)),
                };
                let v = match index.get(name) {
                    Some(&v) => v,
                    None => {
                        vars.push(DesignVar {
                            data: lookup(name)?,
                            levels: Vec::new(),
                            alive: Vec::new(),
                        });
                        index.insert(name, vars.len() - 1);
                        vars.len() - 1
                    }
                };
                match level {
                    Some(level) => {
                        vars[v].levels.push(level);
                        tests.push((v, level, j));
                    }
                    None => factors[j].push(v),
                }
            }
        }
        for var in &mut vars {
            var.levels.sort_unstable();
            var.levels.dedup();
            var.alive = all.repeat(var.levels.len() + 1);
        }
        for (v, level, j) in tests {
            let DesignVar { levels, alive, .. } = &mut vars[v];
            for (q, set) in alive.chunks_exact_mut(words).enumerate() {
                if levels.get(q) != Some(&level) {
                    set[j / 64] &= !(1 << (j % 64));
                }
            }
        }
        Some(Self { vars, factors, all })
    }

    /// Reads `row`: the value of every variable and the columns whose level tests all match.
    /// `false` on a missing value.
    #[inline]
    fn load(&self, row: usize, values: &mut [f64], alive: &mut [u64]) -> bool {
        alive.copy_from_slice(&self.all);
        for (var, value) in self.vars.iter().zip(values) {
            let Some(x) = finite_at(var.data, row) else {
                return false;
            };
            *value = x;
            if var.levels.is_empty() {
                continue;
            }
            let other = var.levels.len();
            let q = if x >= 0.0 && x.fract() == 0.0 {
                var.levels.binary_search(&(x as i64)).unwrap_or(other)
            } else {
                other
            };
            for (word, set) in alive.iter_mut().zip(&var.alive[q * self.all.len()..]) {
                *word &= set;
            }
        }
        true
    }

    /// Value of column `j` on a loaded row where its level tests match.
    #[inline]
    fn value(&self, j: usize, values: &[f64]) -> f64 {
        self.factors[j].iter().fold(1.0, |acc, &v| acc * values[v])
    }
}

/// Weighted sums over the sample rows without missing design variables.
struct Moments {
    w_sum: f64,
    mean: Vec<f64>,
    /// Upper triangle of `sum w y y'` and `sum w y`, where `y` is the column less its mean for
    /// the columns that are shifted, else the column itself.
    s: Vec<f64>,
    t: Vec<f64>,
}

/// Accumulates [`Moments`] over `rows` (row, weight). With `center`, continuous columns are
/// shifted to their exact means before accumulating, which takes a first pass over the rows;
/// indicator columns stay sparse and are centered algebraically by the caller.
fn moments(
    design: &RowDesign<'_>,
    rows: impl Iterator<Item = (usize, f64)> + Clone,
    center: bool,
) -> Option<Moments> {
    let m = design.factors.len();
    let mut values = vec![0.0; design.vars.len()];
    let mut alive = design.all.clone();
    let mut w_sum = 0.0_f64;
    let mut mean = vec![0.0; m];
    // The columns to shift, and by how much; a shifted column is nonzero on nearly every row.
    let shifted = (0..m).filter(|&j| center && !design.factors[j].is_empty());
    let shifted: Vec<usize> = shifted.collect();
    let mut shift = vec![0.0; m];
    let mut dense = vec![0u64; design.all.len()];
    let two_passes = !shifted.is_empty();
    if two_passes {
        for (row, w) in rows.clone() {
            if design.load(row, &mut values, &mut alive) {
                w_sum += w;
                for_each_bit(&alive, |j| mean[j] += w * design.value(j, &values));
            }
        }
        if w_sum <= 0.0 || !w_sum.is_finite() {
            return None;
        }
        mean.iter_mut().for_each(|v| *v /= w_sum);
        for &j in &shifted {
            dense[j / 64] |= 1 << (j % 64);
            shift[j] = mean[j];
        }
        if shifted.len() >= FEW_COLUMNS && shift.iter().all(|v| v.is_finite()) {
            let (s, t) = sums_of_many_shifted(design, rows, &shifted, &shift);
            return Some(Moments { w_sum, mean, s, t });
        }
    }
    let mut s = vec![0.0; m * m];
    let mut t = vec![0.0; m];
    let mut nz: Vec<(usize, f64)> = Vec::with_capacity(m);
    let mut visit = dense.clone();
    for (row, w) in rows {
        if !design.load(row, &mut values, &mut alive) {
            continue;
        }
        if !two_passes {
            w_sum += w;
        }
        for (k, word) in visit.iter_mut().enumerate() {
            *word = alive[k] | dense[k];
        }
        nz.clear();
        for_each_bit(&visit, |j| {
            let on = (alive[j / 64] >> (j % 64)) & 1 == 1;
            let v = if on { design.value(j, &values) } else { 0.0 };
            let y = v - shift[j];
            if y != 0.0 {
                nz.push((j, y));
            }
        });
        for (k, &(a, ya)) in nz.iter().enumerate() {
            let wya = w * ya;
            t[a] += wya;
            for &(b, yb) in &nz[k..] {
                s[a * m + b] += wya * yb;
            }
        }
    }
    if !two_passes {
        if w_sum <= 0.0 || !w_sum.is_finite() {
            return None;
        }
        mean = t.iter().map(|sum| sum / w_sum).collect();
    }
    Some(Moments { w_sum, mean, s, t })
}

/// `s` and `t` of [`Moments`] for many shifted columns. Every cell gets the terms of the loop there in
/// the same order; products with a zero, which that loop leaves out, change no bit.
fn sums_of_many_shifted(
    design: &RowDesign<'_>,
    rows: impl Iterator<Item = (usize, f64)>,
    shifted: &[usize],
    shift: &[f64],
) -> (Vec<f64>, Vec<f64>) {
    let (m, d) = (shift.len(), shifted.len());
    let mut place = vec![None; m];
    for (at, &j) in shifted.iter().enumerate() {
        place[j] = Some(at);
    }
    let mut values = vec![0.0; design.vars.len()];
    let mut alive = design.all.clone();
    let mut s = vec![0.0; m * m];
    let mut t = vec![0.0; m];
    let mut among_shifted = OuterSums::new(d, 1, 1);
    // `[j][at]`: the products of the unshifted column `j` with the shifted ones.
    let mut with_shifted = vec![0.0; m * d];
    let mut t_shifted = vec![0.0; d];
    let zeros: Vec<f64> = shifted.iter().map(|&j| 0.0 - shift[j]).collect();
    let mut y = zeros.clone();
    let mut unshifted: Vec<(usize, f64)> = Vec::with_capacity(m);
    for (row, w) in rows {
        if !design.load(row, &mut values, &mut alive) {
            continue;
        }
        y.copy_from_slice(&zeros);
        unshifted.clear();
        for_each_bit(&alive, |j| {
            let v = design.value(j, &values);
            match place[j] {
                Some(at) => y[at] = v - shift[j],
                None if v != 0.0 => unshifted.push((j, v)),
                None => {}
            }
        });
        among_shifted.add(w, &y);
        for (sum, y) in t_shifted.iter_mut().zip(&y) {
            *sum += w * y;
        }
        for (k, &(a, ya)) in unshifted.iter().enumerate() {
            let wya = w * ya;
            t[a] += wya;
            for &(b, yb) in &unshifted[k..] {
                s[a * m + b] += wya * yb;
            }
            // The weight goes to the column that comes first.
            let after = shifted.partition_point(|&j| j < a);
            let (cells_before, cells_after) = with_shifted[a * d..][..d].split_at_mut(after);
            for (cell, y) in cells_before.iter_mut().zip(&y) {
                *cell += w * y * ya;
            }
            for (cell, y) in cells_after.iter_mut().zip(&y[after..]) {
                *cell += wya * y;
            }
        }
    }
    let among_shifted = among_shifted.finish();
    for (at, &a) in shifted.iter().enumerate() {
        t[a] = t_shifted[at];
        for (cell, &b) in among_shifted[at * d..][..d].iter().zip(shifted).skip(at) {
            s[a * m + b] = *cell;
        }
        for j in (0..m).filter(|&j| place[j].is_none()) {
            s[a.min(j) * m + a.max(j)] = with_shifted[j * d + at];
        }
    }
    (s, t)
}

/// `row -= f * other`
#[inline(always)]
fn subtract(row: &mut [f64], f: f64, other: &[f64]) {
    for (cell, v) in row.iter_mut().zip(other) {
        *cell -= f * v;
    }
}

/// Solves `C_AA X = C_AO` for the active columns `A` and the omitted columns `O` of the symmetric
/// `m x m` matrix `c`: `X[a][o]`, by rows. `None` if the active columns are numerically dependent.
///
/// It goes row by row through the Cholesky factor and through all of `X`, but every cell takes the
/// same steps in the same order as if it were computed on its own: that decides its last bits.
struct Projection<'a> {
    c: &'a [f64],
    m: usize,
    active: &'a [usize],
    omitted: &'a [usize],
}

/// `WithSimd` only selects the instruction set that everything inlined here is compiled for.
impl WithSimd for Projection<'_> {
    type Output = Option<Vec<f64>>;

    #[inline(always)]
    fn with_simd<S: Simd>(self, _simd: S) -> Self::Output {
        let (k, r) = (self.active.len(), self.omitted.len());
        let part = |columns: &[usize]| -> Vec<f64> {
            let rows = self.active.iter().map(|&a| &self.c[a * self.m..][..self.m]);
            rows.flat_map(|row| columns.iter().map(|&b| row[b]))
                .collect()
        };
        // The factor `U` with `U'U = C_AA`, in the upper triangle.
        let mut u = part(self.active);
        for q in 0..k {
            let (done, rest) = u.split_at_mut((q + 1) * k);
            let pivot = &mut done[q * k..];
            if pivot[q].is_nan() || pivot[q] <= PIVOT_TOL {
                return None;
            }
            let root = pivot[q].sqrt();
            pivot[q] = root;
            pivot[q + 1..].iter_mut().for_each(|v| *v /= root);
            for (i, row) in (q + 1..k).zip(rest.chunks_exact_mut(k)) {
                subtract(&mut row[i..], pivot[i], &pivot[i..]);
            }
        }
        let mut x = part(self.omitted);
        for i in 0..k {
            let (done, rest) = x.split_at_mut(i * r);
            let row = &mut rest[..r];
            for (q, known) in done.chunks_exact(r).enumerate() {
                subtract(row, u[q * k + i], known);
            }
            row.iter_mut().for_each(|v| *v /= u[i * k + i]);
        }
        for i in (0..k).rev() {
            let (rest, done) = x.split_at_mut((i + 1) * r);
            let row = &mut rest[i * r..];
            for (q, known) in (i + 1..k).zip(done.chunks_exact(r)) {
                subtract(row, u[i * k + q], known);
            }
            row.iter_mut().for_each(|v| *v /= u[i * k + i]);
        }
        Some(x)
    }
}

/// Finite value of `col` on `row`.
#[inline]
fn finite_at(col: &ColumnData, row: usize) -> Option<f64> {
    match col.get_num(row) {
        Some(StataNum::Finite(v)) if v.is_finite() => Some(v),
        _ => None,
    }
}

impl DesignAliases {
    /// The alias structure of `design` over the `e(sample)` rows `esample` of `dataset` (rows
    /// whose design variables are all non-missing). `None` when the sample does not match the
    /// data, a design variable is absent or string, the sample is empty, or the active columns
    /// are numerically dependent.
    #[must_use]
    pub fn compute(
        design: &FittedDesignSpec,
        dataset: &StataDataset,
        esample: &[bool],
    ) -> Option<Self> {
        Self::compute_from_columns(
            design,
            dataset.n_obs(),
            |name| {
                let v = dataset.variable(name)?;
                v.storage_type().is_numeric().then(|| v.data())
            },
            esample,
            None,
        )
    }

    /// Compute [`DesignAliases`] with optional estimation-time row weights.
    #[must_use]
    pub fn compute_weighted(
        design: &FittedDesignSpec,
        dataset: &StataDataset,
        esample: &[bool],
        weights: Option<&[f64]>,
    ) -> Option<Self> {
        Self::compute_from_columns(
            design,
            dataset.n_obs(),
            |name| {
                let v = dataset.variable(name)?;
                v.storage_type().is_numeric().then(|| v.data())
            },
            esample,
            weights,
        )
    }

    /// Compute [`DesignAliases`] lazily from an estimation-time [`DesignAliasSnapshot`].
    #[must_use]
    pub fn compute_from_snapshot(
        design: &FittedDesignSpec,
        snapshot: &DesignAliasSnapshot,
    ) -> Option<Self> {
        Self::compute_from_columns(
            design,
            snapshot.n_obs,
            |name| snapshot.column(name),
            &snapshot.esample,
            snapshot.weights.as_deref().map(Vec::as_slice),
        )
    }

    fn compute_from_columns<'a>(
        design: &FittedDesignSpec,
        n_obs: usize,
        lookup: impl Fn(&str) -> Option<&'a ColumnData>,
        esample: &[bool],
        weights: Option<&[f64]>,
    ) -> Option<Self> {
        let p = design.columns.len();
        let active: Vec<usize> = (0..p).filter(|&j| !design.columns[j].is_omitted).collect();
        let omitted: Vec<usize> = (0..p).filter(|&j| design.columns[j].is_omitted).collect();
        if omitted.is_empty() {
            return Some(Self {
                active,
                omitted: Vec::new(),
            });
        }
        if esample.len() != n_obs {
            return None;
        }
        let is_constant = |j: usize| {
            let parts = &design.columns[j].components;
            parts.iter().all(|c| matches!(c, FittedComponent::Constant))
        };
        // With an active constant the projection is solved on centered columns (the constant is
        // recovered from the means); without one, on the raw columns.
        let constant = active.iter().copied().find(|&j| is_constant(j));
        let work: Vec<usize> = (0..p).filter(|&j| Some(j) != constant).collect();
        let m = work.len();
        let columns: Vec<&FittedColumnSpec> = work.iter().map(|&j| &design.columns[j]).collect();
        let rows = RowDesign::resolve(&columns, lookup)?;

        let weight = |row: usize| match weights {
            Some(ws) => {
                let w = ws.get(row).copied().unwrap_or(0.0);
                (w.is_finite() && w > 0.0).then_some(w)
            }
            None => Some(1.0),
        };
        let sample = esample.iter().enumerate().filter(|(_, s)| **s);
        let sample = sample.filter_map(|(row, _)| Some((row, weight(row)?)));
        let Moments { w_sum, mean, s, t } = moments(&rows, sample, constant.is_some())?;
        // Centered (with a constant) cross-products, equilibrated to unit diagonal.
        let mut c = vec![0.0; m * m];
        for a in 0..m {
            for b in a..m {
                let mut v = s[a * m + b];
                if constant.is_some() {
                    v -= t[a] * t[b] / w_sum;
                }
                c[a * m + b] = v;
                c[b * m + a] = v;
            }
        }
        let scale: Vec<f64> = (0..m)
            .map(|a| {
                let d = c[a * m + a];
                if d > 0.0 { d.sqrt() } else { 1.0 }
            })
            .collect();
        for a in 0..m {
            for b in 0..m {
                c[a * m + b] /= scale[a] * scale[b];
            }
        }
        let is_omitted = |&a: &usize| design.columns[work[a]].is_omitted;
        let (dropped, act): (Vec<usize>, Vec<usize>) = (0..m).partition(is_omitted);
        let x = Arch::new().dispatch(Projection {
            c: &c,
            m,
            active: &act,
            omitted: &dropped,
        })?;
        let position = |j: usize| active.binary_search(&j).ok();
        let positions: Vec<usize> = act
            .iter()
            .map(|&a| position(work[a]))
            .collect::<Option<_>>()?;
        let mut out = Vec::with_capacity(omitted.len());
        for (at, (&o, &oa)) in omitted.iter().zip(&dropped).enumerate() {
            // Undo the scaling.
            let mut coef = vec![0.0; active.len()];
            let mut cons = mean[oa];
            for (i, (&a, &pos)) in act.iter().zip(&positions).enumerate() {
                let value = x[i * dropped.len() + at] * scale[oa] / scale[a];
                cons -= value * mean[a];
                coef[pos] = value;
            }
            if let Some(cj) = constant {
                coef[position(cj)?] = cons;
            }
            if coef.iter().any(|v| !v.is_finite()) {
                return None;
            }
            out.push((o, coef));
        }
        Some(Self {
            active,
            omitted: out,
        })
    }

    /// `mreldif(z, zH)` of the average design row `z` (over every `e(b)` column).
    #[must_use]
    pub fn reldif(&self, z: &[f64]) -> f64 {
        self.omitted
            .iter()
            .map(|(j, coef)| {
                let zh: f64 = self.active.iter().zip(coef).map(|(&a, c)| z[a] * c).sum();
                (z[*j] - zh).abs() / (zh.abs() + 1.0)
            })
            .fold(0.0, f64::max)
    }
}

#[cfg(test)]
mod moments_tests {
    use super::*;
    use crate::dataset::StataValue;
    use crate::estimation::factor::LevelTag;
    use crate::estimation::heavy_math::continuous_column_spec;
    use crate::session::StataMissing;

    const N: usize = 97;

    /// Row `i` of variable `name`; NaN stands for missing.
    fn cell(name: &str, i: usize) -> f64 {
        match name {
            // Also values that no column tests: negative, fractional and past every level.
            "f" => [-1.0, 1.5, 0.0, 1.0, 2.0, 1e300][i % 6],
            "g" if i == 11 => f64::NAN,
            "g" => (i % 5) as f64,
            "many" => (i % 70) as f64,
            "x" => ((i * 37) as f64).sin() * 3.0 + 1e3,
            "z" => [(i as f64).cos(), -0.0][usize::from(i.is_multiple_of(3))],
            _ => [1e200, 0.0][i % 2],
        }
    }

    /// `w_sum`, `mean`, `s` and `t` from the two passes over dense rows that [`moments`] replaces.
    fn dense_moments(
        columns: &[&FittedColumnSpec],
        rows: &[(usize, f64)],
        center: bool,
    ) -> [Vec<f64>; 4] {
        let m = columns.len();
        let value = |row: usize, col: &FittedColumnSpec| {
            col.components.iter().fold(1.0, |acc, part| match part {
                FittedComponent::Constant => acc,
                FittedComponent::Continuous { var, .. } => acc * cell(var, row),
                FittedComponent::FactorLevel { var, level, .. } => match cell(var, row) {
                    x if x >= 0.0 && x.fract() == 0.0 && x as i64 == *level => acc,
                    _ => 0.0,
                },
            })
        };
        let dense = |row: usize| columns.iter().map(|c| value(row, c)).collect::<Vec<f64>>();
        let rows = || rows.iter().filter(|(row, _)| !cell("g", *row).is_nan());
        let (mut w_sum, mut mean) = (0.0, vec![0.0; m]);
        for &(row, w) in rows() {
            w_sum += w;
            for (sum, v) in mean.iter_mut().zip(dense(row)) {
                *sum += w * v;
            }
        }
        mean.iter_mut().for_each(|v| *v /= w_sum);
        let (mut s, mut t) = (vec![0.0; m * m], vec![0.0; m]);
        for &(row, w) in rows() {
            let mut y = dense(row);
            for (a, col) in columns.iter().enumerate() {
                let mut parts = col.components.iter();
                if center && parts.any(|c| matches!(c, FittedComponent::Continuous { .. })) {
                    y[a] -= mean[a];
                }
            }
            for a in (0..m).filter(|&a| y[a] != 0.0) {
                t[a] += w * y[a];
                for b in (a..m).filter(|&b| y[b] != 0.0) {
                    s[a * m + b] += w * y[a] * y[b];
                }
            }
        }
        [vec![w_sum], mean, s, t]
    }

    #[test]
    fn moments_match_the_dense_rows_bit_for_bit() {
        let vars = ["f", "g", "many", "x", "z", "big"].map(|name| {
            let mut data = ColumnData::from_finite_doubles((0..N).map(|i| cell(name, i)));
            for i in (0..N).filter(|&i| cell(name, i).is_nan()) {
                let missing = StataValue::Numeric(StataNum::Missing(StataMissing::Dot));
                data.set_value(i, missing).unwrap();
            }
            (name, data)
        });
        let level = |var: &str, level: i64| FittedComponent::FactorLevel {
            var: var.to_string(),
            level,
            tag: LevelTag::Normal,
        };
        let cont = |var: &str| FittedComponent::Continuous {
            var: var.to_string(),
            omitted_tag: false,
        };
        let mut factors = vec![vec![level("f", 1), level("f", 2)]];
        factors.push(vec![FittedComponent::Constant]);
        factors.extend((0..3).map(|l| vec![level("f", l)]));
        factors.extend((0..15).map(|c| vec![level("f", c % 3), level("g", c / 3)]));
        factors.extend((0..70).map(|l| vec![level("many", l)]));
        let mut mixed = factors.clone();
        mixed.extend([vec![cont("x")], vec![cont("z")], vec![cont("x"), cont("x")]]);
        mixed.extend((0..5).map(|l| vec![cont("x"), level("g", l), cont("z")]));
        let mut overflow = mixed.clone();
        overflow.push(vec![cont("big"), cont("big"), level("f", 1)]);
        // Many columns with a continuous part, also between the others.
        let mut many = mixed.clone();
        many.extend((0..70).map(|l| vec![cont("x"), level("many", l)]));
        many.extend((0..9).map(|l| vec![level("many", 3 * l)]));
        many.extend((0..5).map(|l| vec![cont("z"), level("g", l)]));
        let mut many_overflow = many.clone();
        many_overflow.push(vec![cont("big"), cont("big"), level("f", 1)]);
        let cases = [factors, mixed, overflow, many, many_overflow];
        for (case, columns) in cases.into_iter().enumerate() {
            let columns = columns.into_iter().map(|components| {
                let mut spec = continuous_column_spec("", "", "");
                spec.components = components;
                spec
            });
            let columns: Vec<FittedColumnSpec> = columns.collect();
            let columns: Vec<&FittedColumnSpec> = columns.iter().collect();
            let lookup = |name: &str| vars.iter().find(|v| v.0 == name).map(|v| &v.1);
            let design = RowDesign::resolve(&columns, lookup).unwrap();
            for (center, weighted) in [(false, 0), (false, 1), (true, 0), (true, 1)] {
                let weight = |i: usize| [1.0, 0.3 + (i % 7) as f64][weighted];
                let rows: Vec<(usize, f64)> = (0..N).map(|i| (i, weight(i))).collect();
                let old = dense_moments(&columns, &rows, center);
                let new = moments(&design, rows.iter().copied(), center).unwrap();
                let new = [vec![new.w_sum], new.mean, new.s, new.t];
                for (part, (old, new)) in old.iter().zip(&new).enumerate() {
                    assert_eq!(old.len(), new.len());
                    for (i, (old, new)) in old.iter().zip(new).enumerate() {
                        assert!(
                            old.to_bits() == new.to_bits() || (old.is_nan() && new.is_nan()),
                            "case {case} {center} {weighted} [{part}][{i}]: {old} vs {new}"
                        );
                    }
                }
            }
        }
    }

    /// The projection with one sum per cell.
    fn plain_projection(c: &[f64], m: usize, act: &[usize], omitted: &[usize]) -> Option<Vec<f64>> {
        let k = act.len();
        let mut l = vec![0.0; k * k];
        for i in 0..k {
            for j in 0..=i {
                let mut v = c[act[i] * m + act[j]];
                for q in 0..j {
                    v -= l[i * k + q] * l[j * k + q];
                }
                if i == j {
                    if v.is_nan() || v <= PIVOT_TOL {
                        return None;
                    }
                    l[i * k + i] = v.sqrt();
                } else {
                    l[i * k + j] = v / l[j * k + j];
                }
            }
        }
        let mut out = vec![0.0; k * omitted.len()];
        for (at, &o) in omitted.iter().enumerate() {
            let mut x: Vec<f64> = act.iter().map(|&a| c[a * m + o]).collect();
            for i in 0..k {
                for q in 0..i {
                    x[i] -= l[i * k + q] * x[q];
                }
                x[i] /= l[i * k + i];
            }
            for i in (0..k).rev() {
                for q in i + 1..k {
                    x[i] -= l[q * k + i] * x[q];
                }
                x[i] /= l[i * k + i];
            }
            for (i, v) in x.into_iter().enumerate() {
                out[i * omitted.len() + at] = v;
            }
        }
        Some(out)
    }

    #[test]
    fn the_projection_has_the_bits_of_one_sum_per_cell() {
        for (m, share) in [(1, 1), (2, 2), (7, 3), (40, 2), (41, 9), (90, 4)] {
            // Correlated columns, some of them with zeros, scaled to length 1.
            let cell = |i: usize, a: usize| {
                let v = ((i * (a + 3)) as f64).sin() + 0.3 * (i as f64).cos();
                if a % 3 == 1 && !(i + a).is_multiple_of(4) {
                    0.0
                } else {
                    v
                }
            };
            let product = |a: usize, b: usize| -> f64 {
                (0..3 * m + 5).map(|i| cell(i, a) * cell(i, b)).sum()
            };
            let mut c = vec![0.0; m * m];
            for a in 0..m {
                for b in 0..m {
                    let (first, last) = (a.min(b), a.max(b));
                    c[a * m + b] =
                        product(first, last) / (product(a, a).sqrt() * product(b, b).sqrt());
                }
            }
            let (omitted, active): (Vec<usize>, Vec<usize>) =
                (0..m).partition(|a| a % share == share - 1);
            let project = |c: &[f64], active: &[usize]| {
                let (new, old) = (
                    Arch::new().dispatch(Projection {
                        c,
                        m,
                        active,
                        omitted: &omitted,
                    }),
                    plain_projection(c, m, active, &omitted),
                );
                let bits = |x: &Option<Vec<f64>>| {
                    let x = x.as_ref()?;
                    Some(x.iter().map(|v| v.to_bits()).collect::<Vec<u64>>())
                };
                assert_eq!(bits(&new), bits(&old), "{m} columns, {active:?} active");
                new.is_some()
            };
            assert!(project(&c, &active));
            if let &[first, .., last] = &active[..] {
                // The last active column repeats the first one.
                for j in 0..m {
                    c[last * m + j] = c[first * m + j];
                }
                for j in 0..m {
                    c[j * m + last] = c[j * m + first];
                }
                assert!(!project(&c, &active));
            }
        }
    }
}
