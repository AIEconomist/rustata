//! The k-class estimators of `ivreg2` and `ivreghdfe`: `liml`, `fuller(#)` and `kclass(#)`, with the
//! variance of `coviv`.
//!
//! With `M` the projection off the instruments, `b` solves `(X'X - k X'MX) b = X'y - k X'My`. LIML
//! takes for `k` the smallest ratio `e'e / e'Me` over all `b`, and `fuller(a)` subtracts
//! `a / (N - L)` from it. The formulas are those of the textbooks (Davidson and MacKinnon 1993,
//! chapter 18), and live runs show which of them each stored result follows.

use std::collections::BTreeMap;

use fixreg_core::api::Psd;
use fixreg_core::hac::Kernel;
use fixreg_core::session::ClusterDim;
use statrs::distribution::{ChiSquared, ContinuousCDF};

use super::moment_sums::{ClusterSets, Table, robust_moments, weighted};
use super::{
    CivCtx, CivVce, SecondStep, SecondStepFit, civ_col_norm, civ_gmm_resid, civ_gram,
    civ_partial_basis, civ_quad, civ_residualize, civ_xty, dense_chol,
    dense_inv_general, dense_mul, dense_transpose, dense_tri_lower_inv, f64_cell, float_scalar,
    ranktest_lag_pairs, repair_psd_matrix, stata_invsym, stata_invsym_scaled, sym_eigen_desc,
};
use crate::commands::ParsedOption;
use crate::estimation::timeseries::SeriesKey;
use crate::session::{SessionError, StataMatrix, StataMissing, StataScalar};

/// The options as typed.
#[derive(Default)]
pub(super) struct KClassOptions {
    liml: bool,
    coviv: bool,
    fuller: Option<f64>,
    kclass: Option<f64>,
}

impl KClassOptions {
    /// Keep `option` if it is one of these.
    pub(super) fn take(&mut self, option: &ParsedOption) -> Result<bool, SessionError> {
        let name = option.raw_name.as_str();
        let once = |before: bool| match before {
            true => Err(SessionError::syntax(format!(
                "option {name} may not be specified more than once"
            ))),
            false => Ok(()),
        };
        match name {
            "liml" | "coviv" => {
                if option.arg.is_some() {
                    return Err(SessionError::syntax(format!("option {name}() not allowed")));
                }
                let flag = match name {
                    "liml" => &mut self.liml,
                    _ => &mut self.coviv,
                };
                once(*flag)?;
                *flag = true;
            }
            "fuller" => {
                once(self.fuller.is_some())?;
                self.fuller = Some(number(name, option.arg.as_deref())?);
            }
            _ if !name.is_empty() && "kclass".starts_with(name) => {
                once(self.kclass.is_some())?;
                self.kclass = Some(number(name, option.arg.as_deref())?);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The estimator, or `None` for 2SLS and for `gmm2s` alone. In both options a zero is the
    /// same as no option, and a negative `fuller()` is plain LIML.
    pub(super) fn estimator(&self, gmm2s: bool) -> Result<Option<KClass>, SessionError> {
        let fuller = self.fuller.filter(|&value| value != 0.0);
        let kclass = self.kclass.filter(|&value| value != 0.0);
        if kclass.is_some_and(f64::is_nan) {
            return Err(SessionError::runtime(504, "matrix has missing values"));
        }
        if fuller.is_some_and(f64::is_nan) {
            let text = "fuller() requires a number";
            return Err(SessionError::runtime(3351, text));
        }
        if self.liml && gmm2s {
            let text = "options liml and gmm2s may not be combined";
            return Err(SessionError::runtime(198, text));
        }
        if self.liml && fuller.is_some_and(|value| value < 0.0) {
            return Err(SessionError::runtime(198, "invalid fuller()"));
        }
        if kclass.is_some_and(|value| value < 0.0) {
            return Err(SessionError::runtime(3200, "kclass() must not be negative"));
        }
        let rule = match (self.liml || fuller.is_some(), kclass) {
            (true, Some(_)) if fuller.is_some_and(|value| value > 0.0) => {
                let text = "options fuller() and kclass() may not be combined";
                return Err(SessionError::runtime(3200, text));
            }
            (true, Some(_)) => {
                let text = "options liml and kclass() together are not implemented";
                return Err(SessionError::not_implemented(text));
            }
            (true, None) => Rule::Liml(fuller.filter(|&value| value > 0.0)),
            (false, Some(k)) => Rule::Fixed(k),
            (false, None) => return Ok(None),
        };
        Ok(Some(KClass {
            rule,
            coviv: self.coviv,
        }))
    }
}

/// The number of an option, which is one literal and not an expression. `.` is NaN.
fn number(name: &str, arg: Option<&str>) -> Result<f64, SessionError> {
    let text = arg.map_or("", str::trim);
    if text == "." {
        return Ok(f64::NAN);
    }
    let digits = text
        .bytes()
        .all(|c| c.is_ascii_digit() || b"+-.eE".contains(&c));
    (text.parse().ok())
        .filter(|value: &f64| digits && value.is_finite())
        .ok_or_else(|| SessionError::syntax(format!("option {name}() incorrectly specified")))
}

#[derive(Clone, Copy)]
enum Rule {
    /// LIML, with the number of `fuller()`.
    Liml(Option<f64>),
    Fixed(f64),
}

pub(super) struct KClass {
    rule: Rule,
    coviv: bool,
}

/// `k`, and the root of LIML that it comes from.
struct Root {
    k: f64,
    lambda: Option<f64>,
}

/// The normal equations of a k-class estimator.
struct Normal {
    b: Vec<f64>,
    /// The inverse of `X'X - k X'MX` as `invsym()` gives it.
    inverse: Vec<f64>,
}

impl KClass {
    /// The option as the texts of errors name it.
    pub(super) const fn option(&self) -> &'static str {
        match self.rule {
            Rule::Liml(None) => "liml",
            Rule::Liml(Some(_)) => "fuller()",
            Rule::Fixed(_) => "kclass()",
        }
    }

    pub(super) const fn title(&self) -> &'static str {
        match self.rule {
            Rule::Liml(_) => "LIML estimation",
            Rule::Fixed(_) => "k-class estimation",
        }
    }

    /// The estimator of the larger model of `endog()`: LIML stays, without `fuller()`, and a given
    /// `k` does not.
    pub(super) fn of_endog_test(&self) -> Option<Self> {
        matches!(self.rule, Rule::Liml(_)).then_some(Self {
            rule: Rule::Liml(None),
            coviv: false,
        })
    }

    fn root(
        &self,
        y: &[f64],
        x: &[&[f64]],
        z: &[&[f64]],
        off_z: &[Option<Vec<f64>>],
        w: &[f64],
    ) -> Result<Root, SessionError> {
        let fuller = match self.rule {
            Rule::Fixed(k) => return Ok(Root { k, lambda: None }),
            Rule::Liml(fuller) => fuller.unwrap_or(0.0),
        };
        let free = w.iter().sum::<f64>() - z.len() as f64;
        // A model with as many instruments as regressors has the root 1, whatever the data.
        let lambda = match x.len() == z.len() {
            true => 1.0,
            false => liml_root(y, x, z, off_z, w)
                .ok_or_else(|| SessionError::runtime(504, "matrix has missing values"))?,
        };
        if fuller > free {
            let text = "fuller() is larger than the observations without the instruments";
            return Err(SessionError::runtime(3351, text));
        }
        let k = match fuller == 0.0 {
            true => lambda,
            false => lambda - fuller / free,
        };
        Ok(Root {
            k,
            lambda: Some(lambda),
        })
    }

    /// The residuals of the estimator, for the tests of `endog()` and `orthog()`.
    pub(super) fn residuals(
        &self,
        ctx: &CivCtx<'_>,
        x: &[&[f64]],
        z: &[&[f64]],
    ) -> Option<Vec<f64>> {
        let off_z = off_instruments(x, z, ctx.w);
        let root = self.root(ctx.y, x, z, &off_z, ctx.w).ok()?;
        let fit = normal_equations(ctx.y, x, &off_z, ctx.w, root.k)?;
        Some(residuals(ctx.y, x, &fit.b))
    }

    /// Estimate on `step` and store everything that differs from 2SLS.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply(
        &self,
        step: &SecondStep,
        vce: &KClassVce<'_>,
        effective_small: bool,
        b_full: &mut [f64],
        v_full: &mut [f64],
        scalars: &mut BTreeMap<String, StataScalar>,
        macros: &mut BTreeMap<String, String>,
        extra_matrices: &mut BTreeMap<String, StataMatrix>,
    ) -> Result<(), SessionError> {
        let singular = || SessionError::runtime(506, "matrix not positive definite");
        let x: Vec<&[f64]> = step.x.iter().map(|(_, col)| col.as_slice()).collect();
        let z: Vec<&[f64]> = step.z.iter().map(Vec::as_slice).collect();
        let (w, sw, k, l) = (&step.w[..], step.sw, x.len(), z.len());
        let off_z = off_instruments(&x, &z, w);
        let root = self.root(&step.y, &x, &z, &off_z, w)?;
        let fit = normal_equations(&step.y, &x, &off_z, w, root.k).ok_or_else(singular)?;
        let e = residuals(&step.y, &x, &fit.b);
        let s2 = e.iter().zip(w).map(|(e, w)| w * e * e).sum::<f64>() / sw;

        let bread = match self.coviv {
            true => {
                normal_equations(&step.y, &x, &off_z, w, 1.0)
                    .ok_or_else(singular)?
                    .inverse
            }
            false => fit.inverse,
        };
        let s = vce.moments(&z, w, sw, &e, s2);
        let iid = vce.is_iid();
        let small_factor = step.small_factor(scalars, effective_small)?;
        let factor = if effective_small { small_factor } else { 1.0 };
        if factor == 0.0 {
            // One cluster has no degrees of freedom.
            return Err(SessionError::runtime(504, "matrix has missing values"));
        }
        let mut v = match iid {
            true => bread.iter().map(|v| v * s2).collect(),
            false => {
                // `X'Z (Z'Z)^-1`, the coefficients of the first stages.
                let (zz_inv, _) = stata_invsym_scaled(&civ_gram(&z, &z, w), l);
                let first = dense_mul(&civ_gram(&x, &z, w), k, l, &zz_inv, l);
                let half = dense_mul(&bread, k, k, &first, l);
                let middle = dense_mul(&half, k, l, &s, l);
                let v = dense_mul(&middle, k, l, &dense_transpose(&half, k, l), k);
                symmetric(v.iter().map(|v| v * sw).collect(), k)
            }
        };
        let rank_v = stata_invsym(&v, k).1;
        v.iter_mut().for_each(|v| *v *= factor);

        let (inverse, rank_s) = stata_invsym(&s, l);
        scalars.insert("rankS".into(), StataScalar::from_f64(rank_s as f64));
        let j = match (iid, rank_s < l) {
            (false, true) => None,
            _ if l == k => Some(0.0),
            (true, _) => {
                let (zz_inv, _) = stata_invsym_scaled(&civ_gram(&z, &z, w), l);
                Some(civ_quad(&zz_inv, &civ_xty(&z, &e, w)) / s2)
            }
            // Hansen's J belongs to the efficient estimator with this `S`.
            (false, false) => {
                let data = CivCtx {
                    y: &step.y,
                    w,
                    rw: w,
                    vce: &CivVce::Iid,
                };
                civ_gmm_resid(&data, &x, &z, &inverse)
                    .map(|e| civ_quad(&inverse, &civ_xty(&z, &e, w)) / sw)
            }
        };

        if let Some(stored) = extra_matrices.get_mut("S") {
            stored.values = s.iter().copied().map(f64_cell).collect();
        }
        extra_matrices.remove("W");
        let fit = SecondStepFit {
            b: fit.b,
            v,
            rank_v: if iid { k } else { rank_v },
            small_factor,
            j,
        };
        step.store(
            &fit,
            &e,
            effective_small,
            stata_invsym,
            b_full,
            v_full,
            scalars,
        );
        self.store_root(&root, sw, j.is_some(), scalars);
        let model = match self.rule {
            Rule::Liml(_) => "liml",
            Rule::Fixed(_) => "kclass",
        };
        macros.insert("model".into(), model.into());
        macros.insert("title".into(), self.title().into());
        Ok(())
    }

    /// `k`, the root, and the two tests of the overidentifying restrictions by Anderson and Rubin,
    /// which have p-values only next to a J statistic.
    fn store_root(
        &self,
        root: &Root,
        n: f64,
        has_j: bool,
        scalars: &mut BTreeMap<String, StataScalar>,
    ) {
        let df = float_scalar(scalars, "jdf").unwrap_or(0.0);
        let mut set = |name: &str, value: f64| {
            let value = match value.is_finite() {
                true => StataScalar::from_f64(value),
                false => StataScalar::Missing(StataMissing::Dot),
            };
            scalars.insert(name.into(), value);
        };
        set("kclass", root.k);
        let Some(lambda) = root.lambda else {
            return;
        };
        set("lambda", lambda);
        if let Rule::Liml(Some(fuller)) = self.rule {
            set("fuller", fuller);
        }
        set("arubindf", df);
        for (name, p, value) in [
            ("arubin", "arubinp", n * lambda.ln()),
            ("arubin_lin", "arubin_linp", n * (lambda - 1.0)),
        ] {
            set(name, value);
            if let Some(chi2) = ChiSquared::new(df).ok().filter(|_| has_j && df > 0.0) {
                set(p, chi2.sf(value.max(0.0)));
            }
        }
    }
}

/// For every regressor its part off the instruments, or `None` if it is an instrument itself.
fn off_instruments(x: &[&[f64]], z: &[&[f64]], w: &[f64]) -> Vec<Option<Vec<f64>>> {
    let basis = civ_partial_basis(z, w);
    x.iter()
        .map(|col| (!z.contains(col)).then(|| civ_residualize(col, &basis, w)))
        .collect()
}

/// The smallest root of LIML. `None` if `y` and the endogenous regressors have a combination that
/// the instruments explain in full.
fn liml_root(
    y: &[f64],
    x: &[&[f64]],
    z: &[&[f64]],
    off_z: &[Option<Vec<f64>>],
    w: &[f64],
) -> Option<f64> {
    let (mut endogenous, mut exogenous, mut off) = (vec![y], Vec::new(), Vec::new());
    for (col, off_z) in x.iter().zip(off_z) {
        match off_z {
            Some(off_z) => {
                endogenous.push(col);
                off.push(off_z.clone());
            }
            None => exogenous.push(*col),
        }
    }
    off.insert(0, civ_residualize(y, &civ_partial_basis(z, w), w));
    let basis = civ_partial_basis(&exogenous, w);
    let mut given: Vec<Vec<f64>> = endogenous
        .iter()
        .map(|col| civ_residualize(col, &basis, w))
        .collect();
    let g = given.len();
    for ((col, given), off) in endogenous.iter().zip(&mut given).zip(&mut off) {
        let (total, left) = (civ_col_norm(col, w), civ_col_norm(off, w));
        if !(left > 1e-12 * total) {
            return None;
        }
        given.iter_mut().for_each(|v| *v /= left);
        off.iter_mut().for_each(|v| *v /= left);
    }
    let gram = |cols: &[Vec<f64>]| {
        let cols: Vec<&[f64]> = cols.iter().map(Vec::as_slice).collect();
        civ_gram(&cols, &cols, w)
    };
    let root = dense_chol(&gram(&off), g)?;
    if (0..g).any(|i| root[i * g + i] < 1e-6) {
        return None;
    }
    let inverse = dense_tri_lower_inv(&root, g);
    let half = dense_mul(&inverse, g, g, &gram(&given), g);
    let ratio = dense_mul(&half, g, g, &dense_transpose(&inverse, g, g), g);
    let (roots, _) = sym_eigen_desc(&symmetric(ratio, g), g);
    roots.last().copied().filter(|root| root.is_finite())
}

fn symmetric(mut m: Vec<f64>, n: usize) -> Vec<f64> {
    for a in 0..n {
        for b in 0..a {
            let mean = 0.5 * (m[a * n + b] + m[b * n + a]);
            (m[a * n + b], m[b * n + a]) = (mean, mean);
        }
    }
    m
}

fn residuals(y: &[f64], x: &[&[f64]], b: &[f64]) -> Vec<f64> {
    let mut e = y.to_vec();
    for (col, b) in x.iter().zip(b) {
        for (e, x) in e.iter_mut().zip(*col) {
            *e -= b * x;
        }
    }
    e
}

fn normal_equations(
    y: &[f64],
    x: &[&[f64]],
    off_z: &[Option<Vec<f64>>],
    w: &[f64],
    k: f64,
) -> Option<Normal> {
    let n = x.len();
    let mut a = civ_gram(x, x, w);
    let endogenous = || {
        (0..)
            .zip(off_z)
            .filter_map(|(i, off)| Some((i, off.as_ref()?)))
    };
    for (i, left) in endogenous() {
        for (j, right) in endogenous() {
            a[i * n + j] -= k * civ_xty(&[left], right, w)[0];
        }
    }
    let a = symmetric(a, n);
    let (inverse, rank) = stata_invsym_scaled(&a, n);
    let mut solve = inverse.clone();
    if rank < n {
        // Beyond the root of LIML the matrix is not definite. There, the variance has rows of zeros,
        // but the coefficients come from the full inverse.
        let scale: Vec<f64> = (0..n)
            .map(|i| a[i * n + i].abs().sqrt().recip())
            .map(|v| if v.is_finite() { v } else { 1.0 })
            .collect();
        let scaled: Vec<f64> = (0..n * n)
            .map(|c| a[c] * scale[c / n] * scale[c % n])
            .collect();
        solve = dense_inv_general(&scaled, n)?;
        for (c, v) in solve.iter_mut().enumerate() {
            *v *= scale[c / n] * scale[c % n];
        }
    }
    // The second and third pass remove the rounding errors of the first.
    let mut b = vec![0.0; n];
    for _ in 0..3 {
        let e = residuals(y, x, &b);
        let mut right = civ_xty(x, &e, w);
        for (i, off) in endogenous() {
            right[i] -= k * civ_xty(&[off], &e, w)[0];
        }
        for (b, row) in b.iter_mut().zip(solve.chunks_exact(n)) {
            *b += row.iter().zip(&right).map(|(a, r)| a * r).sum::<f64>();
        }
    }
    Some(Normal { b, inverse })
}

/// The lags of `bw()`.
pub(super) struct Lags {
    /// The weight of the kernel for every lag from the first.
    weights: Vec<f64>,
    keys: Vec<Option<SeriesKey>>,
    period: SeriesKey,
}

impl Lags {
    pub(super) fn new(
        kernel: Kernel,
        bw: f64,
        times: &[f64],
        delta: f64,
        keys: Vec<Option<SeriesKey>>,
        period: SeriesKey,
    ) -> Self {
        let span = match kernel.is_spectral() {
            true => {
                let first = times.iter().copied().fold(f64::INFINITY, f64::min);
                let last = times.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                fixreg_core::hac::ivreg2_spectral_span(first, last, delta)
            }
            false => 0,
        };
        Self {
            weights: fixreg_core::hac::ivreg2_lag_weights(kernel, bw, span),
            keys,
            period,
        }
    }

    /// For every lag with a weight, the weight and the pairs of a row and the one before it.
    fn pairs(&self) -> impl Iterator<Item = (f64, Vec<(usize, usize)>)> + '_ {
        (1..).zip(&self.weights).filter_map(|(lag, &weight)| {
            (weight != 0.0).then(|| {
                let pairs = ranktest_lag_pairs(&self.keys, self.period * lag as SeriesKey);
                (weight, pairs)
            })
        })
    }
}

/// The variance of the moment conditions that the options ask for.
pub(super) struct KClassVce<'a> {
    pub(super) robust: bool,
    pub(super) clusters: &'a [ClusterDim],
    /// The solver row of every row of `clusters`.
    pub(super) row_order: &'a [u32],
    /// The weights count rows.
    pub(super) frequencies: bool,
    pub(super) lags: Option<Lags>,
    pub(super) psd: Psd,
    pub(super) threads: usize,
}

impl KClassVce<'_> {
    fn is_iid(&self) -> bool {
        !self.robust && self.clusters.is_empty() && self.lags.is_none()
    }

    /// `S` at the residuals `e`, of which `s2` is the mean square.
    fn moments(&self, z: &[&[f64]], w: &[f64], sw: f64, e: &[f64], s2: f64) -> Vec<f64> {
        let (n, l) = (e.len(), z.len());
        let same_error = self.clusters.is_empty() && !self.robust;
        let mut rows = vec![0.0; n * l];
        for (b, col) in z.iter().enumerate() {
            for (row, z) in rows.chunks_exact_mut(l).zip(*col) {
                row[b] = *z;
            }
        }
        let mut s = if !self.clusters.is_empty() {
            let order = || self.row_order.iter().map(|&row| row as usize);
            let scores = weighted(w, e);
            let scores: Vec<f64> = order().map(|row| scores[row]).collect();
            let sorted: Vec<f64> = order()
                .flat_map(|row| rows[row * l..][..l].iter().copied())
                .collect();
            ClusterSets::new(self.clusters, self.row_order).outer_products(
                &[scores],
                Table::rows(&sorted, l),
                self.threads,
            )
        } else if self.robust {
            let of_row = match self.frequencies {
                true => w.to_vec(),
                false => w.iter().map(|w| w * w).collect(),
            };
            robust_moments(&of_row, e, Table::rows(&rows, l), self.threads)
        } else {
            let zz = civ_gram(z, z, w);
            zz.into_iter().map(|v| v * s2).collect()
        };
        s.iter_mut().for_each(|v| *v /= sw);
        for (weight, pairs) in self.lags.iter().flat_map(Lags::pairs) {
            let mut lagged = vec![0.0; l * l];
            let mut errors = 0.0;
            for (row, before) in pairs {
                let both = w[row] * w[before];
                errors += both * e[row] * e[before];
                let score = match same_error {
                    true => both,
                    false => both * e[row] * e[before],
                };
                let (now, then) = (&rows[row * l..][..l], &rows[before * l..][..l]);
                for (cells, z) in lagged.chunks_exact_mut(l).zip(now) {
                    for (cell, then) in cells.iter_mut().zip(then) {
                        *cell += score * z * then;
                    }
                }
            }
            let scale = match same_error {
                true => weight * errors / sw / sw,
                false => weight / sw,
            };
            for a in 0..l {
                for b in 0..l {
                    s[a * l + b] += scale * (lagged[a * l + b] + lagged[b * l + a]);
                }
            }
        }
        if !self.is_iid() {
            repair_psd_matrix(&mut s, l, self.psd);
        }
        s
    }
}
