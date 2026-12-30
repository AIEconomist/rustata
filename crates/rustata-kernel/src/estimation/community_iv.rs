//! Native community IV commands: `xtivreg2` (Schaffer), `condivreg` (Moreira & Poi;
//! Mikusheva & Poi) and `avar` (Baum & Schaffer).
//!
//! Implemented from the packages' public documentation and the published econometrics, and
//! pinned by black-box differential execution against StataNow/SE 19.5 running the reference
//! SSC packages (`crates/rustata-stata-test/tests/community_parity/community_helpers_parity.rs`):
//!
//! - `xtivreg2, fe` is `ivreg2` on panel-demeaned data without a constant and with
//!   `dofminus(N_g)` (singleton panels dropped); `xtivreg2, fd` is `ivreg2` on first differences
//!   with a constant. Both run through `fixreg-core`'s `ivreg2`-semantics 2SLS solver, so every
//!   identification / overidentification statistic (`e(idstat)`, `e(cdf)`, `e(widstat)`,
//!   `e(rkf)`, `e(j)`, ...) follows `ivreg2`. `e(df_m)` counts the absorbed panel means unless
//!   the VCE is clustered. As in 01.0.17 (black-box), names repeated within or across
//!   the regressor / endogenous / instrument lists (`e(dups)`: a name both exogenous and
//!   endogenous is exogenous, an instrument that is also a regressor is dropped) and
//!   regressors / excluded instruments collinear after the transform (`e(collin)`) are
//!   dropped from `e(b)`, and the `fe` time variable is rejected in the model (r(198)).
//! - `condivreg` reports the 2SLS (default) or LIML fit with small-sample `t` inference, plus
//!   the weak-instrument-robust Anderson–Rubin, LM and conditional LR (CLR) tests of
//!   `H0: b = test()` and their confidence sets by test inversion. The reduced-form error
//!   covariance uses `N - k - p - 1` degrees of freedom; AR is `chi2(k)`, LM `chi2(1)`, and the
//!   CLR p-value is the Andrews–Moreira–Stock conditional integral. Confidence-set shapes are
//!   coded `1` empty, `2` `[x1,x2]`, `3` the real line, `4` `(-inf,x1] U [x2,inf)`, `5`
//!   `(-inf,x1] U [x2,x3] U [x4,inf)`, `6` `[x1,x2] U [x3,x4]`.
//! - `avar (e) (z)` leaves `r(S)`, the `ivreg2` long-run covariance of `Z'e/sqrt(N)` (iid,
//!   robust, one/two-way cluster, kernel HAC/AC, Driscoll–Kraay), and `r(N)` / `r(N_clust*)`.

use std::collections::{BTreeMap, HashMap};

use fixreg_core::Session as FrSession;
use fixreg_core::api::{
    Bandwidth, DofOptions, Family, IvOptions, KernelVce, Layout, Prep, Psd, Spec, TimeVars, Vce,
};
use fixreg_core::hac::Kernel;
use statrs::distribution::{ChiSquared, Continuous, ContinuousCDF};

use crate::commands::{ParsedOption, extract_if_in, parse_options, resolve_varlist, split_options};
use crate::dataset::ts_ops::{materialize_ts_columns, ts_delta, with_ts_columns};
use crate::dataset::{StataDataset, StataNum, StataValue};
use crate::estimation::factor::{FittedDesignSpec, expand_design_matrix, parse_factor_varlist};
use crate::estimation::fixreg_bridge::{
    OwnedFactorValues, extract_factor_values, extract_numeric_vec, make_ctx, map_fixreg_error,
    with_interrupt_rollback,
};
use crate::estimation::result::{EstimationResult, PredictionLink, parse_level_option};
use crate::estimation::sample::{
    SampleIndexMap, SampleRoleSpec, WeightKind, build_estimation_sample, extract_weight_clause,
};
use crate::session::{
    MatrixCell, SessionError, StataMatrix, StataMissing, StataScalar, StataSession,
};

// =============================================================================================
// Small dense linear algebra
// =============================================================================================

/// Row-major dense matrix.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Dm {
    r: usize,
    c: usize,
    d: Vec<f64>,
}

impl Dm {
    fn zeros(r: usize, c: usize) -> Self {
        Self {
            r,
            c,
            d: vec![0.0; r * c],
        }
    }

    fn at(&self, i: usize, j: usize) -> f64 {
        self.d[i * self.c + j]
    }

    fn set(&mut self, i: usize, j: usize, v: f64) {
        self.d[i * self.c + j] = v;
    }

    /// `A' B` for column lists `a` (n × p) and `b` (n × q).
    fn cross(a: &[Vec<f64>], b: &[Vec<f64>]) -> Self {
        let mut out = Self::zeros(a.len(), b.len());
        for (i, ai) in a.iter().enumerate() {
            for (j, bj) in b.iter().enumerate() {
                out.set(i, j, dot(ai, bj));
            }
        }
        out
    }

    fn t(&self) -> Self {
        let mut out = Self::zeros(self.c, self.r);
        for i in 0..self.r {
            for j in 0..self.c {
                out.set(j, i, self.at(i, j));
            }
        }
        out
    }

    fn mul(&self, other: &Self) -> Self {
        assert_eq!(self.c, other.r, "dimension mismatch");
        let mut out = Self::zeros(self.r, other.c);
        for i in 0..self.r {
            for k in 0..self.c {
                let a = self.at(i, k);
                if a == 0.0 {
                    continue;
                }
                for j in 0..other.c {
                    out.d[i * other.c + j] += a * other.at(k, j);
                }
            }
        }
        out
    }

    fn add(&self, other: &Self, scale: f64) -> Self {
        let mut out = self.clone();
        for (o, v) in out.d.iter_mut().zip(&other.d) {
            *o += scale * v;
        }
        out
    }

    fn scale(&self, s: f64) -> Self {
        Self {
            r: self.r,
            c: self.c,
            d: self.d.iter().map(|v| v * s).collect(),
        }
    }

    /// Inverse of a symmetric positive (semi)definite matrix by Gauss–Jordan elimination with
    /// partial pivoting; `None` when singular.
    fn inv(&self) -> Option<Self> {
        let n = self.r;
        let mut a = self.clone();
        let mut inv = Self::zeros(n, n);
        for i in 0..n {
            inv.set(i, i, 1.0);
        }
        let scale = self
            .d
            .iter()
            .fold(0.0f64, |m, v| m.max(v.abs()))
            .max(1e-300);
        for col in 0..n {
            let pivot =
                (col..n).max_by(|&x, &y| a.at(x, col).abs().total_cmp(&a.at(y, col).abs()))?;
            if a.at(pivot, col).abs() <= scale * 1e-13 {
                return None;
            }
            if pivot != col {
                for j in 0..n {
                    let (p, q) = (a.at(pivot, j), a.at(col, j));
                    a.set(pivot, j, q);
                    a.set(col, j, p);
                    let (p, q) = (inv.at(pivot, j), inv.at(col, j));
                    inv.set(pivot, j, q);
                    inv.set(col, j, p);
                }
            }
            let piv = a.at(col, col);
            for j in 0..n {
                a.set(col, j, a.at(col, j) / piv);
                inv.set(col, j, inv.at(col, j) / piv);
            }
            for i in 0..n {
                if i == col {
                    continue;
                }
                let f = a.at(i, col);
                if f == 0.0 {
                    continue;
                }
                for j in 0..n {
                    a.set(i, j, a.at(i, j) - f * a.at(col, j));
                    inv.set(i, j, inv.at(i, j) - f * inv.at(col, j));
                }
            }
        }
        Some(inv)
    }

    fn quad(&self, v: &[f64]) -> f64 {
        let mut total = 0.0;
        for i in 0..self.r {
            for j in 0..self.c {
                total += v[i] * self.at(i, j) * v[j];
            }
        }
        total
    }

    fn symmetrize(&mut self) {
        for i in 0..self.r {
            for j in (i + 1)..self.c {
                let m = 0.5 * (self.at(i, j) + self.at(j, i));
                self.set(i, j, m);
                self.set(j, i, m);
            }
        }
    }
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// Columns of `cols` residualized on the columns of `x` (least squares).
fn partial_out(cols: &[Vec<f64>], x: &[Vec<f64>]) -> Result<Vec<Vec<f64>>, SessionError> {
    if x.is_empty() {
        return Ok(cols.to_vec());
    }
    let xx_inv = Dm::cross(x, x)
        .inv()
        .ok_or_else(|| SessionError::runtime(2000, "collinear exogenous regressors"))?;
    let xc = Dm::cross(x, cols);
    let coef = xx_inv.mul(&xc);
    Ok(cols
        .iter()
        .enumerate()
        .map(|(j, col)| {
            let mut out = col.clone();
            for (k, xk) in x.iter().enumerate() {
                let b = coef.at(k, j);
                for (o, v) in out.iter_mut().zip(xk) {
                    *o -= b * v;
                }
            }
            out
        })
        .collect())
}

/// Eigen-decomposition of a small symmetric matrix by cyclic Jacobi rotations:
/// `(eigenvalues, eigenvectors as columns)`.
fn sym_eigen(m: &Dm) -> (Vec<f64>, Dm) {
    let n = m.r;
    let mut a = m.clone();
    let mut v = Dm::zeros(n, n);
    for i in 0..n {
        v.set(i, i, 1.0);
    }
    for _sweep in 0..100 {
        let off: f64 = (0..n)
            .flat_map(|i| (0..n).filter(move |&j| j != i).map(move |j| (i, j)))
            .map(|(i, j)| a.at(i, j) * a.at(i, j))
            .sum();
        if off < 1e-30 {
            break;
        }
        for p in 0..n {
            for q in (p + 1)..n {
                let apq = a.at(p, q);
                if apq.abs() < 1e-300 {
                    continue;
                }
                let theta = (a.at(q, q) - a.at(p, p)) / (2.0 * apq);
                let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                let t = if theta == 0.0 { 1.0 } else { t };
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                for k in 0..n {
                    let (akp, akq) = (a.at(k, p), a.at(k, q));
                    a.set(k, p, c * akp - s * akq);
                    a.set(k, q, s * akp + c * akq);
                }
                for k in 0..n {
                    let (apk, aqk) = (a.at(p, k), a.at(q, k));
                    a.set(p, k, c * apk - s * aqk);
                    a.set(q, k, s * apk + c * aqk);
                }
                for k in 0..n {
                    let (vkp, vkq) = (v.at(k, p), v.at(k, q));
                    v.set(k, p, c * vkp - s * vkq);
                    v.set(k, q, s * vkp + c * vkq);
                }
            }
        }
    }
    ((0..n).map(|i| a.at(i, i)).collect(), v)
}

// =============================================================================================
// Distributions
// =============================================================================================

/// Upper tail `P(chi2(df) > x)` (Stata `chi2tail`).
fn chi2tail(df: f64, x: f64) -> f64 {
    if !x.is_finite() {
        return if x > 0.0 { 0.0 } else { 1.0 };
    }
    if x <= 0.0 {
        return 1.0;
    }
    statrs::function::gamma::gamma_ur(df / 2.0, x / 2.0)
}

/// Inverse of the lower tail: `x` with `P(chi2(df) <= x) = p` (Stata `invchi2`), by Newton
/// steps polished to full double precision.
fn invchi2(df: f64, p: f64) -> f64 {
    let dist = ChiSquared::new(df).expect("positive degrees of freedom");
    let mut x = dist.inverse_cdf(p).max(1e-300);
    for _ in 0..50 {
        let f = statrs::function::gamma::gamma_lr(df / 2.0, x / 2.0) - p;
        let dens = dist.pdf(x);
        if dens <= 0.0 || !dens.is_finite() {
            break;
        }
        let step = f / dens;
        let next = (x - step).max(x / 10.0);
        if (next - x).abs() <= 1e-16 * x.abs() {
            x = next;
            break;
        }
        x = next;
    }
    x
}

fn num_scalar(v: f64) -> StataScalar {
    if v.is_finite() {
        StataScalar::from_f64(v)
    } else {
        StataScalar::Missing(StataMissing::Dot)
    }
}

fn dm_to_matrix(m: &Dm, rows: &[(String, String)], cols: &[(String, String)]) -> StataMatrix {
    StataMatrix {
        rows: m.r,
        cols: m.c,
        row_stripes: rows.to_vec(),
        col_stripes: cols.to_vec(),
        values: m
            .d
            .iter()
            .map(|&v| {
                if v.is_finite() {
                    MatrixCell::Finite(v)
                } else {
                    MatrixCell::Missing(StataMissing::Dot)
                }
            })
            .collect(),
        notes: Default::default(),
    }
}

fn plain_stripes(names: &[String]) -> Vec<(String, String)> {
    names.iter().map(|n| (String::new(), n.clone())).collect()
}

// =============================================================================================
// Shared parsing
// =============================================================================================

/// `depvar [exog] (endog = inst) [exog]` split into its raw pieces.
struct IvVarlist {
    depvar: String,
    exog: Vec<String>,
    endog: Vec<String>,
    inst: Vec<String>,
    /// `exog` / `endog` / `inst` as typed, duplicates kept (each token resolved on its own).
    exog_all: Vec<String>,
    endog_all: Vec<String>,
    inst_all: Vec<String>,
}

/// With `allow_exog_only` (xtivreg2), a varlist without a parenthesized `(endog = inst)` part is
/// an exogenous-only model (black-box: `xtivreg2 y w d, fe` is plain within OLS, rc 0).
fn parse_iv_varlist(
    dataset: &StataDataset,
    raw: &str,
    allow_exog_only: bool,
) -> Result<IvVarlist, SessionError> {
    let (outside, endog_raw, inst_raw) = match raw.find('(') {
        Some(open) => {
            let close = raw[open..]
                .find(')')
                .map(|i| open + i)
                .ok_or_else(|| SessionError::syntax("unmatched parenthesis"))?;
            let inside = &raw[open + 1..close];
            let (endog_raw, inst_raw) = inside
                .split_once('=')
                .ok_or_else(|| SessionError::syntax("(endog = instruments) requires `=`"))?;
            (
                format!("{} {}", &raw[..open], &raw[close + 1..]),
                endog_raw,
                inst_raw,
            )
        }
        None if allow_exog_only => (raw.to_string(), "", ""),
        None => {
            return Err(SessionError::syntax(
                "syntax is depvar [exog] (endog = instruments)",
            ));
        }
    };
    let mut outside_tokens = outside.split_whitespace();
    let dep_token = outside_tokens
        .next()
        .ok_or_else(|| SessionError::runtime(100, "varlist required"))?;
    let resolve = |text: &str| -> Result<Vec<String>, SessionError> {
        if text.trim().is_empty() {
            Ok(Vec::new())
        } else {
            resolve_varlist(dataset, text, false)
        }
    };
    let depvar = resolve(dep_token)?
        .into_iter()
        .next()
        .ok_or_else(|| SessionError::runtime(100, "varlist required"))?;
    let exog_text = outside_tokens.collect::<Vec<_>>().join(" ");
    let exog = resolve(&exog_text)?;
    let endog = resolve(endog_raw)?;
    let inst = resolve(inst_raw)?;
    let resolve_each = |text: &str, deduped: &[String]| -> Vec<String> {
        let mut out = Vec::new();
        for token in text.split_whitespace() {
            match resolve_varlist(dataset, token, false) {
                Ok(names) => out.extend(names),
                Err(_) => return deduped.to_vec(),
            }
        }
        out
    };
    let exog_all = resolve_each(&exog_text, &exog);
    let endog_all = resolve_each(endog_raw, &endog);
    let inst_all = resolve_each(inst_raw, &inst);
    let exog_only_form = allow_exog_only && !raw.contains('(');
    if endog.is_empty() && !exog_only_form {
        return Err(SessionError::runtime(
            102,
            "too few variables specified: no endogenous regressor",
        ));
    }
    Ok(IvVarlist {
        depvar,
        exog,
        endog,
        inst,
        exog_all,
        endog_all,
        inst_all,
    })
}

/// Black-box `xtivreg2` 01.0.17 (StataNow/SE 19.5): its
/// variable lists take time-series operators but no factor-variable syntax. An operator term
/// naming a variable that does not exist is r(111) first; then, checking the endogenous, the
/// instrument and then the depvar / regressor terms in order, a term with a `c` operator or a
/// factor level (`c.d`, `co.d`, `cL.d`, `L.c.d`, `c.(w)`, `c.w#c.d`, `2.g`, `2b.g`) is r(198),
/// and one with another factor operator or `#` (`i.g`, `ib2.g`, `o.d`, `bn.g`, `w#d`) r(101).
fn reject_xtivreg2_operators(dataset: &StataDataset, raw: &str) -> Result<(), SessionError> {
    // The `(endog = inst)` clause opens with a `(` that starts a word (`c.(w)` is a term).
    let open = raw
        .char_indices()
        .find(|&(i, c)| c == '(' && raw[..i].chars().last().is_none_or(char::is_whitespace))
        .map(|(i, _)| i);
    let (outside, clause) = match open {
        Some(o) => {
            let mut depth = 0usize;
            let close = raw[o..].char_indices().find_map(|(i, c)| {
                match c {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(o + i);
                        }
                    }
                    _ => {}
                }
                None
            });
            let Some(close) = close else {
                return Ok(());
            };
            (
                format!("{} {}", &raw[..o], &raw[close + 1..]),
                &raw[o + 1..close],
            )
        }
        None => (raw.to_string(), ""),
    };
    let (endog, inst) = clause.split_once('=').unwrap_or((clause, ""));
    let mut tokens: Vec<String> = Vec::new();
    for part in [endog, inst, outside.as_str()] {
        match crate::estimation::factor::split_varlist_tokens(part) {
            Ok(t) => tokens.extend(t),
            Err(_) => return Ok(()),
        }
    }
    // `(operator segments, variable names)` of each `#` piece of an operator term (`##` as `#`).
    let pieces = |token: &str| -> Vec<(Vec<String>, Vec<String>)> {
        token
            .split('#')
            .filter(|piece| !piece.is_empty())
            .map(|piece| {
                let mut segs: Vec<String> = piece.split('.').map(str::to_string).collect();
                let var = segs.pop().unwrap_or_default();
                let names = var
                    .trim_matches(|c| c == '(' || c == ')')
                    .split_whitespace()
                    .map(str::to_string)
                    .collect();
                (segs, names)
            })
            .collect()
    };
    let operator_terms: Vec<&String> = tokens
        .iter()
        .filter(|t| t.contains(['.', '#']))
        .filter(|t| pieces(t).iter().all(|(_, names)| !names.is_empty()))
        .collect();
    for token in &operator_terms {
        for name in pieces(token).into_iter().flat_map(|(_, names)| names) {
            let known = dataset.variable_index(&name).is_some()
                || crate::commands::abbreviated_variable_index(dataset, &name).is_ok();
            if !known && !name.contains(['*', '?', '~', '-']) {
                return Err(SessionError::runtime(
                    111,
                    format!("variable {name} not found"),
                ));
            }
        }
    }
    let is_ts_op = |seg: &str| {
        seg.starts_with(['L', 'F', 'D', 'S', 'l', 'f', 'd', 's'])
            && seg.chars().all(|c| "LFDSlfds0123456789()/ ".contains(c))
    };
    for token in operator_terms {
        let mut code = None;
        for seg in pieces(token).into_iter().flat_map(|(segs, _)| segs) {
            if is_ts_op(&seg) {
                continue;
            }
            code = Some(
                if seg.contains(['c', 'C']) || seg.starts_with(|c: char| c.is_ascii_digit()) {
                    198
                } else {
                    101
                },
            );
            break;
        }
        if code.is_none() && token.contains('#') {
            code = Some(101);
        }
        match code {
            Some(198) => return Err(SessionError::runtime(198, format!("{token} invalid name"))),
            Some(_) => {
                return Err(SessionError::runtime(
                    101,
                    "factor-variable operators not allowed",
                ));
            }
            None => {}
        }
    }
    Ok(())
}

/// The `xtivreg2` / `ivreg2` / `ivreghdfe` model lists after duplicate removal, and the removed
/// names (`e(dups)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DedupedIvLists {
    pub(crate) exog: Vec<String>,
    pub(crate) endog: Vec<String>,
    pub(crate) inst: Vec<String>,
    pub(crate) dups: Vec<String>,
}

/// Black-box `xtivreg2` 01.0.17 and `ivreg2` / `ivreghdfe` (StataNow/SE 19.5; the same rule in all three): a name
/// repeated within a list is kept once; a name both exogenous and endogenous is exogenous (it
/// leaves the endogenous list and keeps its regressor position); an excluded instrument that is
/// also a regressor leaves the instruments. `e(dups)` lists every such name once: the repeats
/// within the endogenous, then the excluded-instrument, then the exogenous list (each in the
/// order of the repeated occurrence), then the endogenous names also exogenous (endogenous
/// order), then the excluded instruments also exogenous, then those also endogenous (both in
/// instrument order).
pub(crate) fn dedupe_iv_lists(
    exog: &[String],
    endog: &[String],
    inst: &[String],
) -> DedupedIvLists {
    fn push_once(list: &mut Vec<String>, name: &str) {
        if !list.iter().any(|n| n == name) {
            list.push(name.to_string());
        }
    }
    let mut dups: Vec<String> = Vec::new();
    for list in [endog, inst, exog] {
        for (i, name) in list.iter().enumerate() {
            if list[..i].contains(name) {
                push_once(&mut dups, name);
            }
        }
    }
    let uniq = |list: &[String]| -> Vec<String> {
        let mut out = Vec::new();
        for name in list {
            push_once(&mut out, name);
        }
        out
    };
    let exog_u = uniq(exog);
    let endog_u = uniq(endog);
    let inst_u = uniq(inst);
    for name in endog_u.iter().filter(|n| exog_u.contains(n)) {
        push_once(&mut dups, name);
    }
    for name in inst_u.iter().filter(|n| exog_u.contains(n)) {
        push_once(&mut dups, name);
    }
    for name in inst_u.iter().filter(|n| endog_u.contains(n)) {
        push_once(&mut dups, name);
    }
    DedupedIvLists {
        endog: endog_u
            .iter()
            .filter(|n| !exog_u.contains(n))
            .cloned()
            .collect(),
        inst: inst_u
            .iter()
            .filter(|n| !exog_u.contains(n) && !endog_u.contains(n))
            .cloned()
            .collect(),
        exog: exog_u,
        dups,
    }
}

/// Gram-Schmidt step (twice, for stability): adds `col`'s normalized residual on `basis` and
/// returns `true`, or returns `false` when `col` is (numerically) in the span of `basis`.
fn extend_orthonormal_basis(basis: &mut Vec<Vec<f64>>, col: &[f64]) -> bool {
    let norm2: f64 = col.iter().map(|x| x * x).sum();
    if norm2 == 0.0 || !norm2.is_finite() {
        return false;
    }
    let mut resid = col.to_vec();
    for _ in 0..2 {
        for q in basis.iter() {
            let d: f64 = q.iter().zip(&resid).map(|(a, b)| a * b).sum();
            for (r, qi) in resid.iter_mut().zip(q) {
                *r -= d * qi;
            }
        }
    }
    let rn2: f64 = resid.iter().map(|x| x * x).sum();
    if rn2 <= 1e-12 * norm2 {
        return false;
    }
    let rn = rn2.sqrt();
    for r in &mut resid {
        *r /= rn;
    }
    basis.push(resid);
    true
}

fn opt_is(name: &str, full: &str, min_len: usize) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.len() >= min_len && full.starts_with(lower.as_str())
}

fn number_arg(opt: &ParsedOption) -> Result<f64, SessionError> {
    opt.arg
        .as_deref()
        .map(str::trim)
        .and_then(|s| s.parse::<f64>().ok())
        .ok_or_else(|| SessionError::syntax(format!("option {}() invalid", opt.name)))
}

/// Dense group codes `0..G` of `name` over `rows` (numeric or string), in first-appearance order.
fn group_codes(
    dataset: &StataDataset,
    name: &str,
    rows: &[usize],
) -> Result<(Vec<usize>, usize), SessionError> {
    let var = dataset
        .variable(name)
        .ok_or_else(|| SessionError::runtime(111, format!("variable {name} not found")))?;
    let mut map: HashMap<Vec<u8>, usize> = HashMap::new();
    let mut codes = Vec::with_capacity(rows.len());
    for &row in rows {
        let key = match var.data().get(row) {
            Some(StataValue::Numeric(StataNum::Finite(v))) => {
                let v = if v == 0.0 { 0.0 } else { v };
                v.to_bits().to_le_bytes().to_vec()
            }
            Some(StataValue::Numeric(StataNum::Missing(tag))) => {
                format!("\u{0}{}", tag.as_str()).into_bytes()
            }
            Some(other) => {
                let mut k = vec![1u8];
                k.extend_from_slice(other.as_bytes_if_string().unwrap_or_default());
                k
            }
            None => vec![2u8],
        };
        let next = map.len();
        codes.push(*map.entry(key).or_insert(next));
    }
    let g = map.len();
    Ok((codes, g))
}

fn kernel_from_opt(opt: &ParsedOption) -> Result<Kernel, SessionError> {
    let arg = opt.arg.as_deref().map(str::trim).unwrap_or_default();
    Kernel::parse(arg).ok_or_else(|| SessionError::runtime(198, format!("invalid kernel `{arg}`")))
}

// =============================================================================================
// xtivreg2
// =============================================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum XtModel {
    Fe,
    Fd,
}

/// Execute `xtivreg2 depvar [exog] (endog = inst) [if] [in], [fe|fd] [options]`.
pub fn exec_xtivreg2(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    with_interrupt_rollback(session, |session| {
        with_ts_columns(session, true, |session| exec_xtivreg2_inner(session, rest))
    })
}

#[allow(clippy::too_many_lines)]
fn exec_xtivreg2_inner(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (main, opts_raw) = split_options(rest);
    let mut model: Option<XtModel> = None;
    let mut small = false;
    let mut robust = false;
    let mut cluster: Vec<String> = Vec::new();
    let mut bw: Option<f64> = None;
    let mut kernel: Option<Kernel> = None;
    let mut first = false;
    let mut ffirst = false;
    let mut noid = false;
    for opt in parse_options(opts_raw)? {
        let lower = opt.name.to_ascii_lowercase();
        match lower.as_str() {
            "fe" => {
                opt.no_arg()?;
                if model == Some(XtModel::Fd) {
                    return Err(SessionError::syntax("fe and fd may not be combined"));
                }
                model = Some(XtModel::Fe);
            }
            "fd" => {
                opt.no_arg()?;
                if model == Some(XtModel::Fe) {
                    return Err(SessionError::syntax("fe and fd may not be combined"));
                }
                model = Some(XtModel::Fd);
            }
            "small" => {
                opt.no_arg()?;
                small = true;
            }
            "first" => {
                opt.no_arg()?;
                first = true;
            }
            "ffirst" => {
                opt.no_arg()?;
                ffirst = true;
            }
            "savefirst" | "nocollin" | "noheader" | "nofooter" | "nooutput" => opt.no_arg()?,
            "noid" => {
                opt.no_arg()?;
                noid = true;
            }
            "bw" => {
                let v = number_arg(&opt)?;
                if v <= 0.0 {
                    return Err(SessionError::runtime(198, "bw() must be positive"));
                }
                bw = Some(v);
            }
            "gmm2s" | "gmm" | "liml" | "cue" | "fuller" | "kclass" | "b0" | "wmatrix"
            | "smatrix" | "partial" | "endog" | "orthog" | "redundant" | "dkraay" | "kiefer"
            | "center" | "psd0" | "psda" => {
                return Err(SessionError::not_implemented(format!(
                    "xtivreg2 option {} (native xtivreg2 fits 2SLS only)",
                    opt.name
                )));
            }
            other if opt_is(other, "robust", 1) => {
                opt.no_arg()?;
                robust = true;
            }
            other if opt_is(other, "cluster", 2) => {
                let raw = opt.arg.as_deref().unwrap_or_default();
                cluster = resolve_varlist(session.dataset(), raw, false)?;
                if cluster.len() > 2 {
                    return Err(SessionError::runtime(
                        198,
                        "at most two cluster variables allowed",
                    ));
                }
            }
            other if opt_is(other, "kernel", 3) => kernel = Some(kernel_from_opt(&opt)?),
            other if opt_is(other, "level", 1) => {
                parse_level_option(opt.arg.as_deref())?;
            }
            _ => {
                return Err(SessionError::option_not_allowed(&opt.name));
            }
        }
    }
    if kernel.is_some() && bw.is_none() {
        return Err(SessionError::runtime(198, "kernel() requires bw()"));
    }
    let model = model.unwrap_or(XtModel::Fe);
    let (body, weight) = extract_weight_clause(main)?;
    if weight.is_some() {
        return Err(SessionError::runtime(101, "weights not allowed"));
    }
    let (varlist_raw, if_expr, in_range) = extract_if_in(&body)?;
    reject_xtivreg2_operators(session.dataset(), &varlist_raw)?;
    let vars = parse_iv_varlist(session.dataset(), &varlist_raw, true)?;
    let ivar = session
        .dataset()
        .ts_panel()
        .map(str::to_string)
        .ok_or_else(|| {
            SessionError::runtime(459, "panel variable not set; use xtset varname ...")
        })?;
    let tvar = session.dataset().ts_var().map(str::to_string);
    // Black-box (xtivreg2 01.0.17): under `fe` the panel time variable may not be the
    // dependent variable, a regressor, an instrument or a `cluster()` variable (r(198));
    // `fd` differences it like any other regressor.
    if model == XtModel::Fe
        && let Some(t) = &tvar
        && std::iter::once(&vars.depvar)
            .chain(&vars.exog_all)
            .chain(&vars.endog)
            .chain(&vars.inst_all)
            .chain(&cluster)
            .any(|v| v == t)
    {
        return Err(SessionError::runtime(
            198,
            format!("time variable {t} not allowed in the fe model"),
        ));
    }
    if (model == XtModel::Fd || bw.is_some()) && tvar.is_none() {
        return Err(SessionError::runtime(
            111,
            "time variable not set; use xtset panelvar timevar",
        ));
    }
    let delta = ts_delta(session.dataset());

    // Model terms: plain names (fe) or first differences (fd).
    let term = |name: &str| match model {
        XtModel::Fe => name.to_string(),
        XtModel::Fd => format!("D.{name}"),
    };
    let depvar = term(&vars.depvar);
    let exog_typed: Vec<String> = vars.exog_all.iter().map(|n| term(n)).collect();
    let endog_typed: Vec<String> = vars.endog_all.iter().map(|n| term(n)).collect();
    let inst_typed: Vec<String> = vars.inst_all.iter().map(|n| term(n)).collect();
    // Repeated names within and across the lists are dropped before any matrix is built
    // (`e(dups)`); see `dedupe_iv_lists`.
    let DedupedIvLists {
        mut exog,
        endog,
        mut inst,
        dups,
    } = dedupe_iv_lists(&exog_typed, &endog_typed, &inst_typed);
    let mut all_terms = vec![depvar.clone()];
    all_terms.extend(exog.iter().cloned());
    all_terms.extend(endog.iter().cloned());
    all_terms.extend(inst.iter().cloned());
    materialize_ts_columns(session, &all_terms)?;

    let mut any_type = vec![ivar.clone()];
    any_type.extend(cluster.iter().cloned());
    let mut numeric = all_terms.clone();
    if let Some(t) = &tvar
        && bw.is_some()
    {
        numeric.push(t.clone());
    }
    let sample = build_estimation_sample(
        session,
        &SampleRoleSpec {
            if_expr,
            in_range,
            required_numeric_vars: numeric,
            required_any_type_vars: any_type,
            weight: None,
        },
    )?;
    let ds = session.dataset();
    let mut rows: Vec<usize> = sample.kept_rows().to_vec();
    let (codes, _) = group_codes(ds, &ivar, &rows)?;
    let mut sizes: HashMap<usize, usize> = HashMap::new();
    for &c in &codes {
        *sizes.entry(c).or_default() += 1;
    }
    let mut singletons = 0usize;
    if model == XtModel::Fe {
        let keep: Vec<bool> = codes.iter().map(|c| sizes[c] > 1).collect();
        singletons = keep.iter().filter(|k| !**k).count();
        rows = rows
            .iter()
            .zip(&keep)
            .filter_map(|(&r, &k)| k.then_some(r))
            .collect();
    }
    let n = rows.len();
    if n == 0 {
        return Err(SessionError::runtime(2000, "no observations"));
    }
    let (codes, n_g) = group_codes(ds, &ivar, &rows)?;
    let mut counts = vec![0usize; n_g];
    for &c in &codes {
        counts[c] += 1;
    }
    let g_min = counts.iter().copied().min().unwrap_or(0);
    let g_max = counts.iter().copied().max().unwrap_or(0);

    let demean = |col: Vec<f64>| -> Vec<f64> {
        if model == XtModel::Fd {
            return col;
        }
        let mut sums = vec![0.0f64; n_g];
        for (v, &c) in col.iter().zip(&codes) {
            sums[c] += v;
        }
        col.iter()
            .zip(&codes)
            .map(|(v, &c)| v - sums[c] / counts[c] as f64)
            .collect()
    };
    let fetch = |name: &str| -> Result<Vec<f64>, SessionError> {
        Ok(demean(extract_numeric_vec(ds, name, &rows)?))
    };
    let y = fetch(&depvar)?;
    let mut exog_cols: Vec<Vec<f64>> = exog.iter().map(|n| fetch(n)).collect::<Result<_, _>>()?;
    let endog_cols: Vec<Vec<f64>> = endog.iter().map(|n| fetch(n)).collect::<Result<_, _>>()?;
    let mut inst_cols: Vec<Vec<f64>> = inst.iter().map(|n| fetch(n)).collect::<Result<_, _>>()?;
    // Black-box (xtivreg2 01.0.17): after the within (fe) or difference (fd, with its
    // constant) transform, regressors collinear with the earlier ones and then excluded
    // instruments collinear with the kept regressors and earlier instruments are dropped left
    // to right, listed in `e(collin)` and left out of `e(b)` (slot #17 Table D4: `t2`-`t5`
    // within a two-week window).
    let mut basis: Vec<Vec<f64>> = Vec::new();
    if model == XtModel::Fd && n > 0 {
        basis.push(vec![1.0 / (n as f64).sqrt(); n]);
    }
    let mut collin: Vec<String> = Vec::new();
    for (names, cols) in [(&mut exog, &mut exog_cols), (&mut inst, &mut inst_cols)] {
        let mut keep = Vec::with_capacity(cols.len());
        for (name, col) in names.iter().zip(cols.iter()) {
            let kept = extend_orthonormal_basis(&mut basis, col);
            if !kept {
                collin.push(name.clone());
            }
            keep.push(kept);
        }
        let mut flags = keep.iter();
        names.retain(|_| *flags.next().unwrap_or(&true));
        let mut flags = keep.iter();
        cols.retain(|_| *flags.next().unwrap_or(&true));
    }
    if inst_cols.len() < endog_cols.len() {
        return Err(SessionError::runtime(
            481,
            "equation not identified; must have at least as many instruments not in the regression as there are instrumented variables",
        ));
    }

    // Factors for clusters and the HAC time / panel structure.
    let mut owned: Vec<OwnedFactorValues> = Vec::new();
    let mut factor_index: HashMap<String, usize> = HashMap::new();
    let mut factor = |name: &str| -> Result<usize, SessionError> {
        if let Some(&i) = factor_index.get(name) {
            return Ok(i);
        }
        owned.push(extract_factor_values(ds, name, &rows)?);
        factor_index.insert(name.to_string(), owned.len() - 1);
        Ok(owned.len() - 1)
    };
    let cluster_dims: Vec<Vec<usize>> = cluster
        .iter()
        .map(|c| factor(c).map(|i| vec![i]))
        .collect::<Result<_, _>>()?;
    let vce = if let Some(bw) = bw {
        let tname = tvar.as_deref().expect("checked above");
        let time = factor(tname)?;
        let panel = factor(&ivar)?;
        Vce::Kernel(KernelVce {
            kernel: kernel.unwrap_or(Kernel::Bartlett),
            bw: Bandwidth::Fixed(bw),
            robust: robust || !cluster_dims.is_empty(),
            cluster: cluster_dims.clone(),
            kiefer: false,
            psd: Psd::None,
            time: TimeVars {
                time,
                panel: Some(panel),
                delta,
            },
        })
    } else if !cluster_dims.is_empty() {
        Vce::Cluster(cluster_dims.clone())
    } else if robust {
        Vce::Robust
    } else {
        Vce::Unadjusted
    };
    let report_constant = model == XtModel::Fd;
    let factor_views: Vec<_> = owned
        .iter()
        .map(OwnedFactorValues::as_factor_values)
        .collect();
    let prep = Prep {
        n,
        factors: factor_views,
        absorb: Vec::new(),
        slope_vars: Vec::new(),
        weights: None,
        weight_kind: crate::estimation::fixreg_bridge::to_fixreg_weight_kind(None),
        vce,
        drop_singletons: false,
        family: Family::Gaussian,
        y_for_sep: None,
        sep_fe: false,
    };
    let cancel = session.cancel_token().clone();
    let ctx = make_ctx(&cancel, session.processors());
    let mut fr_session = FrSession::prepare(prep, &ctx).map_err(map_fixreg_error)?;
    let mut col_slices: Vec<&[f64]> = vec![y.as_slice()];
    col_slices.extend(exog_cols.iter().map(Vec::as_slice));
    col_slices.extend(endog_cols.iter().map(Vec::as_slice));
    col_slices.extend(inst_cols.iter().map(Vec::as_slice));
    let rows_block = fr_session
        .gather(&col_slices, &ctx)
        .map_err(map_fixreg_error)?;
    let layout = Layout {
        nx: exog_cols.len(),
        nendog: endog_cols.len(),
        ninst: inst_cols.len(),
    };
    let dofminus = if model == XtModel::Fe {
        n_g as f64
    } else {
        0.0
    };
    let spec = Spec {
        tol: 1e-8,
        maxiter: 16_000,
        dof: DofOptions::default(),
        noconstant: model == XtModel::Fe,
        want_resid: false,
        want_d: false,
        want_fe: false,
        want_groupvar: false,
        iv: IvOptions {
            first,
            ffirst,
            small,
            report_constant,
            sdofminus: None,
            dofminus,
        },
    };
    let fr = fr_session
        .iv(rows_block, &layout, &spec, &ctx)
        .map_err(map_fixreg_error)?;
    let b_mat = fr
        .matrix("b")
        .ok_or_else(|| SessionError::runtime(198, "fixreg-core missing e(b)"))?;
    let v_mat = fr
        .matrix("V")
        .ok_or_else(|| SessionError::runtime(198, "fixreg-core missing e(V)"))?;
    let mut names: Vec<String> = endog.clone();
    names.extend(exog.iter().cloned());
    if report_constant {
        names.push("_cons".to_string());
    }
    let k = names.len();
    if b_mat.data.len() != k || v_mat.data.len() != k * k {
        return Err(SessionError::runtime(
            198,
            "fixreg-core returned an unexpected coefficient vector",
        ));
    }
    let k_nc = k - usize::from(report_constant);

    let mut scalars: BTreeMap<String, StataScalar> = BTreeMap::new();
    for (name, value) in &fr.scalars {
        if matches!(
            name.as_str(),
            "ic" | "hac_T"
                | "dkraay_bw"
                | "df_a"
                | "df_a_initial"
                | "df_a_redundant"
                | "df_a_nested"
                | "num_singletons"
                | "N_full"
        ) {
            continue;
        }
        let adjusted = if name == "inexog_ct" && report_constant {
            (*value - 1.0).max(0.0)
        } else {
            *value
        };
        if adjusted.is_finite() {
            scalars.insert(name.clone(), StataScalar::from_f64(adjusted));
        } else if matches!(name.as_str(), "F" | "Fp" | "j" | "sargan") {
            scalars.insert(name.clone(), StataScalar::Missing(StataMissing::Dot));
        }
    }
    if noid {
        for name in ["idstat", "iddf", "idp", "cd", "cdf", "widstat", "rkf"] {
            scalars.remove(name);
        }
    }
    let df_m = if model == XtModel::Fe && cluster.is_empty() {
        k_nc + n_g
    } else {
        k_nc
    };
    scalars.insert("df_m".into(), StataScalar::from_f64(df_m as f64));
    scalars.insert("df_b".into(), StataScalar::from_f64(k_nc as f64));
    scalars.insert("N_g".into(), StataScalar::from_f64(n_g as f64));
    scalars.insert("g_min".into(), StataScalar::from_f64(g_min as f64));
    scalars.insert("g_max".into(), StataScalar::from_f64(g_max as f64));
    scalars.insert("g_avg".into(), StataScalar::from_f64(n as f64 / n_g as f64));
    if let Some(rmse) = fr.scalar("rmse") {
        scalars.insert("sigma_e".into(), num_scalar(rmse));
    }
    if model == XtModel::Fe {
        scalars.insert("df_a".into(), StataScalar::from_f64(n_g as f64));
        scalars.insert("singleton".into(), StataScalar::from_f64(singletons as f64));
    }

    let mut macros: BTreeMap<String, String> = BTreeMap::new();
    let insts: Vec<String> = inst.iter().chain(&exog).cloned().collect();
    macros.insert("cmd".into(), "xtivreg2".into());
    macros.insert("cmdline".into(), format!("xtivreg2 {}", rest.trim()));
    macros.insert("ivar".into(), ivar.clone());
    if let Some(t) = &tvar {
        macros.insert("tvar".into(), t.clone());
    }
    macros.insert("predict".into(), "xtivreg2_p".into());
    macros.insert("version".into(), "01.0.17".into());
    macros.insert(
        "xtmodel".into(),
        match model {
            XtModel::Fe => "fe",
            XtModel::Fd => "fd",
        }
        .into(),
    );
    macros.insert("ivreg2cmd".into(), "ivreg2".into());
    macros.insert("ranktestcmd".into(), "ranktest".into());
    macros.insert("title".into(), "IV (2SLS) estimation".into());
    macros.insert("model".into(), "iv".into());
    macros.insert("partialsmall".into(), "small".into());
    macros.insert("properties".into(), "b V".into());
    macros.insert("marginsok".into(), "XB default".into());
    macros.insert("marginsnotok".into(), "Residuals SCores".into());
    // Black-box (xtivreg2 01.0.17): `instd` / `inexog` / `exexog` keep the lists as typed,
    // `insts` the instruments used; the `1` lists (after dropping) exist only when something
    // was dropped, and no `0` list is set.
    macros.insert("depvar".into(), depvar.clone());
    if !endog_typed.is_empty() {
        macros.insert("instd".into(), endog_typed.join(" "));
    }
    if !exog_typed.is_empty() {
        macros.insert("inexog".into(), exog_typed.join(" "));
    }
    if !inst_typed.is_empty() {
        macros.insert("exexog".into(), inst_typed.join(" "));
    }
    macros.insert("insts".into(), insts.join(" "));
    if !collin.is_empty() || !dups.is_empty() {
        if !endog.is_empty() {
            macros.insert("instd1".into(), endog.join(" "));
        }
        if !exog.is_empty() {
            macros.insert("inexog1".into(), exog.join(" "));
        }
        if !inst.is_empty() {
            macros.insert("exexog1".into(), inst.join(" "));
        }
    }
    if !collin.is_empty() {
        macros.insert("collin".into(), collin.join(" "));
    }
    if !dups.is_empty() {
        macros.insert("dups".into(), dups.join(" "));
    }
    if small {
        macros.insert("small".into(), "small".into());
    }
    let hac_v = if !cluster.is_empty() {
        macros.insert("vcetype".into(), "Robust".into());
        macros.insert("vce".into(), "robust cluster".into());
        macros.insert("clustvar".into(), cluster.join(" "));
        format!(
            "Statistics robust to heteroskedasticity and clustering on {}",
            cluster.join(" and ")
        )
    } else if robust {
        macros.insert("vcetype".into(), "Robust".into());
        macros.insert("vce".into(), "robust".into());
        if bw.is_some() {
            "Statistics robust to heteroskedasticity and autocorrelation".to_string()
        } else {
            "Statistics robust to heteroskedasticity".to_string()
        }
    } else if bw.is_some() {
        "Statistics robust to autocorrelation".to_string()
    } else {
        "Statistics consistent for homoskedasticity only".to_string()
    };
    if let Some(bw) = bw {
        let kern = kernel.unwrap_or(Kernel::Bartlett);
        macros.insert("kernel".into(), kern.name().to_string());
        scalars.insert("bw".into(), StataScalar::from_f64(bw));
    }
    macros.insert("hacsubtitleV".into(), hac_v);
    macros.insert(
        "hacsubtitleB".into(),
        "Estimates efficient for homoskedasticity only".into(),
    );

    // Instrument-space matrices e(S) / e(W) and the identification eigenvalues.
    let mut inst_names = insts.clone();
    if report_constant {
        inst_names.push("_cons".to_string());
    }
    let mut extra = BTreeMap::new();
    for name in ["S", "W"] {
        if let Some(m) = fr.matrix(name)
            && m.data.len() == inst_names.len() * inst_names.len()
        {
            let dm = Dm {
                r: inst_names.len(),
                c: inst_names.len(),
                d: m.data.clone(),
            };
            let stripes = plain_stripes(&inst_names);
            extra.insert(name.to_string(), dm_to_matrix(&dm, &stripes, &stripes));
        }
    }
    if !noid {
        for name in ["cdev", "ccev"] {
            if let Some(m) = fr.matrix(name) {
                let dm = Dm {
                    r: m.rows,
                    c: m.cols,
                    d: m.data.clone(),
                };
                let rows_s: Vec<(String, String)> = (1..=m.rows)
                    .map(|i| (String::new(), format!("r{i}")))
                    .collect();
                let cols_s: Vec<(String, String)> = (1..=m.cols)
                    .map(|i| (String::new(), format!("c{i}")))
                    .collect();
                extra.insert(name.to_string(), dm_to_matrix(&dm, &rows_s, &cols_s));
            }
        }
    }
    if (first || ffirst)
        && let Some(m) = fr.matrix("first")
    {
        let dm = Dm {
            r: m.rows,
            c: m.cols,
            d: m.data.clone(),
        };
        let rows_s: Vec<(String, String)> = (1..=m.rows)
            .map(|i| (String::new(), format!("r{i}")))
            .collect();
        extra.insert(
            "first".to_string(),
            dm_to_matrix(&dm, &rows_s, &plain_stripes(&endog)),
        );
    }

    let design = combined_design(session.dataset(), &sample, &endog, &exog, report_constant)?;
    let mut esample = vec![false; session.dataset().n_obs()];
    for &r in &rows {
        esample[r] = true;
    }
    let result = EstimationResult {
        cmd: "xtivreg2".into(),
        depvar,
        title: "IV (2SLS) estimation".into(),
        stripes: plain_stripes(&names),
        b: b_mat.data.clone(),
        v: v_mat.data.clone(),
        scalars,
        macros,
        extra_matrices: extra,
        esample,
        design,
        absorbed_fe: Vec::new(),
        absorbed_constant_shift: 0.0,
        prediction_link: PredictionLink::Linear,
        use_t_dist: small,
        areg_sample_signature: None,
        ml_model: None,
        anova_state: None,
    };
    result.publish_to_session(session)
}

/// Fitted design `[endog..., exog..., _cons?]` over plain (or time-series) variable names.
fn combined_design(
    dataset: &StataDataset,
    sample: &SampleIndexMap,
    endog: &[String],
    exog: &[String],
    constant: bool,
) -> Result<FittedDesignSpec, SessionError> {
    let endog_exp_str =
        crate::estimation::factor::expand_plain_wildcards(dataset, &endog.join(" "))?;
    let exog_exp_str = crate::estimation::factor::expand_plain_wildcards(dataset, &exog.join(" "))?;
    let endog_exp = expand_design_matrix(
        dataset,
        sample,
        &parse_factor_varlist(&endog_exp_str)?,
        "",
        false,
    )?;
    let exog_exp = expand_design_matrix(
        dataset,
        sample,
        &parse_factor_varlist(&exog_exp_str)?,
        "",
        constant,
    )?;
    let mut columns = endog_exp.spec.columns.clone();
    columns.extend(exog_exp.spec.columns.clone());
    let mut factor_levels = endog_exp.spec.factor_levels.clone();
    factor_levels.extend(exog_exp.spec.factor_levels.clone());
    Ok(FittedDesignSpec {
        equation: String::new(),
        columns,
        factor_levels,
        include_constant: constant,
        aliases: None,
        alias_snapshot: None,
    })
}

// =============================================================================================
// condivreg
// =============================================================================================

/// Weak-instrument-robust statistics at one hypothesized value.
#[derive(Debug, Clone, Copy)]
struct CondStats {
    qs: f64,
    qt: f64,
    qst: f64,
}

impl CondStats {
    fn lm(self) -> f64 {
        if self.qt > 0.0 {
            self.qst * self.qst / self.qt
        } else {
            0.0
        }
    }

    fn lr(self) -> f64 {
        let disc = (self.qs + self.qt).powi(2) - 4.0 * (self.qs * self.qt - self.qst * self.qst);
        0.5 * (self.qs - self.qt + disc.max(0.0).sqrt())
    }
}

/// Reduced-form pieces of `condivreg`: `A = Y'P_Z Y` and the error covariance `Omega` of
/// `Y = (y, x)` with the exogenous regressors partialled out.
struct CondModel {
    a: Dm,
    omega: Dm,
    omega_inv: Dm,
    k: usize,
}

impl CondModel {
    /// Statistics at the direction `phi` (`b0 = (cos phi, -sin phi)`, i.e. `beta0 = tan phi`).
    fn stats_at(&self, phi: f64) -> CondStats {
        let b = [phi.cos(), -phi.sin()];
        let a0 = [phi.sin(), phi.cos()];
        let bob = self.omega.quad(&b);
        let oa = [
            self.omega_inv.at(0, 0) * a0[0] + self.omega_inv.at(0, 1) * a0[1],
            self.omega_inv.at(1, 0) * a0[0] + self.omega_inv.at(1, 1) * a0[1],
        ];
        let aoa = a0[0] * oa[0] + a0[1] * oa[1];
        let qs = self.a.quad(&b) / bob;
        let qt = self.a.quad(&oa) / aoa;
        let ab = [
            self.a.at(0, 0) * oa[0] + self.a.at(0, 1) * oa[1],
            self.a.at(1, 0) * oa[0] + self.a.at(1, 1) * oa[1],
        ];
        let qst = (b[0] * ab[0] + b[1] * ab[1]) / (bob * aoa).sqrt();
        CondStats { qs, qt, qst }
    }

    fn p_ar(&self, s: CondStats) -> f64 {
        chi2tail(self.k as f64, s.qs)
    }

    fn p_lm(s: CondStats) -> f64 {
        chi2tail(1.0, s.lm())
    }

    fn p_lr(&self, s: CondStats) -> f64 {
        clr_pvalue(self.k, s.lr(), s.qt)
    }
}

/// Gauss–Legendre nodes and weights on `[-1, 1]`.
fn gauss_legendre(n: usize) -> Vec<(f64, f64)> {
    let mut out = Vec::with_capacity(n);
    for i in 1..=n {
        let mut x = (std::f64::consts::PI * (i as f64 - 0.25) / (n as f64 + 0.5)).cos();
        let mut dp = 0.0;
        for _ in 0..100 {
            let (mut p0, mut p1) = (1.0f64, x);
            for j in 2..=n {
                let p2 = ((2 * j - 1) as f64 * x * p1 - (j - 1) as f64 * p0) / j as f64;
                p0 = p1;
                p1 = p2;
            }
            dp = n as f64 * (x * p1 - p0) / (x * x - 1.0);
            let dx = p1 / dp;
            x -= dx;
            if dx.abs() < 1e-16 {
                break;
            }
        }
        out.push((x, 2.0 / ((1.0 - x * x) * dp * dp)));
    }
    out
}

/// Conditional likelihood-ratio p-value `P(LR > lr | QT = qt)` (Andrews, Moreira & Stock):
/// `2 K4 Int_0^{pi/2} chi2tail(k, (qt + lr) / (1 + qt sin^2 t / lr)) cos^{k-2} t dt`.
fn clr_pvalue(k: usize, lr: f64, qt: f64) -> f64 {
    if k <= 1 || lr <= 0.0 {
        return chi2tail(1.0, lr.max(0.0));
    }
    let kf = k as f64;
    let ln_k4 = statrs::function::gamma::ln_gamma(kf / 2.0)
        - 0.5 * std::f64::consts::PI.ln()
        - statrs::function::gamma::ln_gamma((kf - 1.0) / 2.0);
    let k4 = ln_k4.exp();
    thread_local! {
        static NODES: Vec<(f64, f64)> = gauss_legendre(40);
    }
    let panels = 16usize;
    let width = std::f64::consts::FRAC_PI_2 / panels as f64;
    let mut total = 0.0;
    NODES.with(|nodes| {
        for p in 0..panels {
            let lo = p as f64 * width;
            for &(x, w) in nodes {
                let t = lo + 0.5 * width * (x + 1.0);
                let s = t.sin();
                let arg = (qt + lr) / (1.0 + qt * s * s / lr);
                total += 0.5 * width * w * chi2tail(kf, arg) * t.cos().powf(kf - 2.0);
            }
        }
    });
    (2.0 * k4 * total).clamp(0.0, 1.0)
}

/// A confidence set over the real line: its shape code and finite endpoints.
#[derive(Debug, Clone, PartialEq)]
struct ConfSet {
    kind: u8,
    points: Vec<f64>,
}

/// The directions `b0` that maximize and minimize `qs`, scaled to `b0' Omega b0 = 1`, and the values
/// there. `theta` is the angle from the minimizer (the LIML estimate), and with
/// `s = (qs_max - qs_min) sin^2 theta`: `qs = qs_min + s`, `qt = qs_max - s` and `lr = s`. Neither
/// the units of the variables nor the strength of the instruments change the range of `theta`.
struct CondAxes {
    qs_max: f64,
    qs_min: f64,
    b_max: [f64; 2],
    b_min: [f64; 2],
}

impl CondModel {
    fn axes(&self) -> CondAxes {
        let l11 = self.omega.at(0, 0).sqrt();
        let l21 = self.omega.at(0, 1) / l11;
        let l22 = (self.omega.at(1, 1) - l21 * l21).sqrt();
        let unwhiten = |v: [f64; 2]| [(v[0] - l21 * v[1] / l22) / l11, v[1] / l22];
        let (e1, e2) = (unwhiten([1.0, 0.0]), unwhiten([0.0, 1.0]));
        let (m11, m22) = (self.a.quad(&e1), self.a.quad(&e2));
        let m12 = (0..2)
            .map(|i| e1[i] * (self.a.at(i, 0) * e2[0] + self.a.at(i, 1) * e2[1]))
            .sum::<f64>();
        let turn = 0.5 * (2.0 * m12).atan2(m11 - m22);
        let b_max = unwhiten([turn.cos(), turn.sin()]);
        let b_min = unwhiten([-turn.sin(), turn.cos()]);
        CondAxes {
            qs_max: self.a.quad(&b_max),
            qs_min: self.a.quad(&b_min).max(0.0),
            b_max,
            b_min,
        }
    }

    /// The set of `beta0` where `margin <= 0`, whose boundary is `theta = +-angle` for each of
    /// `angles`. Of two intervals the one around the LIML estimate comes first.
    fn conf_set(
        &self,
        axes: &CondAxes,
        angles: &[f64],
        margin: impl Fn(CondStats) -> f64,
    ) -> ConfSet {
        let unbounded = margin(self.stats_at(std::f64::consts::FRAC_PI_2)) <= 0.0;
        let mut points: Vec<f64> = angles
            .iter()
            .flat_map(|&angle| [angle, -angle])
            .map(|angle| {
                let (s, c) = angle.sin_cos();
                let b = [0, 1].map(|i| c * axes.b_min[i] + s * axes.b_max[i]);
                -b[1] / b[0]
            })
            .collect();
        let around_liml = if unbounded { points.len() } else { 2 };
        points
            .chunks_mut(around_liml.max(1))
            .for_each(|part| part.sort_by(f64::total_cmp));
        let kind = match (points.len(), unbounded) {
            (0, false) => 1,
            (2, false) => 2,
            (0, true) => 3,
            (2, true) => 4,
            (_, true) => 5,
            (_, false) => 6,
        };
        ConfSet { kind, points }
    }

    fn ar_set(&self, axes: &CondAxes, crit: f64) -> ConfSet {
        let share = (crit - axes.qs_min) / (axes.qs_max - axes.qs_min);
        let angle = (share > 0.0 && share < 1.0).then(|| share.sqrt().asin());
        self.conf_set(axes, angle.as_slice(), |s| s.qs - crit)
    }

    /// `lm <= crit` is a quadratic in `sin^2 theta`, so the set has a second part around the
    /// maximizer of `qs`. It shrinks to one point when there is one instrument.
    fn lm_set(&self, axes: &CondAxes, crit: f64) -> ConfSet {
        let d = axes.qs_max - axes.qs_min;
        let disc = (d - crit).powi(2) - 4.0 * crit * axes.qs_min;
        let mut angles = Vec::new();
        if d > crit && disc > 0.0 {
            let root = disc.sqrt();
            let inner = 2.0 * crit * axes.qs_max / (d * (d + crit + root));
            angles.push(inner.sqrt().asin());
            if self.k > 1 {
                let outer = 2.0 * crit * axes.qs_min / (d * (d - crit + root));
                angles.push(outer.sqrt().acos());
            }
        }
        self.conf_set(axes, &angles, |s| s.lm() - crit)
    }

    /// The set is one interval around the LIML estimate on the projective line (Mikusheva 2010),
    /// so its boundary is one angle.
    fn lr_set(&self, axes: &CondAxes, alpha: f64) -> ConfSet {
        let d = axes.qs_max - axes.qs_min;
        let rejects = |angle: f64| {
            let lr = d * angle.sin().powi(2);
            clr_pvalue(self.k, lr, axes.qs_max - lr) < alpha
        };
        let (mut lo, mut hi) = (0.0, std::f64::consts::FRAC_PI_2);
        let mut angle = None;
        if rejects(hi) {
            loop {
                let mid = 0.5 * (lo + hi);
                if mid <= lo || mid >= hi {
                    break;
                }
                if rejects(mid) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            angle = Some(lo);
        }
        self.conf_set(axes, angle.as_slice(), |s| alpha - self.p_lr(s))
    }
}

/// Execute `condivreg depvar [exog] (endog = inst) [if] [in] [, options]`.
#[allow(clippy::too_many_lines)]
pub fn exec_condivreg(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (main, opts_raw) = split_options(rest);
    let mut ar = false;
    let mut lm = false;
    let mut liml = false;
    let mut level = crate::estimation::result::DEFAULT_CONFIDENCE_LEVEL;
    let mut h0 = 0.0f64;
    for opt in parse_options(opts_raw)? {
        let lower = opt.name.to_ascii_lowercase();
        match lower.as_str() {
            "ar" => {
                opt.no_arg()?;
                ar = true;
            }
            "lm" => {
                opt.no_arg()?;
                lm = true;
            }
            "liml" => {
                opt.no_arg()?;
                liml = true;
            }
            "2sls" => {
                opt.no_arg()?;
                liml = false;
            }
            "test" => h0 = number_arg(&opt)?,
            // `interval` only rewords the displayed region ("confidence interval"); the posted
            // results are unchanged.
            "noinstcons" | "interval" => opt.no_arg()?,
            other if opt_is(other, "level", 1) => {
                level = parse_level_option(opt.arg.as_deref())?;
            }
            other if opt_is(other, "noconstant", 3) => {
                // Black-box condivreg: `nocons` aborts with r(503) (conformability).
                return Err(SessionError::runtime(503, "conformability error"));
            }
            _ => {
                return Err(SessionError::option_not_allowed(&opt.name));
            }
        }
    }
    let (body, weight) = extract_weight_clause(main)?;
    if weight.is_some() {
        return Err(SessionError::runtime(101, "weights not allowed"));
    }
    let (varlist_raw, if_expr, in_range) = extract_if_in(&body)?;
    let vars = parse_iv_varlist(session.dataset(), &varlist_raw, false)?;
    if vars.endog.len() != 1 {
        return Err(SessionError::runtime(
            103,
            "condivreg allows exactly one endogenous regressor",
        ));
    }
    if vars.inst.is_empty() {
        return Err(SessionError::runtime(
            481,
            "equation not identified; must have at least as many instruments not in the regression as there are instrumented variables",
        ));
    }
    let mut numeric = vec![vars.depvar.clone()];
    numeric.extend(vars.exog.iter().cloned());
    numeric.extend(vars.endog.iter().cloned());
    numeric.extend(vars.inst.iter().cloned());
    let sample = build_estimation_sample(
        session,
        &SampleRoleSpec {
            if_expr,
            in_range,
            required_numeric_vars: numeric,
            required_any_type_vars: Vec::new(),
            weight: None,
        },
    )?;
    let ds = session.dataset();
    let rows = sample.kept_rows();
    let n = rows.len();
    if n == 0 {
        return Err(SessionError::runtime(2000, "no observations"));
    }
    let fetch = |name: &str| extract_numeric_vec(ds, name, rows);
    let y = fetch(&vars.depvar)?;
    let x = fetch(&vars.endog[0])?;
    let mut exog_cols: Vec<Vec<f64>> = vars
        .exog
        .iter()
        .map(|nm| fetch(nm))
        .collect::<Result<_, _>>()?;
    exog_cols.push(vec![1.0; n]);
    let z_cols: Vec<Vec<f64>> = vars
        .inst
        .iter()
        .map(|nm| fetch(nm))
        .collect::<Result<_, _>>()?;
    let k = z_cols.len();
    let p = exog_cols.len();
    let nf = n as f64;

    // --- Point estimates: 2SLS and LIML over regressors [x, exog, _cons].
    let mut xr: Vec<Vec<f64>> = vec![x.clone()];
    xr.extend(exog_cols.iter().cloned());
    let mut zr: Vec<Vec<f64>> = z_cols.clone();
    zr.extend(exog_cols.iter().cloned());
    let kk = xr.len();
    let zz_inv = Dm::cross(&zr, &zr)
        .inv()
        .ok_or_else(|| SessionError::runtime(2000, "collinear instruments"))?;
    let zx = Dm::cross(&zr, &xr);
    let zy = Dm::cross(&zr, std::slice::from_ref(&y));
    let xpx = zx.t().mul(&zz_inv).mul(&zx);
    let xpy = zx.t().mul(&zz_inv).mul(&zy);
    let xx = Dm::cross(&xr, &xr);
    let xy = Dm::cross(&xr, std::slice::from_ref(&y));

    // Reduced form with the exogenous regressors partialled out.
    let yx = partial_out(&[y.clone(), x.clone()], &exog_cols)?;
    let zp = partial_out(&z_cols, &exog_cols)?;
    let zpzp_inv = Dm::cross(&zp, &zp)
        .inv()
        .ok_or_else(|| SessionError::runtime(2000, "collinear instruments"))?;
    let zpy = Dm::cross(&zp, &yx);
    let a = zpy.t().mul(&zpzp_inv).mul(&zpy);
    let w0 = Dm::cross(&yx, &yx);
    let w1 = w0.add(&a, -1.0);
    // LIML kappa: the smallest root of det(W0 - kappa W1) = 0.
    let (a11, a12, a22) = (w0.at(0, 0), w0.at(0, 1), w0.at(1, 1));
    let (e11, e12, e22) = (w1.at(0, 0), w1.at(0, 1), w1.at(1, 1));
    let qa = e11 * e22 - e12 * e12;
    let qb = -(a11 * e22 + a22 * e11 - 2.0 * a12 * e12);
    let qc = a11 * a22 - a12 * a12;
    let kappa = (-qb - (qb * qb - 4.0 * qa * qc).max(0.0).sqrt()) / (2.0 * qa);

    let solve = |lhs: &Dm, rhs: &Dm| -> Result<(Vec<f64>, Dm), SessionError> {
        let inv = lhs
            .inv()
            .ok_or_else(|| SessionError::runtime(2000, "collinear regressors"))?;
        let b = inv.mul(rhs);
        Ok(((0..kk).map(|i| b.at(i, 0)).collect(), inv))
    };
    let (b_2sls, inv_2sls) = solve(&xpx, &xpy)?;
    let liml_lhs = xx.scale(1.0 - kappa).add(&xpx, kappa);
    let liml_rhs = xy.scale(1.0 - kappa).add(&xpy, kappa);
    let (b_liml, inv_liml) = solve(&liml_lhs, &liml_rhs)?;
    let (b, inv) = if liml {
        (b_liml.clone(), inv_liml)
    } else {
        (b_2sls, inv_2sls)
    };
    let resid: Vec<f64> = (0..n)
        .map(|i| y[i] - (0..kk).map(|j| b[j] * xr[j][i]).sum::<f64>())
        .collect();
    let rss = dot(&resid, &resid);
    let ybar = y.iter().sum::<f64>() / nf;
    let tss: f64 = y.iter().map(|v| (v - ybar) * (v - ybar)).sum();
    let df_r = nf - kk as f64;
    let sigma2 = rss / df_r;
    // Black-box condivreg: the LIML covariance scales by rss / N, 2SLS by rss / (N - K).
    let mut v = inv.scale(if liml { rss / nf } else { sigma2 });
    v.symmetrize();
    let df_m = (kk - 1) as f64;
    let nc: Vec<usize> = (0..kk - 1).collect();
    let mut v_nc = Dm::zeros(nc.len(), nc.len());
    for (i, &a_i) in nc.iter().enumerate() {
        for (j, &b_j) in nc.iter().enumerate() {
            v_nc.set(i, j, v.at(a_i, b_j));
        }
    }
    let wald = v_nc.inv().map_or(f64::NAN, |vi| vi.quad(&b[..kk - 1]));
    let r2 = 1.0 - rss / tss;

    // --- First stage: x on [Z, exog, _cons].
    let fs_full = partial_out(std::slice::from_ref(&x), &zr)?;
    let fs_restricted = partial_out(std::slice::from_ref(&x), &exog_cols)?;
    let rss_u = dot(&fs_full[0], &fs_full[0]);
    let rss_r = dot(&fs_restricted[0], &fs_restricted[0]);
    let xbar = x.iter().sum::<f64>() / nf;
    let tss_x: f64 = x.iter().map(|v| (v - xbar) * (v - xbar)).sum();
    let df_r_first = nf - (k + p) as f64;
    let f_first = ((rss_r - rss_u) / k as f64) / (rss_u / df_r_first);
    let r2_first = 1.0 - rss_u / tss_x;

    // --- Weak-instrument-robust tests and confidence sets.
    let omega = w1.scale(1.0 / (nf - (k + p) as f64 - 1.0));
    let omega_inv = omega
        .inv()
        .ok_or_else(|| SessionError::runtime(2000, "singular reduced-form covariance"))?;
    let cm = CondModel {
        a,
        omega,
        omega_inv,
        k,
    };
    let at_h0 = cm.stats_at(h0.atan());
    let alpha = 1.0 - level / 100.0;
    let axes = cm.axes();
    let lr_set = cm.lr_set(&axes, alpha);
    let ar_set = ar.then(|| cm.ar_set(&axes, invchi2(k as f64, level / 100.0)));
    let lm_set = lm.then(|| cm.lm_set(&axes, invchi2(1.0, level / 100.0)));

    // --- Post e().
    let mut names: Vec<String> = vec![vars.endog[0].clone()];
    names.extend(vars.exog.iter().cloned());
    names.push("_cons".to_string());
    let mut scalars: BTreeMap<String, StataScalar> = BTreeMap::new();
    let mut put = |name: &str, value: f64| {
        scalars.insert(name.to_string(), num_scalar(value));
    };
    put("N", nf);
    put("df_m", df_m);
    put("df_r", df_r);
    if liml {
        put("wald", wald);
    } else {
        put("F", wald / df_m);
    }
    put("H0_b", h0);
    put("r2", r2);
    put("r2_a", 1.0 - (1.0 - r2) * (nf - 1.0) / df_r);
    put("rmse", sigma2.sqrt());
    put("mss", tss - rss);
    put("rss", rss);
    put("F_first", f_first);
    put("df_m_first", k as f64);
    put("df_r_first", df_r_first);
    put("r2_first", r2_first);
    put(
        "r2_a_first",
        1.0 - (1.0 - r2_first) * (nf - 1.0) / df_r_first,
    );
    put("b_instd_liml", b_liml[0]);
    put("level", level);
    put("p_LR", cm.p_lr(at_h0));
    if ar {
        put("p_AR", cm.p_ar(at_h0));
    }
    if lm {
        put("p_LM", CondModel::p_lm(at_h0));
    }
    let mut macros: BTreeMap<String, String> = BTreeMap::new();
    let mut post_set = |prefix: &str, set: &ConfSet| {
        for (i, v) in set.points.iter().enumerate() {
            scalars.insert(format!("{prefix}_x{}", i + 1), num_scalar(*v));
        }
        macros.insert(format!("{prefix}_type"), set.kind.to_string());
    };
    post_set("LR", &lr_set);
    if let Some(set) = &ar_set {
        post_set("AR", set);
    }
    if let Some(set) = &lm_set {
        post_set("LM", set);
    }
    macros.insert("cmd".into(), "condivreg".into());
    macros.insert("cons".into(), "yes".into());
    macros.insert("instcons".into(), "yes".into());
    macros.insert("model".into(), if liml { "liml" } else { "2sls" }.into());
    macros.insert("instd".into(), vars.endog[0].clone());
    macros.insert(
        "insts".into(),
        format!("{} {}", vars.exog.join(" "), vars.inst.join(" ")),
    );
    macros.insert("inst".into(), vars.inst.join(" "));
    if !vars.exog.is_empty() {
        macros.insert("exog".into(), vars.exog.join(" "));
    }
    macros.insert("depvar".into(), vars.depvar.clone());
    macros.insert("properties".into(), "b V".into());

    let design = combined_design(ds, &sample, &vars.endog, &vars.exog, true)?;
    let result = EstimationResult {
        cmd: "condivreg".into(),
        depvar: vars.depvar.clone(),
        title: "Instrumental variables (2SLS) regression".into(),
        stripes: plain_stripes(&names),
        b,
        v: v.d,
        scalars,
        macros,
        extra_matrices: BTreeMap::new(),
        esample: sample.kept_mask(),
        design,
        absorbed_fe: Vec::new(),
        absorbed_constant_shift: 0.0,
        prediction_link: PredictionLink::Linear,
        use_t_dist: true,
        areg_sample_signature: None,
        ml_model: None,
        anova_state: None,
    };
    result.publish_to_session_at_level(session, level)?;
    if session.output_enabled() {
        let describe = |label: &str, set: &ConfSet| -> String {
            let pts = &set.points;
            let body = match set.kind {
                1 => "empty set".to_string(),
                2 => format!("[{:.6}, {:.6}]", pts[0], pts[1]),
                3 => "(-inf, +inf)".to_string(),
                4 => format!("(-inf, {:.6}] U [{:.6}, +inf)", pts[0], pts[1]),
                5 => format!(
                    "(-inf, {:.6}] U [{:.6}, {:.6}] U [{:.6}, +inf)",
                    pts[0], pts[1], pts[2], pts[3]
                ),
                _ => format!(
                    "[{:.6}, {:.6}] U [{:.6}, {:.6}]",
                    pts[0], pts[1], pts[2], pts[3]
                ),
            };
            format!("{label:<14} {body}")
        };
        session.write_output_line(&format!(
            "Confidence sets based on weak-instrument-robust tests ({}%)",
            crate::session::format_macro_number(level)
        ));
        if let Some(set) = &ar_set {
            session.write_output_line(&describe("Anderson-Rubin", set));
        }
        if let Some(set) = &lm_set {
            session.write_output_line(&describe("Score (LM)", set));
        }
        session.write_output_line(&describe("Conditional LR", &lr_set));
    }
    Ok(())
}

// =============================================================================================
// avar
// =============================================================================================

/// Execute `avar (e-vars) (z-vars) [if] [in] [weight] [, options]`.
#[allow(clippy::too_many_lines)]
pub fn exec_avar(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    // Replay (`avar`, `avar, version`): report the emulated SSC avar 1.0.07 version in
    // `r(version)`, which `weakiv`'s `checkversion_avar` requires (else it exits r(601)).
    let trimmed = rest.trim();
    if trimmed.is_empty() || trimmed.starts_with(',') {
        // Black-box: r() is cleared before the options are checked (`avar, robust` is r(198)
        // with r() empty).
        session.r_returns_mut().clear();
        for opt in parse_options(split_options(rest).1)? {
            let lower = opt.name.to_ascii_lowercase();
            if opt.arg.is_some() || !opt_is(&lower, "version", 3) {
                return Err(SessionError::option_not_allowed(&lower));
            }
        }
        const AVAR_VERSION: &str = "01.0.07";
        session.write_output_line(AVAR_VERSION);
        let r = session.r_returns_mut();
        r.clear();
        r.set_macro("version", AVAR_VERSION);
        return Ok(());
    }
    let (main, opts_raw) = split_options(rest);
    let mut robust = false;
    let mut cluster: Vec<String> = Vec::new();
    let mut bw: Option<f64> = None;
    let mut kernel: Option<Kernel> = None;
    let mut dkraay: Option<f64> = None;
    let mut kiefer = false;
    let mut center = false;
    let mut noconstant = false;
    let mut dofminus = 0.0f64;
    let mut psd = 0u8;
    for opt in parse_options(opts_raw)? {
        let lower = opt.name.to_ascii_lowercase();
        match lower.as_str() {
            // weakiv passes its unset `bw()` / `kernel()` through empty (`bw() kernel()`); the
            // SSC avar treats an empty argument as the option not given.
            other
                if (other == "bw" || opt_is(other, "kernel", 3))
                    && opt.arg.as_deref().is_some_and(|a| a.trim().is_empty()) => {}
            "bw" => {
                // Black-box: a non-numeric bandwidth is r(102), a non-positive one r(198).
                let v = number_arg(&opt).map_err(|_| SessionError::runtime(102, "bw() invalid"))?;
                if v <= 0.0 {
                    return Err(SessionError::runtime(198, "bw() must be positive"));
                }
                bw = Some(v);
            }
            "dkraay" => {
                let v = number_arg(&opt)?;
                // Black-box: `dkraay(0)` is the option not given; a negative or fractional
                // bandwidth is r(198).
                if v < 0.0 || v.fract() != 0.0 {
                    return Err(SessionError::runtime(198, "dkraay() must be positive"));
                }
                dkraay = (v > 0.0).then_some(v);
            }
            "kiefer" => {
                opt.no_arg()?;
                kiefer = true;
            }
            "center" => {
                opt.no_arg()?;
                center = true;
            }
            "dofminus" => dofminus = number_arg(&opt)?,
            "psd0" => {
                opt.no_arg()?;
                psd = 1;
            }
            "psda" => {
                opt.no_arg()?;
                psd = 2;
            }
            other if opt_is(other, "robust", 1) => {
                opt.no_arg()?;
                robust = true;
            }
            other if opt_is(other, "cluster", 2) => {
                let raw = opt.arg.as_deref().unwrap_or_default();
                cluster = resolve_varlist(session.dataset(), raw, false)?;
                if cluster.len() > 2 {
                    return Err(SessionError::runtime(
                        198,
                        "at most two cluster variables allowed",
                    ));
                }
            }
            other if opt_is(other, "kernel", 3) => kernel = Some(kernel_from_opt(&opt)?),
            other if opt_is(other, "noconstant", 3) => {
                opt.no_arg()?;
                noconstant = true;
            }
            _ => {
                return Err(SessionError::option_not_allowed(&opt.name));
            }
        }
    }
    if kiefer && (robust || !cluster.is_empty() || bw.is_some() || dkraay.is_some()) {
        return Err(SessionError::runtime(
            198,
            "kiefer may not be combined with robust, cluster, bw or dkraay",
        ));
    }
    if dkraay.is_some() && (!cluster.is_empty() || bw.is_some()) {
        return Err(SessionError::runtime(
            198,
            "dkraay() may not be combined with cluster() or bw()",
        ));
    }
    if kernel.is_some() && bw.is_none() && dkraay.is_none() {
        return Err(SessionError::runtime(102, "kernel() requires bw()"));
    }
    let (body, weight) = extract_weight_clause(main)?;
    let (varlist_raw, if_expr, in_range) = extract_if_in(&body)?;
    let (e_vars, z_vars) = parse_avar_lists(session.dataset(), &varlist_raw)?;
    let need_time = bw.is_some() || dkraay.is_some() || kiefer;
    let tvar = session.dataset().ts_var().map(str::to_string);
    let pvar = session.dataset().ts_panel().map(str::to_string);
    // Black-box SSC avar 1.0.07: `dkraay()` / `kiefer` need an `xtset` panel (else r(198)),
    // and a bandwidth without a time variable is r(5).
    if (dkraay.is_some() || kiefer) && pvar.is_none() {
        return Err(SessionError::runtime(
            198,
            "dkraay() and kiefer require panel data; use xtset",
        ));
    }
    if need_time && tvar.is_none() {
        return Err(SessionError::runtime(
            5,
            "time variable not set; use tsset or xtset",
        ));
    }
    if let Some(w) = &weight
        && w.kind == WeightKind::Importance
    {
        return Err(SessionError::runtime(101, "iweights not allowed"));
    }
    let delta = ts_delta(session.dataset());
    let mut numeric: Vec<String> = e_vars.iter().chain(&z_vars).cloned().collect();
    if need_time && let Some(t) = &tvar {
        numeric.push(t.clone());
    }
    let mut any_type = cluster.clone();
    if need_time && let Some(pv) = &pvar {
        any_type.push(pv.clone());
    }
    let sample = build_estimation_sample(
        session,
        &SampleRoleSpec {
            if_expr,
            in_range,
            required_numeric_vars: numeric,
            required_any_type_vars: any_type,
            weight: weight.clone(),
        },
    )?;
    let ds = session.dataset();
    let rows = sample.kept_rows().to_vec();
    let n = rows.len();
    if n == 0 {
        return Err(SessionError::runtime(2000, "no observations"));
    }
    let nf = n as f64;
    // Analytic / probability weights are normalized to sum to N; frequency weights expand N.
    let (wts, n_eff) = match (sample.weights(), sample.weight_kind()) {
        (Some(ws), Some(WeightKind::Frequency)) => (ws.to_vec(), ws.iter().sum::<f64>()),
        (Some(ws), Some(_)) => {
            let sum: f64 = ws.iter().sum();
            (ws.iter().map(|w| w * nf / sum).collect(), nf)
        }
        _ => (vec![1.0; n], nf),
    };
    let fetch = |name: &str| extract_numeric_vec(ds, name, &rows);
    let e_cols: Vec<Vec<f64>> = e_vars.iter().map(|v| fetch(v)).collect::<Result<_, _>>()?;
    let mut z_cols: Vec<Vec<f64>> = z_vars.iter().map(|v| fetch(v)).collect::<Result<_, _>>()?;
    let mut z_names = z_vars.clone();
    if !noconstant {
        z_cols.push(vec![1.0; n]);
        z_names.push("_cons".to_string());
    }
    let l = z_cols.len();
    let pe = e_cols.len();
    let dim = pe * l;
    // Moment contributions g_i = e_i (x) z_i (weighted).
    let fw = matches!(sample.weight_kind(), Some(WeightKind::Frequency));
    let mut g: Vec<Vec<f64>> = (0..n)
        .map(|i| {
            let mut gi = Vec::with_capacity(dim);
            for e in &e_cols {
                for z in &z_cols {
                    gi.push(if fw {
                        e[i] * z[i]
                    } else {
                        wts[i] * e[i] * z[i]
                    });
                }
            }
            gi
        })
        .collect();
    if center {
        let mut mean = vec![0.0; dim];
        for (gi, w) in g.iter().zip(&wts) {
            for (m, v) in mean.iter_mut().zip(gi) {
                *m += if fw { w * v } else { *v };
            }
        }
        for m in &mut mean {
            *m /= n_eff;
        }
        for gi in &mut g {
            for (v, m) in gi.iter_mut().zip(&mean) {
                *v -= m;
            }
        }
    }
    let outer_sum = |idx: &mut dyn Iterator<Item = (usize, f64)>| -> Dm {
        let mut s = Dm::zeros(dim, dim);
        for (i, w) in idx {
            for a in 0..dim {
                for b in 0..dim {
                    s.d[a * dim + b] += w * g[i][a] * g[i][b];
                }
            }
        }
        s
    };
    let cluster_sum = |codes: &[usize], groups: usize| -> Dm {
        let mut sums = vec![vec![0.0; dim]; groups];
        for (i, &c) in codes.iter().enumerate() {
            let w = if fw { wts[i] } else { 1.0 };
            for (s, v) in sums[c].iter_mut().zip(&g[i]) {
                *s += w * v;
            }
        }
        let mut s = Dm::zeros(dim, dim);
        for h in &sums {
            for a in 0..dim {
                for b in 0..dim {
                    s.d[a * dim + b] += h[a] * h[b];
                }
            }
        }
        s
    };
    // Lagged cross-products for HAC: pairs (i, j) with t_j = t_i - lag*delta in the same panel.
    let time_index = || -> Result<(Vec<f64>, Vec<usize>), SessionError> {
        let tname = tvar.as_deref().expect("checked above");
        let t = fetch(tname)?;
        let panels = match &pvar {
            Some(pv) => group_codes(ds, pv, &rows)?.0,
            None => vec![0; n],
        };
        Ok((t, panels))
    };
    let lag_pairs = |t: &[f64], panels: &[usize], lag: usize| -> Vec<(usize, usize)> {
        let mut lookup: HashMap<(usize, i64), usize> = HashMap::new();
        for i in 0..n {
            lookup.insert((panels[i], (t[i] / delta).round() as i64), i);
        }
        (0..n)
            .filter_map(|i| {
                let key = (panels[i], (t[i] / delta).round() as i64 - lag as i64);
                lookup.get(&key).map(|&j| (i, j))
            })
            .collect()
    };

    let mut n_clust: Vec<f64> = Vec::new();
    let s = if let Some(dk) = dkraay {
        let (t, _) = time_index()?;
        let tname = tvar.as_deref().expect("checked above");
        let (codes, groups) = group_codes(ds, tname, &rows)?;
        n_clust.push(groups as f64);
        let mut sums = vec![vec![0.0; dim]; groups];
        let mut tval = vec![0.0; groups];
        for (i, &c) in codes.iter().enumerate() {
            tval[c] = t[i];
            for (sv, v) in sums[c].iter_mut().zip(&g[i]) {
                *sv += v;
            }
        }
        let mut s = Dm::zeros(dim, dim);
        for h in &sums {
            for a in 0..dim {
                for b in 0..dim {
                    s.d[a * dim + b] += h[a] * h[b];
                }
            }
        }
        // Spectral kernels (QS, spectral/tent) weight every lag up to the span of the time
        // variable, as on the `bw()` path.
        let kern = kernel.unwrap_or(Kernel::Bartlett);
        let span = if kern.is_spectral() {
            let tmin = tval.iter().fold(f64::INFINITY, |m, v| m.min(*v));
            let tmax = tval.iter().fold(f64::NEG_INFINITY, |m, v| m.max(*v));
            fixreg_core::hac::ivreg2_spectral_span(tmin, tmax, delta)
        } else {
            0
        };
        let weights = fixreg_core::hac::ivreg2_lag_weights(kern, dk, span);
        let mut by_time: HashMap<i64, usize> = HashMap::new();
        for (c, tv) in tval.iter().enumerate() {
            by_time.insert((tv / delta).round() as i64, c);
        }
        for (lag0, w) in weights.iter().enumerate() {
            let lag = (lag0 + 1) as i64;
            if *w == 0.0 {
                continue;
            }
            for (c, tv) in tval.iter().enumerate() {
                if let Some(&c2) = by_time.get(&((tv / delta).round() as i64 - lag)) {
                    for a in 0..dim {
                        for b in 0..dim {
                            let v = sums[c][a] * sums[c2][b];
                            s.d[a * dim + b] += w * v;
                            s.d[b * dim + a] += w * v;
                        }
                    }
                }
            }
        }
        s.scale(1.0 / n_eff)
    } else if !cluster.is_empty() && bw.is_none() {
        let (c1, g1) = group_codes(ds, &cluster[0], &rows)?;
        let s1 = cluster_sum(&c1, g1);
        if cluster.len() == 2 {
            let (c2, g2) = group_codes(ds, &cluster[1], &rows)?;
            let s2 = cluster_sum(&c2, g2);
            let mut inter: HashMap<(usize, usize), usize> = HashMap::new();
            let c12: Vec<usize> = c1
                .iter()
                .zip(&c2)
                .map(|(&a, &b)| {
                    let next = inter.len();
                    *inter.entry((a, b)).or_insert(next)
                })
                .collect();
            let s12 = cluster_sum(&c12, inter.len());
            n_clust.push(g1.min(g2) as f64);
            n_clust.push(g1 as f64);
            n_clust.push(g2 as f64);
            s1.add(&s2, 1.0).add(&s12, -1.0).scale(1.0 / n_eff)
        } else {
            n_clust.push(g1 as f64);
            s1.scale(1.0 / n_eff)
        }
    } else if robust || bw.is_some() || kiefer {
        let hetero = robust || !cluster.is_empty();
        let mut s = if hetero {
            outer_sum(&mut (0..n).map(|i| (i, if fw { wts[i] } else { 1.0 })))
        } else {
            iid_s(&e_cols, &z_cols, &wts, fw, n_eff)
        };
        if hetero {
            s = s.scale(1.0 / n_eff);
        }
        if bw.is_none() && !kiefer {
            return finish_avar(
                session, s, dofminus, n_eff, psd, &e_vars, &z_names, &n_clust,
            );
        }
        let (t, panels) = time_index()?;
        let (kern, bwv) = if kiefer {
            let span = t.iter().fold(f64::NEG_INFINITY, |m, v| m.max(*v))
                - t.iter().fold(f64::INFINITY, |m, v| m.min(*v));
            (Kernel::Truncated, span / delta + 1.0)
        } else {
            (kernel.unwrap_or(Kernel::Bartlett), bw.unwrap_or(1.0))
        };
        let span = if kern.is_spectral() {
            let tmin = t.iter().fold(f64::INFINITY, |m, v| m.min(*v));
            let tmax = t.iter().fold(f64::NEG_INFINITY, |m, v| m.max(*v));
            fixreg_core::hac::ivreg2_spectral_span(tmin, tmax, delta)
        } else {
            0
        };
        let weights = fixreg_core::hac::ivreg2_lag_weights(kern, bwv, span);
        for (lag0, w) in weights.iter().enumerate() {
            if *w == 0.0 {
                continue;
            }
            let pairs = lag_pairs(&t, &panels, lag0 + 1);
            let mut gamma = Dm::zeros(dim, dim);
            if hetero {
                for &(i, j) in &pairs {
                    for a in 0..dim {
                        for b in 0..dim {
                            gamma.d[a * dim + b] += g[i][a] * g[j][b];
                        }
                    }
                }
                gamma = gamma.scale(1.0 / n_eff);
            } else {
                // Autocorrelation only: (sum e_t e_{t-j} / N) (x) (sum z_t z_{t-j}' / N).
                let mut ee = Dm::zeros(pe, pe);
                let mut zz = Dm::zeros(l, l);
                for &(i, j) in &pairs {
                    for a in 0..pe {
                        for b in 0..pe {
                            ee.d[a * pe + b] += wts[i] * e_cols[a][i] * e_cols[b][j];
                        }
                    }
                    for a in 0..l {
                        for b in 0..l {
                            zz.d[a * l + b] += wts[i] * z_cols[a][i] * z_cols[b][j];
                        }
                    }
                }
                gamma = kron(&ee.scale(1.0 / n_eff), &zz.scale(1.0 / n_eff));
            }
            s = s.add(&gamma, *w).add(&gamma.t(), *w);
        }
        s
    } else {
        iid_s(&e_cols, &z_cols, &wts, fw, n_eff)
    };
    finish_avar(
        session, s, dofminus, n_eff, psd, &e_vars, &z_names, &n_clust,
    )
}

/// Apply `dofminus()` and the PSD correction to `S`, then post `r(N)`, `r(N_clust*)`, `r(S)`.
#[allow(clippy::too_many_arguments)]
fn finish_avar(
    session: &mut StataSession,
    mut s: Dm,
    dofminus: f64,
    n_eff: f64,
    psd: u8,
    e_vars: &[String],
    z_names: &[String],
    n_clust: &[f64],
) -> Result<(), SessionError> {
    let dim = s.r;
    let pe = e_vars.len();
    if dofminus > 0.0 {
        s = s.scale(n_eff / (n_eff - dofminus));
    }
    s.symmetrize();
    if psd > 0 {
        let (vals, vecs) = sym_eigen(&s);
        let fixed: Vec<f64> = vals
            .iter()
            .map(|&v| if psd == 1 { v.max(0.0) } else { v.abs() })
            .collect();
        let mut out = Dm::zeros(dim, dim);
        for (idx, lam) in fixed.iter().enumerate() {
            for a in 0..dim {
                for b in 0..dim {
                    out.d[a * dim + b] += lam * vecs.at(a, idx) * vecs.at(b, idx);
                }
            }
        }
        s = out;
    }
    let stripes: Vec<(String, String)> = if pe == 1 {
        plain_stripes(z_names)
    } else {
        e_vars
            .iter()
            .flat_map(|e| z_names.iter().map(move |z| (e.clone(), z.clone())))
            .collect()
    };
    let r = session.r_returns_mut();
    r.clear();
    r.set_scalar("N", StataScalar::from_f64(n_eff));
    match n_clust {
        [one] => r.set_scalar("N_clust", StataScalar::from_f64(*one)),
        [min, g1, g2] => {
            r.set_scalar("N_clust", StataScalar::from_f64(*min));
            r.set_scalar("N_clust1", StataScalar::from_f64(*g1));
            r.set_scalar("N_clust2", StataScalar::from_f64(*g2));
        }
        _ => {}
    }
    r.set_matrix("S", dm_to_matrix(&s, &stripes, &stripes));
    Ok(())
}

/// Homoskedastic `S = Sigma_e (x) Z'Z / N` with `Sigma_e = E'E / N`.
fn iid_s(e_cols: &[Vec<f64>], z_cols: &[Vec<f64>], wts: &[f64], fw: bool, n_eff: f64) -> Dm {
    let _ = fw;
    let pe = e_cols.len();
    let l = z_cols.len();
    let mut ee = Dm::zeros(pe, pe);
    let mut zz = Dm::zeros(l, l);
    for i in 0..wts.len() {
        for a in 0..pe {
            for b in 0..pe {
                ee.d[a * pe + b] += wts[i] * e_cols[a][i] * e_cols[b][i];
            }
        }
        for a in 0..l {
            for b in 0..l {
                zz.d[a * l + b] += wts[i] * z_cols[a][i] * z_cols[b][i];
            }
        }
    }
    kron(&ee.scale(1.0 / n_eff), &zz.scale(1.0 / n_eff))
}

fn kron(a: &Dm, b: &Dm) -> Dm {
    let mut out = Dm::zeros(a.r * b.r, a.c * b.c);
    for i in 0..a.r {
        for j in 0..a.c {
            for p in 0..b.r {
                for q in 0..b.c {
                    out.set(i * b.r + p, j * b.c + q, a.at(i, j) * b.at(p, q));
                }
            }
        }
    }
    out
}

/// `(e-vars) (z-vars)` or `evar (z-vars)`.
fn parse_avar_lists(
    dataset: &StataDataset,
    raw: &str,
) -> Result<(Vec<String>, Vec<String>), SessionError> {
    let text = raw.trim();
    let mut groups: Vec<String> = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(stripped) = rest.strip_prefix('(') {
            let close = stripped
                .find(')')
                .ok_or_else(|| SessionError::syntax("unmatched parenthesis"))?;
            groups.push(stripped[..close].to_string());
            rest = stripped[close + 1..].trim_start();
        } else {
            let end = rest
                .find(|c: char| c.is_whitespace() || c == '(')
                .unwrap_or(rest.len());
            groups.push(rest[..end].to_string());
            rest = rest[end..].trim_start();
        }
    }
    if groups.len() != 2 {
        return Err(SessionError::syntax("syntax is avar (varlist1) (varlist2)"));
    }
    let e = resolve_varlist(dataset, &groups[0], false)?;
    let z = resolve_varlist(dataset, &groups[1], false)?;
    Ok((e, z))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invchi2_inverts_chi2tail() {
        for &(df, p) in &[(1.0, 0.95), (2.0, 0.9), (3.0, 0.99), (5.0, 0.5)] {
            let x = invchi2(df, p);
            assert!((chi2tail(df, x) - (1.0 - p)).abs() < 1e-14, "df={df} p={p}");
        }
        assert!((invchi2(1.0, 0.95) - 3.841_458_820_694_124).abs() < 1e-12);
    }

    #[test]
    fn clr_pvalue_reduces_and_integrates_to_one() {
        // At lr -> 0 the conditional tail is 1; k = 1 is chi2(1).
        assert!((clr_pvalue(3, 1e-12, 5.0) - 1.0).abs() < 1e-9);
        assert!((clr_pvalue(1, 3.841_458_820_694_124, 7.0) - 0.05).abs() < 1e-12);
        // With qt = 0 the conditional law is chi2(k).
        let p = clr_pvalue(3, 7.814_727_903_251_178, 0.0);
        assert!((p - 0.05).abs() < 1e-10, "{p}");
    }

    #[test]
    fn sym_eigen_diagonalizes() {
        let m = Dm {
            r: 2,
            c: 2,
            d: vec![2.0, 1.0, 1.0, 2.0],
        };
        let (mut vals, _) = sym_eigen(&m);
        vals.sort_by(f64::total_cmp);
        assert!((vals[0] - 1.0).abs() < 1e-12 && (vals[1] - 3.0).abs() < 1e-12);
    }
}
