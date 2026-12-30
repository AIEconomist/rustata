//! Clean-room native `rdrobust`, `rdbwselect` and `rdplot` (regression discontinuity).
//!
//! Implemented from the published methodology — Calonico, Cattaneo and Titiunik (2014,
//! *Econometrica*; 2015, *JASA*), Calonico, Cattaneo and Farrell (2018, *JASA*; 2020,
//! *Econometrics Journal*) and Calonico, Cattaneo, Farrell and Titiunik (2017, *Stata
//! Journal*; 2019, *REStat*) — and black-box differential execution against StataNow/SE 19.5
//! with the SSC/GitHub `rdrobust` package (Distribution-Date 20261207) as an opaque oracle
//! (only scalars, matrices, return codes and generated variables were observed).
//!
//! # Local polynomial estimation (`rdrobust`)
//! Each side of the cutoff `c` (left `x < c`, right `x >= c`) is fitted by weighted least
//! squares on `(x - c)^j`, `j = 0..p`, with kernel weights `K((x - c) / h) / h` (times
//! `weights()`). Triangular `1 - |u|` and Epanechnikov `0.75 (1 - u^2)` vanish at `|u| = 1`;
//! the uniform kernel is `0.5` on `|u| <= 1`. The bias-corrected estimator uses
//! `Q_i = R_p,i W_h,i - h^{p+1} (R_p' W_h u^{p+1}) e_{p+1}' G_q^{-1} R_q,i W_b,i`, the robust
//! variance `G_p^{-1} (sum psi_i^2 Q_i Q_i') G_p^{-1}`. Residuals are nearest-neighbour
//! (`nn`, tie groups expanded symmetrically, `sqrt(J / (J + 1)) (y_i - mean_J)`), `hc0`-`hc3`,
//! or cluster sums with the factor `((n - 1) / (n - k)) (G / (G - 1))` per side. Covariates
//! enter through the pooled coefficient `gamma = (sum Z'WZ - U_Z' G^{-1} U_Z)^{-1} (...)` and
//! the combination `s = (1, -gamma)`; fuzzy designs use the linearised ratio
//! `s = (1 / tau_T, -tau_Y / tau_T^2, ...)`.
//!
//! # Bandwidth selection (`rdbwselect`)
//! MSE-optimal bandwidths follow the three-step plug-in (pilot `d`, bias `b`, main `h`) with the
//! rule-of-thumb pilot `C_K min(sd, IQR / 1.349) N^{-1/5}` (IQR from type-2 quantiles), the
//! regularisation term `scaleregul * R`, `msetwo`/`msesum`/`mserd` combinations of both sides,
//! the `comb1`/`comb2` (minimum / median) combinations, and the CER rescaling
//! `h N^{-p / ((3 + p)(3 + 2p))}`. Black-box details: the pilot bias window is the full side
//! range widened by a relative `2^-26`; with mass points (`masspoints(adjust)` and at least 20%
//! repeated values on a side) the pilot uses the unique-value count and `bwcheck(10)` floors
//! the pilot and the `d` step at the 10th nearest unique value (also widened by `2^-26`).
//! Below 20 observations `rdbwselect` fails with r(2001), while `rdrobust` skips selection and
//! uses the largest distance to the cutoff as `h` (and `b`, or `h / rho`) on both sides.
//!
//! # Binned scatter plots (`rdplot`)
//! The global polynomial fit (default `p(4)`, uniform kernel on the full range) gives
//! `e(coef_l)`/`e(coef_r)` and `rdplot_hat_y`. The number of bins follows CCT (2015): the
//! integrated-MSE (`es`, `qs`, ...) or mimicking-variance (`esmv`, `qsmv`, ...) choices with
//! spacings (`es`, `qs`) or polynomial-regression (`espr`, `qspr`) variance estimators from a
//! raw quartic fit, rounded up and multiplied by `scale()`. Evenly spaced bins span
//! `[min(x) - 1e-8, c)` and `[c, max(x) + 1e-8]`; quantile-spaced edges are type-2 quantiles
//! stored in single precision; bins are closed on the left. With `covs()`, the bin means and
//! standard errors come from the single-precision fitted values of a pooled bin fixed-effects
//! regression on the covariates (`covs_eval(0)` reports the raw bin statistics).

use std::collections::BTreeMap;
use std::fmt::Write as _;

use statrs::distribution::{ContinuousCDF, Normal};

use crate::commands::{extract_if_in, parse_options, resolve_varlist, split_options};
use crate::dataset::{ColumnData, PackedDouble, StataNum, StataValue, StataVariable};
use crate::estimation::sample::{SampleRoleSpec, build_estimation_sample};
use crate::plot::{LayerStyle, PlotKind, PlotLayer, PlotSpec};
use crate::session::{
    MatrixCell, SessionError, StataMatrix, StataMissing, StataScalar, StataSession,
    format_macro_number,
};

/// A selector with its `(left, right)` main and bias bandwidths.
type BwResult = (BwMethod, (f64, f64), (f64, f64));

/// `rdrobust` skips bandwidth selection below this many observations.
const SMALL_SAMPLE: usize = 20;

/// Relative widening `2^-26` applied to the pilot bias window and the `bwcheck` floors.
const WIDEN: f64 = 1.490_116_119_384_765_6e-8;
/// Relative tolerance under which two nearest-neighbour distances tie.
const NN_TIE_TOL: f64 = 1e-10;
/// Outward nudge of the `rdplot` bin range.
const BIN_NUDGE: f64 = 1e-8;

// ------------------------------------------------------------------------------------------
// Dense row-major matrices
// ------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
struct Mat {
    r: usize,
    c: usize,
    v: Vec<f64>,
}

impl Mat {
    fn zeros(r: usize, c: usize) -> Self {
        Self {
            r,
            c,
            v: vec![0.0; r * c],
        }
    }

    #[inline]
    fn at(&self, i: usize, j: usize) -> f64 {
        self.v[i * self.c + j]
    }

    #[inline]
    fn set(&mut self, i: usize, j: usize, x: f64) {
        self.v[i * self.c + j] = x;
    }

    fn mul(&self, b: &Mat) -> Mat {
        let mut out = Mat::zeros(self.r, b.c);
        for i in 0..self.r {
            for k in 0..self.c {
                let a = self.at(i, k);
                if a == 0.0 {
                    continue;
                }
                for j in 0..b.c {
                    out.v[i * b.c + j] += a * b.at(k, j);
                }
            }
        }
        out
    }

    fn t(&self) -> Mat {
        let mut out = Mat::zeros(self.c, self.r);
        for i in 0..self.r {
            for j in 0..self.c {
                out.set(j, i, self.at(i, j));
            }
        }
        out
    }

    fn from_cols(cols: &[Vec<f64>]) -> Mat {
        let r = cols.first().map_or(0, Vec::len);
        let mut out = Mat::zeros(r, cols.len());
        for (j, col) in cols.iter().enumerate() {
            for (i, &x) in col.iter().enumerate() {
                out.set(i, j, x);
            }
        }
        out
    }
}

/// `A' diag(w) B` (`A` is `n x a`, `B` is `n x b`).
fn cross_w(a: &Mat, w: &[f64], b: &Mat) -> Mat {
    let mut out = Mat::zeros(a.c, b.c);
    for (i, &wi) in w.iter().enumerate().take(a.r) {
        if wi == 0.0 {
            continue;
        }
        for p in 0..a.c {
            let ap = a.at(i, p) * wi;
            if ap == 0.0 {
                continue;
            }
            for q in 0..b.c {
                out.v[p * b.c + q] += ap * b.at(i, q);
            }
        }
    }
    out
}

/// Inverse of a symmetric positive-definite matrix (Cholesky), falling back to Gauss–Jordan
/// with partial pivoting; `None` when singular.
fn sym_inverse(a: &Mat) -> Option<Mat> {
    chol_inverse(a).or_else(|| gj_inverse(a))
}

fn chol_inverse(a: &Mat) -> Option<Mat> {
    let n = a.r;
    let mut l = Mat::zeros(n, n);
    for j in 0..n {
        let mut d = a.at(j, j);
        for k in 0..j {
            d -= l.at(j, k) * l.at(j, k);
        }
        if !(d > 0.0 && d.is_finite()) {
            return None;
        }
        let ljj = d.sqrt();
        l.set(j, j, ljj);
        for i in j + 1..n {
            let mut s = a.at(i, j);
            for k in 0..j {
                s -= l.at(i, k) * l.at(j, k);
            }
            l.set(i, j, s / ljj);
        }
    }
    let mut li = Mat::zeros(n, n);
    for i in 0..n {
        li.set(i, i, 1.0 / l.at(i, i));
        for j in 0..i {
            let mut s = 0.0;
            for k in j..i {
                s -= l.at(i, k) * li.at(k, j);
            }
            li.set(i, j, s / l.at(i, i));
        }
    }
    let mut out = Mat::zeros(n, n);
    for i in 0..n {
        for j in 0..=i {
            let mut s = 0.0;
            for k in i..n {
                s += li.at(k, i) * li.at(k, j);
            }
            out.set(i, j, s);
            out.set(j, i, s);
        }
    }
    Some(out)
}

fn gj_inverse(a: &Mat) -> Option<Mat> {
    let n = a.r;
    let w = 2 * n;
    let mut aug = vec![0.0; n * w];
    for i in 0..n {
        for j in 0..n {
            aug[i * w + j] = a.at(i, j);
        }
        aug[i * w + n + i] = 1.0;
    }
    for c in 0..n {
        let mut piv = c;
        for r in c + 1..n {
            if aug[r * w + c].abs() > aug[piv * w + c].abs() {
                piv = r;
            }
        }
        let pv = aug[piv * w + c];
        if pv == 0.0 || !pv.is_finite() {
            return None;
        }
        if piv != c {
            for j in 0..w {
                aug.swap(c * w + j, piv * w + j);
            }
        }
        for j in 0..w {
            aug[c * w + j] /= pv;
        }
        for r in 0..n {
            if r == c {
                continue;
            }
            let f = aug[r * w + c];
            if f == 0.0 {
                continue;
            }
            for j in 0..w {
                aug[r * w + j] -= f * aug[c * w + j];
            }
        }
    }
    let mut out = Mat::zeros(n, n);
    for i in 0..n {
        for j in 0..n {
            out.set(i, j, aug[i * w + n + j]);
        }
    }
    Some(out)
}

fn factorial(n: usize) -> f64 {
    (1..=n).map(|k| k as f64).product()
}

// ------------------------------------------------------------------------------------------
// Kernels, designs, side data
// ------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kernel {
    Triangular,
    Epanechnikov,
    Uniform,
}

impl Kernel {
    fn weight(self, u: f64) -> f64 {
        let a = u.abs();
        if a.is_nan() || a > 1.0 {
            return 0.0;
        }
        match self {
            Self::Triangular => 1.0 - a,
            Self::Epanechnikov => 0.75 * (1.0 - u * u),
            Self::Uniform => 0.5,
        }
    }

    /// Rule-of-thumb pilot-bandwidth constant.
    fn pilot_constant(self) -> f64 {
        match self {
            Self::Triangular => 2.576,
            Self::Epanechnikov => 2.34,
            Self::Uniform => 1.843,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Triangular => "Triangular",
            Self::Epanechnikov => "Epanechnikov",
            Self::Uniform => "Uniform",
        }
    }

    /// `rdrobust`/`rdbwselect`: an unknown kernel is `r(7)`.
    fn parse_strict(raw: &str) -> Result<Self, SessionError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "" | "tri" | "triangular" => Ok(Self::Triangular),
            "epa" | "epanechnikov" => Ok(Self::Epanechnikov),
            "uni" | "uniform" => Ok(Self::Uniform),
            other => Err(SessionError::runtime(
                7,
                format!("kernel incorrectly specified: {other}"),
            )),
        }
    }

    /// `rdplot`: an unknown kernel falls back to the uniform default.
    fn parse_lenient(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "tri" | "triangular" => Self::Triangular,
            "epa" | "epanechnikov" => Self::Epanechnikov,
            _ => Self::Uniform,
        }
    }
}

/// `n x (o + 1)` design `(x - c)^j`.
fn poly(x: &[f64], c: f64, o: usize) -> Mat {
    let mut m = Mat::zeros(x.len(), o + 1);
    for (i, &xi) in x.iter().enumerate() {
        let d = xi - c;
        let mut pw = 1.0;
        for j in 0..=o {
            m.set(i, j, pw);
            pw *= d;
        }
    }
    m
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum VceKind {
    Nn,
    Hc0,
    Hc1,
    Hc2,
    Hc3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct VceSpec {
    kind: VceKind,
    nnmatch: usize,
    cluster: bool,
}

impl VceSpec {
    fn type_label(self) -> &'static str {
        if self.cluster {
            return "CR1";
        }
        match self.kind {
            VceKind::Nn => "NN",
            VceKind::Hc0 => "HC0",
            VceKind::Hc1 => "HC1",
            VceKind::Hc2 => "HC2",
            VceKind::Hc3 => "HC3",
        }
    }
}

/// One side of the cutoff, sorted by `x`.
#[derive(Clone, Debug, Default)]
struct Side {
    x: Vec<f64>,
    /// Outcome columns: `y`, then the treatment (fuzzy), then covariates.
    d: Vec<Vec<f64>>,
    /// `weights()`, absent = all ones.
    fw: Option<Vec<f64>>,
    cl: Option<Vec<f64>>,
    dups: Vec<usize>,
    dupsid: Vec<usize>,
}

impl Side {
    fn n(&self) -> usize {
        self.x.len()
    }

    /// Tie groups of the running variable for the nearest-neighbour residuals; without
    /// `group_ties` (`masspoints(off)`) every observation is its own group.
    fn compute_dups(&mut self, group_ties: bool) {
        let n = self.x.len();
        if !group_ties {
            self.dups = vec![1; n];
            self.dupsid = vec![1; n];
            return;
        }
        self.dups = vec![0; n];
        self.dupsid = vec![0; n];
        let mut i = 0;
        while i < n {
            let mut j = i;
            while j + 1 < n && self.x[j + 1] == self.x[i] {
                j += 1;
            }
            let cnt = j - i + 1;
            for (k, idx) in (i..=j).enumerate() {
                self.dups[idx] = cnt;
                self.dupsid[idx] = k + 1;
            }
            i = j + 1;
        }
    }

    fn weights(&self, c: f64, h: f64, k: Kernel) -> Vec<f64> {
        self.x
            .iter()
            .enumerate()
            .map(|(i, &x)| {
                let w = k.weight((x - c) / h) / h;
                match &self.fw {
                    Some(f) => f[i] * w,
                    None => w,
                }
            })
            .collect()
    }

    fn subset(&self, ind: &[usize]) -> Side {
        Side {
            x: ind.iter().map(|&i| self.x[i]).collect(),
            d: self
                .d
                .iter()
                .map(|col| ind.iter().map(|&i| col[i]).collect())
                .collect(),
            fw: self
                .fw
                .as_ref()
                .map(|f| ind.iter().map(|&i| f[i]).collect()),
            cl: self
                .cl
                .as_ref()
                .map(|f| ind.iter().map(|&i| f[i]).collect()),
            dups: ind.iter().map(|&i| self.dups[i]).collect(),
            dupsid: ind.iter().map(|&i| self.dupsid[i]).collect(),
        }
    }

    fn dmat(&self) -> Mat {
        Mat::from_cols(&self.d)
    }

    fn unique_count(&self) -> usize {
        let mut n = 0;
        for (i, x) in self.x.iter().enumerate() {
            if i == 0 || *x != self.x[i - 1] {
                n += 1;
            }
        }
        n
    }
}

// ------------------------------------------------------------------------------------------
// Residuals and variance meat
// ------------------------------------------------------------------------------------------

/// Nearest-neighbour residuals (per outcome column) on a sorted window.
fn nn_residuals(s: &Side, matches: usize) -> Mat {
    let n = s.n();
    let m = s.d.len();
    let mut res = Mat::zeros(n, m);
    if n == 0 {
        return res;
    }
    let target = matches.min(n - 1);
    for pos in 0..n {
        let mut rpos = s.dups[pos] - s.dupsid[pos];
        let mut lpos = s.dupsid[pos] - 1;
        while lpos + rpos < target {
            let left = pos as isize - lpos as isize - 1;
            let right = pos + rpos + 1;
            if left < 0 {
                if right > n - 1 {
                    break;
                }
                rpos += s.dups[right];
            } else if right > n - 1 {
                lpos += s.dups[left as usize];
            } else {
                let dl = s.x[pos] - s.x[left as usize];
                let dr = s.x[right] - s.x[pos];
                let tie = (dl - dr).abs() <= NN_TIE_TOL * dl.abs().max(dr.abs());
                if tie {
                    rpos += s.dups[right];
                    lpos += s.dups[left as usize];
                } else if dl > dr {
                    rpos += s.dups[right];
                } else {
                    lpos += s.dups[left as usize];
                }
            }
        }
        let lo = pos.saturating_sub(lpos);
        let hi = (pos + rpos).min(n - 1);
        let ji = (hi - lo) as f64;
        for j in 0..m {
            let col = &s.d[j];
            let sum: f64 = (lo..=hi).map(|k| col[k]).sum::<f64>() - col[pos];
            let v = if ji > 0.0 {
                (ji / (ji + 1.0)).sqrt() * (col[pos] - sum / ji)
            } else {
                0.0
            };
            res.set(pos, j, v);
        }
    }
    res
}

/// Heteroskedasticity-robust residuals `w_i (d_i - fitted_i)`.
fn hc_residuals(d: &Mat, fitted: &Mat, hii: Option<&[f64]>, kind: VceKind, dof: usize) -> Mat {
    let n = d.r;
    let mut res = Mat::zeros(n, d.c);
    for i in 0..n {
        let w = match kind {
            VceKind::Hc0 | VceKind::Nn => 1.0,
            VceKind::Hc1 => (n as f64 / (n as f64 - dof as f64)).sqrt(),
            VceKind::Hc2 => (1.0 / (1.0 - hii.map_or(0.0, |h| h[i]))).sqrt(),
            VceKind::Hc3 => 1.0 / (1.0 - hii.map_or(0.0, |h| h[i])),
        };
        for j in 0..d.c {
            res.set(i, j, w * (d.at(i, j) - fitted.at(i, j)));
        }
    }
    res
}

/// `sum_i eps_i^2 rx_i rx_i'` (or the cluster sum with the CR1 factor for `dof_k`
/// parameters), where `eps_i = sum_j s_j res_ij`.
fn vce_meat(s: &[f64], rx: &Mat, res: &Mat, cl: Option<&[f64]>, dof_k: usize) -> Mat {
    let n = rx.r;
    let k = rx.c;
    let eps: Vec<f64> = (0..n)
        .map(|i| (0..res.c).map(|j| s[j] * res.at(i, j)).sum())
        .collect();
    let mut m = Mat::zeros(k, k);
    match cl {
        None => {
            for (i, e) in eps.iter().enumerate() {
                let e2 = e * e;
                for a in 0..k {
                    let ra = rx.at(i, a) * e2;
                    for b in 0..k {
                        m.v[a * k + b] += ra * rx.at(i, b);
                    }
                }
            }
        }
        Some(cl) => {
            let mut order: Vec<usize> = (0..n).collect();
            order.sort_by(|&a, &b| cl[a].total_cmp(&cl[b]).then(a.cmp(&b)));
            let mut g = 0usize;
            let mut idx = 0;
            while idx < n {
                let mut sum = vec![0.0; k];
                let key = cl[order[idx]];
                while idx < n && cl[order[idx]] == key {
                    let i = order[idx];
                    for (a, s) in sum.iter_mut().enumerate() {
                        *s += rx.at(i, a) * eps[i];
                    }
                    idx += 1;
                }
                g += 1;
                for a in 0..k {
                    for b in 0..k {
                        m.v[a * k + b] += sum[a] * sum[b];
                    }
                }
            }
            let nf = n as f64;
            let gf = g as f64;
            let w = ((nf - 1.0) / (nf - dof_k as f64)) * (gf / (gf - 1.0));
            for x in &mut m.v {
                *x *= w;
            }
        }
    }
    m
}

/// `diag(R G^{-1} R' W)` leverages.
fn leverages(r: &Mat, inv_g: &Mat, w: &[f64]) -> Vec<f64> {
    let ri = r.mul(inv_g);
    (0..r.r)
        .map(|i| (0..r.c).map(|j| ri.at(i, j) * r.at(i, j)).sum::<f64>() * w[i])
        .collect()
}

fn mul_rows_w(r: &Mat, w: &[f64]) -> Mat {
    let mut out = r.clone();
    if r.c == 0 {
        return out;
    }
    for (row, &wi) in out.v.chunks_mut(r.c).zip(w) {
        for v in row {
            *v *= wi;
        }
    }
    out
}

fn residuals(
    win: &Side,
    r: &Mat,
    inv_g: &Mat,
    w: &[f64],
    beta: &Mat,
    vce: &VceSpec,
    dof: usize,
) -> Mat {
    match vce.kind {
        VceKind::Nn => nn_residuals(win, vce.nnmatch),
        kind => {
            let d = win.dmat();
            let fitted = r.mul(beta);
            let hii = matches!(kind, VceKind::Hc2 | VceKind::Hc3).then(|| leverages(r, inv_g, w));
            hc_residuals(&d, &fitted, hii.as_deref(), kind, dof)
        }
    }
}

fn insufficient() -> SessionError {
    SessionError::runtime(2001, "insufficient observations")
}

// ------------------------------------------------------------------------------------------
// Covariate adjustment / fuzzy linearisation
// ------------------------------------------------------------------------------------------

/// Layout of the outcome columns: `y`, optional treatment, then `nz` covariates.
#[derive(Clone, Copy, Debug)]
struct Layout {
    fuzzy: bool,
    nz: usize,
}

impl Layout {
    fn m(self) -> usize {
        1 + usize::from(self.fuzzy) + self.nz
    }

    fn z0(self) -> usize {
        1 + usize::from(self.fuzzy)
    }
}

/// One side's contribution to the pooled covariate coefficient (`U = R'WD`).
#[derive(Clone)]
struct GammaParts {
    /// `Z'WZ - U_Z' G^{-1} U_Z`.
    zwz: Mat,
    /// `Z'WY - U_Z' G^{-1} U_Y`.
    zwy: Mat,
    /// Diagonal of the raw (un-partialled) `Z'WZ`.
    raw_diag: Vec<f64>,
}

impl GammaParts {
    fn pooled(&self, other: &Self) -> Self {
        let add = |a: &Mat, b: &Mat| {
            let mut out = a.clone();
            for (x, y) in out.v.iter_mut().zip(&b.v) {
                *x += y;
            }
            out
        };
        Self {
            zwz: add(&self.zwz, &other.zwz),
            zwy: add(&self.zwy, &other.zwy),
            raw_diag: self
                .raw_diag
                .iter()
                .zip(&other.raw_diag)
                .map(|(a, b)| a + b)
                .collect(),
        }
    }

    fn solve(&self) -> Result<Mat, SessionError> {
        solve_gamma(&self.zwz, &self.zwy, &self.raw_diag)
    }
}

fn gamma_parts(r: &Mat, w: &[f64], dm: &Mat, inv_g: &Mat, lay: Layout) -> GammaParts {
    let u = cross_w(r, w, dm);
    let z0 = lay.z0();
    let nz = lay.nz;
    let mut zcols = Mat::zeros(dm.r, nz);
    for i in 0..dm.r {
        for j in 0..nz {
            zcols.set(i, j, dm.at(i, z0 + j));
        }
    }
    let zwd = cross_w(&zcols, w, dm);
    let mut uz = Mat::zeros(u.r, nz);
    for i in 0..u.r {
        for j in 0..nz {
            uz.set(i, j, u.at(i, z0 + j));
        }
    }
    let uigu = uz.t().mul(&inv_g.mul(&u));
    let mut zwz = Mat::zeros(nz, nz);
    let mut zwy = Mat::zeros(nz, z0);
    for a in 0..nz {
        for b in 0..nz {
            zwz.set(a, b, zwd.at(a, z0 + b) - uigu.at(a, z0 + b));
        }
        for b in 0..z0 {
            zwy.set(a, b, zwd.at(a, b) - uigu.at(a, b));
        }
    }
    let raw_diag = (0..nz).map(|a| zwd.at(a, z0 + a)).collect();
    GammaParts { zwz, zwy, raw_diag }
}

/// Relative pivot below which a covariate direction vanishes once the local polynomials are
/// partialled out (e.g. a covariate constant on each side of the cutoff).
const GAMMA_PIVOT_TOL: f64 = 1e-12;

/// Singular-value cutoff of the covariate solve, in units of `k * eps * lambda_max` for the
/// `k x k` partialled `Z'WZ` (black-box Stata 19.5 + `rdrobust` 20261207: the solve behaves as
/// a minimum-norm pseudo-inverse of the UNSCALED matrix, so with `covs(a b)`, `a = 1e-11 z`,
/// `b = 1e11 w` the `a` direction is dropped (`e(tau_cl)` as with `covs(b)` alone and a tiny
/// nonzero `a` coefficient), whatever the covariates' order; `z * 10^-7.5` next to `w` is kept,
/// `z * 10^-7.75` is dropped).
const GAMMA_PINV_TOL: f64 = 1.0;

/// Eigen-decomposition of a small symmetric matrix by cyclic Jacobi rotations: eigenvalues and
/// the matrix whose COLUMNS are the matching unit eigenvectors.
fn sym_eigen(a: &Mat) -> (Vec<f64>, Mat) {
    let k = a.r;
    let mut m = a.clone();
    let mut v = Mat::zeros(k, k);
    for i in 0..k {
        v.set(i, i, 1.0);
    }
    for _ in 0..100 {
        let mut rotated = false;
        for p in 0..k {
            for q in p + 1..k {
                let apq = 0.5 * (m.at(p, q) + m.at(q, p));
                if apq == 0.0 {
                    continue;
                }
                let (app, aqq) = (m.at(p, p), m.at(q, q));
                if apq.abs() <= f64::EPSILON * 1e-3 * (app.abs() * aqq.abs()).sqrt() {
                    m.set(p, q, 0.0);
                    m.set(q, p, 0.0);
                    continue;
                }
                rotated = true;
                let theta = (aqq - app) / (2.0 * apq);
                let sign = if theta >= 0.0 { 1.0 } else { -1.0 };
                let t = sign / (theta.abs() + theta.hypot(1.0));
                let c = 1.0 / t.hypot(1.0);
                let s = t * c;
                for r in 0..k {
                    let (mrp, mrq) = (m.at(r, p), m.at(r, q));
                    m.set(r, p, c * mrp - s * mrq);
                    m.set(r, q, s * mrp + c * mrq);
                }
                for r in 0..k {
                    let (mpr, mqr) = (m.at(p, r), m.at(q, r));
                    m.set(p, r, c * mpr - s * mqr);
                    m.set(q, r, s * mpr + c * mqr);
                }
                for r in 0..k {
                    let (vrp, vrq) = (v.at(r, p), v.at(r, q));
                    v.set(r, p, c * vrp - s * vrq);
                    v.set(r, q, s * vrp + c * vrq);
                }
            }
        }
        if !rotated {
            break;
        }
    }
    ((0..k).map(|i| m.at(i, i)).collect(), v)
}

/// `pinv(a) * rhs` for symmetric `a` when `a` has an eigenvalue at most
/// `GAMMA_PINV_TOL * k * eps * max|lambda|`; `None` when `a` is numerically full rank.
fn pinv_solve(a: &Mat, rhs: &Mat) -> Option<Mat> {
    let k = a.r;
    let (lambda, v) = sym_eigen(a);
    let lmax = lambda.iter().fold(0.0f64, |acc, l| acc.max(l.abs()));
    let tol = GAMMA_PINV_TOL * k as f64 * f64::EPSILON * lmax;
    if lambda.iter().all(|l| l.abs() > tol) {
        return None;
    }
    let mut inv = Mat::zeros(k, k);
    for (e, &l) in lambda.iter().enumerate() {
        if l.abs() <= tol || !l.is_finite() {
            continue;
        }
        for i in 0..k {
            let vi = v.at(i, e) / l;
            for j in 0..k {
                inv.v[i * k + j] += vi * v.at(j, e);
            }
        }
    }
    Some(inv.mul(rhs))
}

/// `gamma = zwz^{-1} zwy`. Directions of the partialled `zwz` whose sequential pivot, in units
/// of each covariate's raw `Z'WZ` diagonal (so the test is invariant to covariate units), is at
/// most [`GAMMA_PIVOT_TOL`] get a zero coefficient (generalized inverse) instead of a
/// numerically meaningless one. The remaining block is solved exactly when it is numerically
/// full rank on its own (unscaled) eigenvalues, else by its minimum-norm pseudo-inverse
/// ([`GAMMA_PINV_TOL`]).
fn solve_gamma(zwz: &Mat, zwy: &Mat, raw_diag: &[f64]) -> Result<Mat, SessionError> {
    let k = zwz.r;
    let scale: Vec<f64> = (0..k)
        .map(|j| {
            let d = raw_diag.get(j).copied().unwrap_or(0.0);
            if d > 0.0 && d.is_finite() {
                1.0 / d.sqrt()
            } else {
                0.0
            }
        })
        .collect();
    // Sequential Cholesky on the equilibrated matrix: keep the columns with a real pivot.
    let mut kept: Vec<usize> = Vec::with_capacity(k);
    let mut l_rows: Vec<Vec<f64>> = Vec::with_capacity(k);
    for j in 0..k {
        let a = |p: usize, q: usize| zwz.at(p, q) * scale[p] * scale[q];
        let mut row = Vec::with_capacity(kept.len());
        for (t, &i) in kept.iter().enumerate() {
            let mut v = a(j, i);
            for u in 0..t {
                v -= row[u] * l_rows[t][u];
            }
            row.push(v / l_rows[t][t]);
        }
        let d = a(j, j) - row.iter().map(|v| v * v).sum::<f64>();
        if d.is_finite() && d > GAMMA_PIVOT_TOL {
            row.push(d.sqrt());
            kept.push(j);
            l_rows.push(row);
        }
    }
    let collinear = || SessionError::runtime(506, "covariates are collinear");
    if kept.len() == k {
        if let Some(g) = pinv_solve(zwz, zwy) {
            return Ok(g);
        }
        let inv = sym_inverse(zwz).ok_or_else(collinear)?;
        return Ok(inv.mul(zwy));
    }
    let m = kept.len();
    let mut sub = Mat::zeros(m, m);
    let mut rhs = Mat::zeros(m, zwy.c);
    for (a, &i) in kept.iter().enumerate() {
        for (b, &j) in kept.iter().enumerate() {
            sub.set(a, b, zwz.at(i, j));
        }
        for c in 0..zwy.c {
            rhs.set(a, c, zwy.at(i, c));
        }
    }
    let part = if m > 0 {
        match pinv_solve(&sub, &rhs) {
            Some(g) => g,
            None => sym_inverse(&sub).ok_or_else(collinear)?.mul(&rhs),
        }
    } else {
        Mat::zeros(0, zwy.c)
    };
    let mut out = Mat::zeros(k, zwy.c);
    for (a, &i) in kept.iter().enumerate() {
        for c in 0..zwy.c {
            out.set(i, c, part.at(a, c));
        }
    }
    Ok(out)
}

fn s_sharp(gamma: Option<&Mat>, lay: Layout) -> Vec<f64> {
    let mut s = vec![0.0; lay.m()];
    s[0] = 1.0;
    if let Some(g) = gamma {
        for j in 0..lay.nz {
            s[lay.z0() + j] = -g.at(j, 0);
        }
    }
    s
}

fn s_treatment(gamma: Option<&Mat>, lay: Layout) -> Vec<f64> {
    let mut s = vec![0.0; lay.m()];
    s[1] = 1.0;
    if let Some(g) = gamma {
        for j in 0..lay.nz {
            s[2 + j] = -g.at(j, 1);
        }
    }
    s
}

fn s_fuzzy(tau_y: f64, tau_t: f64, gamma: Option<&Mat>, lay: Layout) -> Vec<f64> {
    let mut s = vec![0.0; lay.m()];
    s[0] = 1.0 / tau_t;
    s[1] = -tau_y / (tau_t * tau_t);
    if let Some(g) = gamma {
        for j in 0..lay.nz {
            s[2 + j] = -(1.0 / tau_t) * g.at(j, 0) + (tau_y / (tau_t * tau_t)) * g.at(j, 1);
        }
    }
    s
}

fn weighted_window(side: &Side, w: &[f64]) -> (Vec<usize>, Side) {
    let ind: Vec<usize> = (0..side.n()).filter(|&i| w[i] > 0.0).collect();
    let win = side.subset(&ind);
    (ind, win)
}

// ------------------------------------------------------------------------------------------
// Bandwidth-selection constants (one side)
// ------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct BwConst {
    v: f64,
    b: f64,
    r: f64,
    rate: f64,
}

struct BwCtx {
    c: f64,
    kernel: Kernel,
    vce: VceSpec,
    lay: Layout,
}

/// Variance `V`, bias `B` and regularisation `R` constants of one side for a fit of order
/// `o`, target derivative `nu`, bias fit of order `o_b`, at the bandwidths `h_v` (variance)
/// and `h_b` (bias).
#[allow(clippy::too_many_arguments)]
fn bw_constants(
    side: &Side,
    ctx: &BwCtx,
    o: usize,
    nu: usize,
    o_b: usize,
    h_v: f64,
    h_b: f64,
    scale: f64,
) -> Result<BwConst, SessionError> {
    let c = ctx.c;
    let lay = ctx.lay;
    let w_all = side.weights(c, h_v, ctx.kernel);
    let (ind, win) = weighted_window(side, &w_all);
    if win.n() <= o {
        return Err(insufficient());
    }
    let ew: Vec<f64> = ind.iter().map(|&i| w_all[i]).collect();
    let r_v = poly(&win.x, c, o);
    let inv_g = sym_inverse(&cross_w(&r_v, &ew, &r_v)).ok_or_else(insufficient)?;
    let dm = win.dmat();
    let gamma = if lay.nz > 0 {
        Some(gamma_parts(&r_v, &ew, &dm, &inv_g, lay).solve()?)
    } else {
        None
    };
    let beta_v = inv_g.mul(&cross_w(&r_v, &ew, &dm));
    let s = if lay.fuzzy {
        let f = factorial(nu);
        let mut tau_y = f * beta_v.at(nu, 0);
        let mut tau_t = f * beta_v.at(nu, 1);
        if let Some(g) = gamma.as_ref() {
            for j in 0..lay.nz {
                tau_y -= f * g.at(j, 0) * beta_v.at(nu, 2 + j);
                tau_t -= f * g.at(j, 1) * beta_v.at(nu, 2 + j);
            }
        }
        s_fuzzy(tau_y, tau_t, gamma.as_ref(), lay)
    } else {
        s_sharp(gamma.as_ref(), lay)
    };
    let res_v = residuals(&win, &r_v, &inv_g, &ew, &beta_v, &ctx.vce, o + 1);
    let rx = mul_rows_w(&r_v, &ew);
    let meat = vce_meat(&s, &rx, &res_v, win.cl.as_deref(), rx.c);
    let v_v = inv_g.mul(&meat).mul(&inv_g).at(nu, nu);
    let up: Vec<f64> = win
        .x
        .iter()
        .map(|&x| ((x - c) / h_v).powi(o as i32 + 1))
        .collect();
    let vvec = cross_w(&r_v, &ew, &Mat::from_cols(&[up]));
    let bconst = h_v.powi(nu as i32) * inv_g.mul(&vvec).at(nu, 0);

    let wb_all = side.weights(c, h_b, ctx.kernel);
    let (indb, winb) = weighted_window(side, &wb_all);
    if winb.n() <= o_b {
        return Err(insufficient());
    }
    let ewb: Vec<f64> = indb.iter().map(|&i| wb_all[i]).collect();
    let r_b = poly(&winb.x, c, o_b);
    let inv_gb = sym_inverse(&cross_w(&r_b, &ewb, &r_b)).ok_or_else(insufficient)?;
    let dmb = winb.dmat();
    let beta_b = inv_gb.mul(&cross_w(&r_b, &ewb, &dmb));
    let mut bwreg = 0.0;
    if scale > 0.0 {
        let res_b = residuals(&winb, &r_b, &inv_gb, &ewb, &beta_b, &ctx.vce, o_b + 1);
        let rxb = mul_rows_w(&r_b, &ewb);
        let meat_b = vce_meat(&s, &rxb, &res_b, winb.cl.as_deref(), rxb.c);
        let v_b = inv_gb.mul(&meat_b).mul(&inv_gb).at(o + 1, o + 1);
        bwreg = 3.0 * bconst * bconst * v_b;
    }
    let sb: f64 = (0..lay.m()).map(|j| s[j] * beta_b.at(o + 1, j)).sum();
    let k = (o + 1 - nu) as f64;
    Ok(BwConst {
        v: (2 * nu + 1) as f64 * h_v.powi(2 * nu as i32 + 1) * v_v,
        b: (2.0 * k).sqrt() * bconst * sb,
        r: scale * 2.0 * k * bwreg,
        rate: 1.0 / (2 * o + 3) as f64,
    })
}

// ------------------------------------------------------------------------------------------
// Point estimation
// ------------------------------------------------------------------------------------------

struct SideEst {
    n_h: usize,
    n_b: usize,
    beta_p: Mat,
    beta_bc: Mat,
    inv_gp: Mat,
    rx_cl: Mat,
    q_mat: Mat,
    res_h: Mat,
    res_b: Mat,
    cl: Option<Vec<f64>>,
    zwz: Option<GammaParts>,
}

#[allow(clippy::too_many_arguments)]
fn side_estimate(
    side: &Side,
    c: f64,
    p: usize,
    q: usize,
    h: f64,
    b: f64,
    kernel: Kernel,
    vce: &VceSpec,
    lay: Layout,
) -> Result<SideEst, SessionError> {
    let wh_all = side.weights(c, h, kernel);
    let wb_all = side.weights(c, b, kernel);
    let n_h = wh_all.iter().filter(|&&w| w > 0.0).count();
    let n_b = wb_all.iter().filter(|&&w| w > 0.0).count();
    let ind: Vec<usize> = if h > b {
        (0..side.n()).filter(|&i| wh_all[i] > 0.0).collect()
    } else {
        (0..side.n()).filter(|&i| wb_all[i] > 0.0).collect()
    };
    let win = side.subset(&ind);
    if n_h <= p || n_b <= q {
        return Err(insufficient());
    }
    let wh: Vec<f64> = ind.iter().map(|&i| wh_all[i]).collect();
    let wb: Vec<f64> = ind.iter().map(|&i| wb_all[i]).collect();
    let r_q = poly(&win.x, c, q);
    let r_p = poly(&win.x, c, p);
    let inv_gq = sym_inverse(&cross_w(&r_q, &wb, &r_q)).ok_or_else(insufficient)?;
    let inv_gp = sym_inverse(&cross_w(&r_p, &wh, &r_p)).ok_or_else(insufficient)?;
    let n = win.n();
    let up: Vec<f64> = win
        .x
        .iter()
        .map(|&x| ((x - c) / h).powi(p as i32 + 1))
        .collect();
    let lvec = cross_w(&r_p, &wh, &Mat::from_cols(&[up]));
    let hp1 = h.powi(p as i32 + 1);
    let mut q_mat = Mat::zeros(n, p + 1);
    for i in 0..n {
        let a: f64 = (0..=q)
            .map(|k| inv_gq.at(p + 1, k) * r_q.at(i, k))
            .sum::<f64>()
            * wb[i];
        for j in 0..=p {
            q_mat.set(i, j, r_p.at(i, j) * wh[i] - hp1 * lvec.at(j, 0) * a);
        }
    }
    let dm = win.dmat();
    let rx_cl = mul_rows_w(&r_p, &wh);
    let beta_p = inv_gp.mul(&rx_cl.t().mul(&dm));
    let beta_q = inv_gq.mul(&cross_w(&r_q, &wb, &dm));
    let beta_bc = inv_gp.mul(&q_mat.t().mul(&dm));
    let (res_h, res_b) = match vce.kind {
        VceKind::Nn => {
            let r = nn_residuals(&win, vce.nnmatch);
            (r.clone(), r)
        }
        _ => (
            residuals(&win, &r_p, &inv_gp, &wh, &beta_p, vce, p + 1),
            residuals(&win, &r_q, &inv_gq, &wb, &beta_q, vce, q + 1),
        ),
    };
    let zwz = (lay.nz > 0).then(|| gamma_parts(&r_p, &wh, &dm, &inv_gp, lay));
    Ok(SideEst {
        n_h,
        n_b,
        beta_p,
        beta_bc,
        inv_gp,
        rx_cl,
        q_mat,
        res_h,
        res_b,
        cl: win.cl.clone(),
        zwz,
    })
}

#[derive(Clone, Debug, Default)]
struct RdResult {
    tau_cl: f64,
    tau_bc: f64,
    tau_cl_l: f64,
    tau_cl_r: f64,
    tau_bc_l: f64,
    tau_bc_r: f64,
    se_cl: f64,
    se_rb: f64,
    v_cl_l: Vec<f64>,
    v_cl_r: Vec<f64>,
    v_rb_l: Vec<f64>,
    v_rb_r: Vec<f64>,
    n_h_l: usize,
    n_h_r: usize,
    n_b_l: usize,
    n_b_r: usize,
    beta_y_l: Vec<f64>,
    beta_y_r: Vec<f64>,
    beta_t_l: Vec<f64>,
    beta_t_r: Vec<f64>,
    gamma: Option<Mat>,
    bias_l: f64,
    bias_r: f64,
    tau_t_cl: f64,
    tau_t_bc: f64,
    tau_t_cl_l: f64,
    tau_t_cl_r: f64,
    tau_t_bc_l: f64,
    tau_t_bc_r: f64,
    se_t_cl: f64,
    se_t_rb: f64,
}

struct EstInputs<'a> {
    left: &'a Side,
    right: &'a Side,
    c: f64,
    p: usize,
    q: usize,
    deriv: usize,
    h: (f64, f64),
    b: (f64, f64),
    kernel: Kernel,
    vce: VceSpec,
    lay: Layout,
    scalepar: f64,
}

fn rd_estimate(inp: &EstInputs<'_>) -> Result<RdResult, SessionError> {
    let (p, q, deriv, lay) = (inp.p, inp.q, inp.deriv, inp.lay);
    let el = side_estimate(
        inp.left, inp.c, p, q, inp.h.0, inp.b.0, inp.kernel, &inp.vce, lay,
    )?;
    let er = side_estimate(
        inp.right, inp.c, p, q, inp.h.1, inp.b.1, inp.kernel, &inp.vce, lay,
    )?;
    let gamma = match (&el.zwz, &er.zwz) {
        (Some(gl), Some(gr)) => Some(gl.pooled(gr).solve()?),
        _ => None,
    };
    let f = factorial(deriv);
    let m = lay.m();
    let comb =
        |beta: &Mat, s: &[f64], row: usize| -> f64 { (0..m).map(|j| s[j] * beta.at(row, j)).sum() };
    let mut out = RdResult {
        n_h_l: el.n_h,
        n_h_r: er.n_h,
        n_b_l: el.n_b,
        n_b_r: er.n_b,
        ..Default::default()
    };
    let s_y = s_sharp(gamma.as_ref(), lay);
    let sp = inp.scalepar;
    out.beta_y_l = (0..=p).map(|r| sp * comb(&el.beta_p, &s_y, r)).collect();
    out.beta_y_r = (0..=p).map(|r| sp * comb(&er.beta_p, &s_y, r)).collect();
    if let Some(g) = &gamma {
        out.gamma = Some(g.clone());
    }
    out.tau_cl_l = sp * f * comb(&el.beta_p, &s_y, deriv);
    out.tau_cl_r = sp * f * comb(&er.beta_p, &s_y, deriv);
    out.tau_bc_l = sp * f * comb(&el.beta_bc, &s_y, deriv);
    out.tau_bc_r = sp * f * comb(&er.beta_bc, &s_y, deriv);
    let vside = |e: &SideEst, rx: &Mat, res: &Mat, k: usize, s: &[f64]| -> Mat {
        let meat = vce_meat(s, rx, res, e.cl.as_deref(), k);
        e.inv_gp.mul(&meat).mul(&e.inv_gp)
    };
    let s_var = if lay.fuzzy {
        let s_t = s_treatment(gamma.as_ref(), lay);
        out.beta_t_l = (0..=p).map(|r| comb(&el.beta_p, &s_t, r)).collect();
        out.beta_t_r = (0..=p).map(|r| comb(&er.beta_p, &s_t, r)).collect();
        let ty_cl = f * (comb(&er.beta_p, &s_y, deriv) - comb(&el.beta_p, &s_y, deriv));
        let ty_bc = f * (comb(&er.beta_bc, &s_y, deriv) - comb(&el.beta_bc, &s_y, deriv));
        out.tau_t_cl_l = f * comb(&el.beta_p, &s_t, deriv);
        out.tau_t_cl_r = f * comb(&er.beta_p, &s_t, deriv);
        out.tau_t_bc_l = f * comb(&el.beta_bc, &s_t, deriv);
        out.tau_t_bc_r = f * comb(&er.beta_bc, &s_t, deriv);
        let tt_cl = out.tau_t_cl_r - out.tau_t_cl_l;
        let tt_bc = out.tau_t_bc_r - out.tau_t_bc_l;
        out.tau_t_cl = tt_cl;
        out.tau_t_bc = tt_bc;
        let ff = f * f;
        let vt_cl_l = vside(&el, &el.rx_cl, &el.res_h, p + 1, &s_t);
        let vt_cl_r = vside(&er, &er.rx_cl, &er.res_h, p + 1, &s_t);
        let vt_rb_l = vside(&el, &el.q_mat, &el.res_b, q + 1, &s_t);
        let vt_rb_r = vside(&er, &er.q_mat, &er.res_b, q + 1, &s_t);
        out.se_t_cl = (ff * (vt_cl_l.at(deriv, deriv) + vt_cl_r.at(deriv, deriv))).sqrt();
        out.se_t_rb = (ff * (vt_rb_l.at(deriv, deriv) + vt_rb_r.at(deriv, deriv))).sqrt();
        let tau_cl = ty_cl / tt_cl;
        let sf = s_fuzzy(ty_cl, tt_cl, gamma.as_ref(), lay);
        let tau_bc = tau_cl - (sf[0] * (ty_cl - ty_bc) + sf[1] * (tt_cl - tt_bc));
        out.tau_cl = sp * tau_cl;
        out.tau_bc = sp * tau_bc;
        // Each side's bias of the ratio, linearised like `tau_bc`.
        let side_bias = |e: &SideEst| {
            let dy = f * (comb(&e.beta_p, &s_y, deriv) - comb(&e.beta_bc, &s_y, deriv));
            let dt = f * (comb(&e.beta_p, &s_t, deriv) - comb(&e.beta_bc, &s_t, deriv));
            sp * (sf[0] * dy + sf[1] * dt)
        };
        out.bias_l = side_bias(&el);
        out.bias_r = side_bias(&er);
        sf
    } else {
        out.tau_cl = out.tau_cl_r - out.tau_cl_l;
        out.tau_bc = out.tau_bc_r - out.tau_bc_l;
        out.bias_l = out.tau_cl_l - out.tau_bc_l;
        out.bias_r = out.tau_cl_r - out.tau_bc_r;
        s_y
    };
    let vcl_l = vside(&el, &el.rx_cl, &el.res_h, p + 1, &s_var);
    let vcl_r = vside(&er, &er.rx_cl, &er.res_h, p + 1, &s_var);
    let vrb_l = vside(&el, &el.q_mat, &el.res_b, q + 1, &s_var);
    let vrb_r = vside(&er, &er.q_mat, &er.res_b, q + 1, &s_var);
    let sc2 = sp * sp * f * f;
    out.se_cl = (sc2 * (vcl_l.at(deriv, deriv) + vcl_r.at(deriv, deriv))).sqrt();
    out.se_rb = (sc2 * (vrb_l.at(deriv, deriv) + vrb_r.at(deriv, deriv))).sqrt();
    out.v_cl_l = vcl_l.v;
    out.v_cl_r = vcl_r.v;
    out.v_rb_l = vrb_l.v;
    out.v_rb_r = vrb_r.v;
    Ok(out)
}

// ------------------------------------------------------------------------------------------
// Bandwidth selection
// ------------------------------------------------------------------------------------------

fn quantile_type2(sorted: &[f64], p: f64) -> f64 {
    let n = sorted.len();
    let np = n as f64 * p;
    let j = np.floor();
    let g = np - j;
    let j = j as usize;
    if g > 0.0 {
        sorted[j.min(n - 1)]
    } else if j == 0 {
        sorted[0]
    } else {
        0.5 * (sorted[j - 1] + sorted[j.min(n - 1)])
    }
}

struct BwInputs<'a> {
    left: &'a Side,
    right: &'a Side,
    c: f64,
    p: usize,
    q: usize,
    deriv: usize,
    kernel: Kernel,
    vce: VceSpec,
    lay: Layout,
    scaleregul: f64,
    bwcheck: Option<usize>,
    bwrestrict: bool,
    /// Mass points detected under `masspoints(adjust)`: the pilot rate uses unique values.
    mass_adjust: bool,
}

#[derive(Clone, Copy, Debug, Default)]
struct Selected {
    h_mserd: f64,
    b_mserd: f64,
    h_msetwo: (f64, f64),
    b_msetwo: (f64, f64),
    h_msesum: f64,
    b_msesum: f64,
}

#[derive(Clone, Copy, Debug, Default)]
struct Needs {
    two: bool,
    sum: bool,
    rd: bool,
}

fn select_bandwidths(inp: &BwInputs<'_>, needs: Needs) -> Result<Selected, SessionError> {
    let mut all_x: Vec<f64> = inp.left.x.iter().chain(&inp.right.x).copied().collect();
    all_x.sort_by(f64::total_cmp);
    let n = all_x.len();
    let nf = n as f64;
    let mean = all_x.iter().sum::<f64>() / nf;
    let sd = (all_x.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (nf - 1.0)).sqrt();
    let iqr = quantile_type2(&all_x, 0.75) - quantile_type2(&all_x, 0.25);
    let bwp = sd.min(iqr / 1.349);
    let range_l = (inp.c - all_x[0]).abs();
    let range_r = (inp.c - all_x[n - 1]).abs();
    let bw_max = range_l.max(range_r);
    let rate_n = if inp.mass_adjust {
        (inp.left.unique_count() + inp.right.unique_count()) as f64
    } else {
        nf
    };
    let mut c_bw = inp.kernel.pilot_constant() * bwp * rate_n.powf(-0.2);
    c_bw = c_bw.min(bw_max);
    let mut bw_min_l = 0.0;
    let mut bw_min_r = 0.0;
    if let Some(chk) = inp.bwcheck {
        let mut ul: Vec<f64> = inp.left.x.clone();
        ul.dedup();
        ul.reverse();
        let mut ur: Vec<f64> = inp.right.x.clone();
        ur.dedup();
        let kl = chk.min(ul.len()).max(1);
        let kr = chk.min(ur.len()).max(1);
        bw_min_l = (ul[kl - 1] - inp.c).abs() * (1.0 + WIDEN);
        bw_min_r = (ur[kr - 1] - inp.c).abs() * (1.0 + WIDEN);
        c_bw = c_bw.max(bw_min_l).max(bw_min_r);
    }
    let ctx = BwCtx {
        c: inp.c,
        kernel: inp.kernel,
        vce: inp.vce,
        lay: inp.lay,
    };
    let (p, q, deriv, sr) = (inp.p, inp.q, inp.deriv, inp.scaleregul);
    let hb_l = range_l * (1.0 + WIDEN);
    let hb_r = range_r * (1.0 + WIDEN);
    let (left, right) = (inp.left, inp.right);
    let cd_l = bw_constants(left, &ctx, q + 1, q + 1, q + 2, c_bw, hb_l, 0.0)?;
    let cd_r = bw_constants(right, &ctx, q + 1, q + 1, q + 2, c_bw, hb_r, 0.0)?;
    let mut out = Selected::default();
    let restrict = |v: f64, lim: f64| if inp.bwrestrict { v.min(lim) } else { v };
    // The `bwcheck` floor applies to the pilot `d` step only (black-box Stata 19.5).
    let floor_l = |v: f64| {
        if inp.bwcheck.is_some() {
            v.max(bw_min_l)
        } else {
            v
        }
    };
    let floor_r = |v: f64| {
        if inp.bwcheck.is_some() {
            v.max(bw_min_r)
        } else {
            v
        }
    };
    let floor_b = |v: f64| floor_r(floor_l(v));
    if needs.two {
        let d_l = floor_l(restrict((cd_l.v / cd_l.b.powi(2)).powf(cd_l.rate), range_l));
        let d_r = floor_r(restrict((cd_r.v / cd_r.b.powi(2)).powf(cd_r.rate), range_r));
        let cb_l = bw_constants(left, &ctx, q, p + 1, q + 1, c_bw, d_l, sr)?;
        let cb_r = bw_constants(right, &ctx, q, p + 1, q + 1, c_bw, d_r, sr)?;
        let b_l = restrict(
            (cb_l.v / (cb_l.b.powi(2) + sr * cb_l.r)).powf(cb_l.rate),
            range_l,
        );
        let b_r = restrict(
            (cb_r.v / (cb_r.b.powi(2) + sr * cb_r.r)).powf(cb_r.rate),
            range_r,
        );
        let ch_l = bw_constants(left, &ctx, p, deriv, q, c_bw, b_l, sr)?;
        let ch_r = bw_constants(right, &ctx, p, deriv, q, c_bw, b_r, sr)?;
        let h_l = restrict(
            (ch_l.v / (ch_l.b.powi(2) + sr * ch_l.r)).powf(ch_l.rate),
            range_l,
        );
        let h_r = restrict(
            (ch_r.v / (ch_r.b.powi(2) + sr * ch_r.r)).powf(ch_r.rate),
            range_r,
        );
        out.h_msetwo = (h_l, h_r);
        out.b_msetwo = (b_l, b_r);
    }
    for (wanted, sign) in [(needs.sum, 1.0), (needs.rd, -1.0)] {
        if !wanted {
            continue;
        }
        let comb_b = |l: &BwConst, r: &BwConst| r.b + sign * l.b;
        let d = floor_b(restrict(
            ((cd_l.v + cd_r.v) / comb_b(&cd_l, &cd_r).powi(2)).powf(cd_l.rate),
            bw_max,
        ));
        let cb_l = bw_constants(left, &ctx, q, p + 1, q + 1, c_bw, d, sr)?;
        let cb_r = bw_constants(right, &ctx, q, p + 1, q + 1, c_bw, d, sr)?;
        let b = restrict(
            ((cb_l.v + cb_r.v) / (comb_b(&cb_l, &cb_r).powi(2) + sr * (cb_r.r + cb_l.r)))
                .powf(cb_l.rate),
            bw_max,
        );
        let ch_l = bw_constants(left, &ctx, p, deriv, q, c_bw, b, sr)?;
        let ch_r = bw_constants(right, &ctx, p, deriv, q, c_bw, b, sr)?;
        let h = restrict(
            ((ch_l.v + ch_r.v) / (comb_b(&ch_l, &ch_r).powi(2) + sr * (ch_r.r + ch_l.r)))
                .powf(ch_l.rate),
            bw_max,
        );
        if sign > 0.0 {
            out.h_msesum = h;
            out.b_msesum = b;
        } else {
            out.h_mserd = h;
            out.b_mserd = b;
        }
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BwMethod {
    Mserd,
    Msetwo,
    Msesum,
    Msecomb1,
    Msecomb2,
    Cerrd,
    Certwo,
    Cersum,
    Cercomb1,
    Cercomb2,
}

impl BwMethod {
    const ALL: [Self; 10] = [
        Self::Mserd,
        Self::Msetwo,
        Self::Msesum,
        Self::Msecomb1,
        Self::Msecomb2,
        Self::Cerrd,
        Self::Certwo,
        Self::Cersum,
        Self::Cercomb1,
        Self::Cercomb2,
    ];

    fn parse(raw: &str) -> Result<Self, SessionError> {
        let lower = raw.trim().to_ascii_lowercase();
        Self::ALL
            .into_iter()
            .find(|m| m.name() == lower)
            .ok_or_else(|| {
                SessionError::runtime(7, format!("bwselect incorrectly specified: {raw}"))
            })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Mserd => "mserd",
            Self::Msetwo => "msetwo",
            Self::Msesum => "msesum",
            Self::Msecomb1 => "msecomb1",
            Self::Msecomb2 => "msecomb2",
            Self::Cerrd => "cerrd",
            Self::Certwo => "certwo",
            Self::Cersum => "cersum",
            Self::Cercomb1 => "cercomb1",
            Self::Cercomb2 => "cercomb2",
        }
    }

    /// Selectors that report separate left/right bandwidths.
    fn two_sided(self) -> bool {
        matches!(
            self,
            Self::Msetwo | Self::Msecomb2 | Self::Certwo | Self::Cercomb2
        )
    }

    fn needs(self) -> Needs {
        match self {
            Self::Mserd | Self::Cerrd => Needs {
                rd: true,
                ..Needs::default()
            },
            Self::Msetwo | Self::Certwo => Needs {
                two: true,
                ..Needs::default()
            },
            Self::Msesum | Self::Cersum => Needs {
                sum: true,
                ..Needs::default()
            },
            Self::Msecomb1 | Self::Cercomb1 => Needs {
                rd: true,
                sum: true,
                ..Needs::default()
            },
            Self::Msecomb2 | Self::Cercomb2 => Needs {
                two: true,
                sum: true,
                rd: true,
            },
        }
    }
}

fn median3(a: f64, b: f64, c: f64) -> f64 {
    let mut v = [a, b, c];
    v.sort_by(f64::total_cmp);
    v[1]
}

/// `((h_l, h_r), (b_l, b_r))` of `method` (`n` observations, estimation order `p`).
fn method_bandwidths(
    sel: &Selected,
    method: BwMethod,
    n: f64,
    p: usize,
) -> ((f64, f64), (f64, f64)) {
    let pf = p as f64;
    let cer = n.powf(-pf / ((3.0 + pf) * (3.0 + 2.0 * pf)));
    let both = |v: f64| (v, v);
    let comb1_h = sel.h_mserd.min(sel.h_msesum);
    let comb1_b = sel.b_mserd.min(sel.b_msesum);
    let comb2_h = (
        median3(sel.h_mserd, sel.h_msetwo.0, sel.h_msesum),
        median3(sel.h_mserd, sel.h_msetwo.1, sel.h_msesum),
    );
    let comb2_b = (
        median3(sel.b_mserd, sel.b_msetwo.0, sel.b_msesum),
        median3(sel.b_mserd, sel.b_msetwo.1, sel.b_msesum),
    );
    let scale = |h: (f64, f64)| (h.0 * cer, h.1 * cer);
    match method {
        BwMethod::Mserd => (both(sel.h_mserd), both(sel.b_mserd)),
        BwMethod::Msetwo => (sel.h_msetwo, sel.b_msetwo),
        BwMethod::Msesum => (both(sel.h_msesum), both(sel.b_msesum)),
        BwMethod::Msecomb1 => (both(comb1_h), both(comb1_b)),
        BwMethod::Msecomb2 => (comb2_h, comb2_b),
        BwMethod::Cerrd => (scale(both(sel.h_mserd)), both(sel.b_mserd)),
        BwMethod::Certwo => (scale(sel.h_msetwo), sel.b_msetwo),
        BwMethod::Cersum => (scale(both(sel.h_msesum)), both(sel.b_msesum)),
        BwMethod::Cercomb1 => (scale(both(comb1_h)), both(comb1_b)),
        BwMethod::Cercomb2 => (scale(comb2_h), comb2_b),
    }
}

// ------------------------------------------------------------------------------------------
// Option parsing helpers
// ------------------------------------------------------------------------------------------

type OptMap = BTreeMap<String, Option<String>>;

fn collect_options(raw: &str, allowed: &[&str]) -> Result<OptMap, SessionError> {
    let mut out = OptMap::new();
    for opt in parse_options(raw)? {
        let name = opt.name.to_ascii_lowercase();
        if !allowed.contains(&name.as_str()) {
            return Err(SessionError::option_not_allowed(&opt.name));
        }
        out.insert(name, opt.arg.map(|a| a.trim().to_string()));
    }
    Ok(out)
}

fn opt_str<'a>(opts: &'a OptMap, name: &str) -> Option<&'a str> {
    opts.get(name).map(|v| v.as_deref().unwrap_or(""))
}

fn parse_real(raw: &str, name: &str) -> Result<f64, SessionError> {
    let t = raw.trim();
    let v = if t.starts_with('.') && t.len() == 1 {
        f64::NAN
    } else {
        t.parse::<f64>().map_err(|_| {
            SessionError::runtime(198, format!("option {name}() incorrectly specified"))
        })?
    };
    Ok(v)
}

fn opt_real(opts: &OptMap, name: &str) -> Result<Option<f64>, SessionError> {
    match opt_str(opts, name) {
        None => Ok(None),
        Some(s) if s.trim().is_empty() => Err(SessionError::runtime(
            198,
            format!("option {name}() incorrectly specified"),
        )),
        Some(s) => parse_real(s, name).map(Some),
    }
}

/// A Stata `integer` option argument: a non-integer is `r(126)`.
fn opt_integer(opts: &OptMap, name: &str) -> Result<Option<i64>, SessionError> {
    match opt_real(opts, name)? {
        None => Ok(None),
        Some(v) if v.fract() != 0.0 || !v.is_finite() => Err(SessionError::runtime(
            126,
            format!("option {name}() must be an integer"),
        )),
        Some(v) => Ok(Some(v as i64)),
    }
}

fn opt_reals(opts: &OptMap, name: &str) -> Result<Option<Vec<f64>>, SessionError> {
    match opt_str(opts, name) {
        None => Ok(None),
        Some(s) => s
            .split_whitespace()
            .map(|t| parse_real(t, name))
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
    }
}

fn on_off(opts: &OptMap, name: &str, default: bool) -> Result<bool, SessionError> {
    match opt_str(opts, name).map(|s| s.trim().to_ascii_lowercase()) {
        None => Ok(default),
        Some(s) if s == "on" => Ok(true),
        Some(s) if s == "off" => Ok(false),
        Some(s) => Err(SessionError::runtime(
            198,
            format!("{name}() incorrectly specified: {s}"),
        )),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MassPoints {
    Off,
    Check,
    Adjust,
}

fn parse_masspoints(opts: &OptMap) -> Result<MassPoints, SessionError> {
    match opt_str(opts, "masspoints").map(|s| s.trim().to_ascii_lowercase()) {
        None => Ok(MassPoints::Adjust),
        Some(s) if s == "adjust" => Ok(MassPoints::Adjust),
        Some(s) if s == "check" => Ok(MassPoints::Check),
        Some(s) if s == "off" => Ok(MassPoints::Off),
        Some(s) => Err(SessionError::runtime(
            198,
            format!("masspoints() incorrectly specified: {s}"),
        )),
    }
}

fn parse_vce(opts: &OptMap) -> Result<(VceSpec, Option<String>), SessionError> {
    let mut spec = VceSpec {
        kind: VceKind::Nn,
        nnmatch: 3,
        cluster: false,
    };
    let Some(raw) = opt_str(opts, "vce") else {
        return Ok((spec, None));
    };
    let toks: Vec<&str> = raw.split_whitespace().collect();
    let Some(first) = toks.first() else {
        return Ok((spec, None));
    };
    let kind = first.to_ascii_lowercase();
    let mut cluster = None;
    match kind.as_str() {
        "nn" => {
            if let Some(m) = toks.get(1) {
                let v = parse_real(m, "vce")?;
                if v.is_nan() || v < 1.0 || v.fract() != 0.0 {
                    return Err(SessionError::runtime(
                        411,
                        "nnmatch must be a positive integer",
                    ));
                }
                spec.nnmatch = v as usize;
            }
        }
        "hc0" => spec.kind = VceKind::Hc0,
        "hc1" => spec.kind = VceKind::Hc1,
        "hc2" => spec.kind = VceKind::Hc2,
        "hc3" => spec.kind = VceKind::Hc3,
        "cluster" | "nncluster" => {
            let Some(var) = toks.get(1) else {
                return Err(SessionError::runtime(2001, "cluster variable required"));
            };
            // Clustered variances use plain residuals (`cluster` and `nncluster` agree in
            // black-box Stata 19.5).
            spec.kind = VceKind::Hc0;
            spec.cluster = true;
            cluster = Some((*var).to_string());
            if kind == "nncluster"
                && let Some(m) = toks.get(2)
            {
                let v = parse_real(m, "vce")?;
                if v.is_nan() || v < 1.0 || v.fract() != 0.0 {
                    return Err(SessionError::runtime(
                        411,
                        "nnmatch must be a positive integer",
                    ));
                }
                spec.nnmatch = v as usize;
            }
        }
        _ => {
            return Err(SessionError::runtime(
                7,
                format!("vce() incorrectly specified: {raw}"),
            ));
        }
    }
    Ok((spec, cluster))
}

// ------------------------------------------------------------------------------------------
// Data extraction
// ------------------------------------------------------------------------------------------

/// The estimation sample sorted by the running variable (stable in dataset order).
struct RdData {
    x: Vec<f64>,
    y: Vec<f64>,
    t: Option<Vec<f64>>,
    z: Vec<Vec<f64>>,
    fw: Option<Vec<f64>>,
    cl: Option<Vec<f64>>,
    /// Original dataset rows in sorted order.
    rows: Vec<usize>,
    mask: Vec<bool>,
}

impl RdData {
    fn n(&self) -> usize {
        self.x.len()
    }

    /// Left (`x < c`) and right sides with outcome columns `y [t] covs`.
    fn sides(&self, c: f64, with_t: bool, covs: &[usize], group_ties: bool) -> (Side, Side) {
        let build = |sel: Vec<usize>| -> Side {
            let mut d = vec![sel.iter().map(|&i| self.y[i]).collect::<Vec<_>>()];
            if with_t && let Some(t) = &self.t {
                d.push(sel.iter().map(|&i| t[i]).collect());
            }
            for &j in covs {
                d.push(sel.iter().map(|&i| self.z[j][i]).collect());
            }
            let mut s = Side {
                x: sel.iter().map(|&i| self.x[i]).collect(),
                d,
                fw: self
                    .fw
                    .as_ref()
                    .map(|f| sel.iter().map(|&i| f[i]).collect()),
                cl: self
                    .cl
                    .as_ref()
                    .map(|f| sel.iter().map(|&i| f[i]).collect()),
                ..Default::default()
            };
            s.compute_dups(group_ties);
            s
        };
        let n = self.n();
        let left = build((0..n).filter(|&i| self.x[i] < c).collect());
        let right = build((0..n).filter(|&i| self.x[i] >= c).collect());
        (left, right)
    }
}

struct VarRoles<'a> {
    y: &'a str,
    x: &'a str,
    t: Option<&'a str>,
    covs: &'a [String],
    weights: Option<&'a str>,
    cluster: Option<&'a str>,
}

fn variable_exists(session: &StataSession, name: &str) -> Result<(), SessionError> {
    if session.dataset().variable(name).is_none() {
        return Err(SessionError::runtime(
            111,
            format!("variable {name} not found"),
        ));
    }
    Ok(())
}

fn is_numeric(session: &StataSession, name: &str) -> bool {
    session
        .dataset()
        .variable(name)
        .is_some_and(|v| v.storage_type().is_numeric())
}

fn numeric_column(session: &StataSession, name: &str, rows: &[usize]) -> Vec<f64> {
    let var = session.dataset().variable(name);
    rows.iter()
        .map(|&r| match var.and_then(|v| v.data().get_num(r)) {
            Some(StataNum::Finite(v)) => v,
            _ => f64::NAN,
        })
        .collect()
}

/// Cluster identifiers as numbers (string clusters map to their sorted-unique index).
fn cluster_column(session: &StataSession, name: &str, rows: &[usize]) -> Vec<f64> {
    if is_numeric(session, name) {
        return numeric_column(session, name, rows);
    }
    let var = session.dataset().variable(name);
    let text: Vec<String> = rows
        .iter()
        .map(|&r| match var.and_then(|v| v.data().get(r)) {
            Some(StataValue::Str(s)) => s,
            Some(other) => format!("{other:?}"),
            None => String::new(),
        })
        .collect();
    let mut uniq: Vec<&String> = text.iter().collect();
    uniq.sort();
    uniq.dedup();
    text.iter()
        .map(|s| uniq.binary_search(&s).map_or(f64::NAN, |i| i as f64))
        .collect()
}

fn load_data(
    session: &StataSession,
    roles: &VarRoles<'_>,
    if_expr: Option<String>,
    in_range: Option<crate::commands::InRange>,
) -> Result<RdData, SessionError> {
    let mut numeric = vec![roles.y.to_string(), roles.x.to_string()];
    numeric.extend(roles.t.map(str::to_string));
    numeric.extend(roles.covs.iter().cloned());
    numeric.extend(roles.weights.map(str::to_string));
    let any_type: Vec<String> = roles.cluster.map(str::to_string).into_iter().collect();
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
    let kept = sample.kept_rows().to_vec();
    let x0 = numeric_column(session, roles.x, &kept);
    let mut order: Vec<usize> = (0..kept.len()).collect();
    order.sort_by(|&a, &b| x0[a].total_cmp(&x0[b]).then(a.cmp(&b)));
    let rows: Vec<usize> = order.iter().map(|&i| kept[i]).collect();
    let fw = roles.weights.map(|w| numeric_column(session, w, &rows));
    if let Some(w) = &fw
        && w.iter().any(|&v| v < 0.0)
    {
        return Err(SessionError::runtime(125, "weights must be non-negative"));
    }
    Ok(RdData {
        x: numeric_column(session, roles.x, &rows),
        y: numeric_column(session, roles.y, &rows),
        t: roles.t.map(|t| numeric_column(session, t, &rows)),
        z: roles
            .covs
            .iter()
            .map(|z| numeric_column(session, z, &rows))
            .collect(),
        fw,
        cl: roles.cluster.map(|c| cluster_column(session, c, &rows)),
        rows,
        mask: sample.kept_mask(),
    })
}

/// Relative squared-norm tolerance of the `covs_drop(on)` collinearity screen (black-box Stata
/// 19.5 + `rdrobust` 20261207: `z + 5e-5 w` is dropped next to `z`, `z + 6e-5 w` is kept).
const COVS_DROP_TOL: f64 = 1e-9;

/// Covariates kept by `covs_drop(on)`, visiting `z` in `order`: a covariate whose residual on the
/// constant and the earlier kept covariates has squared norm at most [`COVS_DROP_TOL`] times its
/// own raw squared norm is dropped. The test is relative to each column's own norm, so it is
/// invariant to the units of every covariate (`1e-11 z` and `1e11 z` behave like `z`).
fn noncollinear_covs(z: &[Vec<f64>], n: usize, order: &[usize]) -> Vec<usize> {
    let mut basis: Vec<Vec<f64>> = vec![vec![1.0; n]];
    let norm = |v: &[f64]| v.iter().map(|a| a * a).sum::<f64>().sqrt();
    let mut kept = Vec::new();
    for &j in order {
        let col = &z[j];
        let mut r = col.clone();
        let orig = norm(&r);
        for _ in 0..2 {
            for b in &basis {
                let bb: f64 = b.iter().map(|a| a * a).sum();
                let proj: f64 = r.iter().zip(b).map(|(a, c)| a * c).sum::<f64>() / bb;
                for (ri, bi) in r.iter_mut().zip(b) {
                    *ri -= proj * bi;
                }
            }
        }
        let rn = norm(&r);
        if orig > 0.0 && orig.is_finite() && rn * rn > COVS_DROP_TOL * orig * orig {
            kept.push(j);
            basis.push(r);
        }
    }
    kept
}

/// Covariate indices in byte-sorted name order: `rdrobust` screens and reports the kept
/// covariates (`e(covs)`, `e(coef_covs)` rows) in this order (black-box Stata 19.5 +
/// `rdrobust` 20261207: `covs(z w)` posts `e(covs) = "w z"`, `covs(z Zup)` posts `"Zup z"`).
fn sorted_cov_order(covs: &[String]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..covs.len()).collect();
    order.sort_by(|&a, &b| covs[a].as_bytes().cmp(covs[b].as_bytes()).then(a.cmp(&b)));
    order
}

// ------------------------------------------------------------------------------------------
// e() helpers
// ------------------------------------------------------------------------------------------

fn scalar(v: f64) -> StataScalar {
    if v.is_finite() {
        StataScalar::from_f64(v)
    } else {
        StataScalar::Missing(StataMissing::Dot)
    }
}

fn cell(v: f64) -> MatrixCell {
    if v.is_finite() {
        MatrixCell::Finite(v)
    } else {
        MatrixCell::Missing(StataMissing::Dot)
    }
}

fn named(names: &[&str]) -> Vec<(String, String)> {
    names
        .iter()
        .map(|n| (String::new(), (*n).to_string()))
        .collect()
}

fn numbered(prefix: &str, k: usize) -> Vec<(String, String)> {
    (1..=k)
        .map(|i| (String::new(), format!("{prefix}{i}")))
        .collect()
}

fn matrix(rows: Vec<(String, String)>, cols: Vec<(String, String)>, values: &[f64]) -> StataMatrix {
    StataMatrix {
        rows: rows.len(),
        cols: cols.len(),
        row_stripes: rows,
        col_stripes: cols,
        values: values.iter().map(|&v| cell(v)).collect(),
        notes: Default::default(),
    }
}

fn column_vector(values: &[f64]) -> StataMatrix {
    matrix(numbered("r", values.len()), numbered("c", 1), values)
}

/// `round(v, .001)` as Stata's macro expansion prints it (`.07`, `.5700000000000001`, `-.064`).
fn round3_text(v: f64) -> String {
    let r = ((v / 0.001) + 0.5).floor() * 0.001;
    format_macro_number(r)
}

fn normal() -> Normal {
    Normal::new(0.0, 1.0).expect("standard normal")
}

// ------------------------------------------------------------------------------------------
// rdrobust / rdbwselect front end
// ------------------------------------------------------------------------------------------

const RD_OPTIONS: &[&str] = &[
    "c",
    "fuzzy",
    "deriv",
    "p",
    "q",
    "h",
    "b",
    "rho",
    "covs",
    "covs_drop",
    "kernel",
    "weights",
    "bwselect",
    "vce",
    "level",
    "all",
    "scalepar",
    "scaleregul",
    "masspoints",
    "bwcheck",
    "bwrestrict",
    "stdvars",
    "nochecks",
    "detail",
];

const BW_OPTIONS: &[&str] = &[
    "c",
    "fuzzy",
    "deriv",
    "p",
    "q",
    "covs",
    "covs_drop",
    "kernel",
    "weights",
    "bwselect",
    "vce",
    "all",
    "scaleregul",
    "masspoints",
    "bwcheck",
    "bwrestrict",
    "stdvars",
    "nochecks",
    "detail",
];

/// Parsed `rdrobust` / `rdbwselect` invocation.
struct RdSetup {
    y: String,
    x: String,
    c: f64,
    p: usize,
    q: usize,
    deriv: usize,
    kernel: Kernel,
    vce: VceSpec,
    cluster: Option<String>,
    fuzzy: Option<String>,
    sharpbw: bool,
    covs: Vec<String>,
    kept_covs: Vec<usize>,
    bwselect: BwMethod,
    bwselect_given: bool,
    scaleregul: f64,
    masspoints: MassPoints,
    bwcheck: Option<usize>,
    bwrestrict: bool,
    all: bool,
    data: RdData,
}

fn parse_setup(
    session: &StataSession,
    rest: &str,
    allowed: &[&str],
    bwselect_cmd: bool,
) -> Result<(RdSetup, OptMap), SessionError> {
    let (main, opts_raw) = split_options(rest);
    let opts = collect_options(opts_raw, allowed)?;
    let (var_part, if_expr, in_range) = extract_if_in(main)?;
    let tokens: Vec<&str> = var_part.split_whitespace().collect();
    if tokens.is_empty() {
        return Err(SessionError::runtime(100, "varlist required"));
    }
    let vars = resolve_varlist(session.dataset(), var_part.trim(), false)?;
    if vars.len() < 2 {
        let rc = if bwselect_cmd { 125 } else { 100 };
        return Err(SessionError::runtime(rc, "too few variables specified"));
    }
    let (y, x) = (vars[0].clone(), vars[1].clone());
    if !is_numeric(session, &y) {
        return Err(SessionError::runtime(2001, format!("{y} must be numeric")));
    }
    if !is_numeric(session, &x) {
        return Err(SessionError::runtime(125, format!("{x} must be numeric")));
    }

    let c = opt_real(&opts, "c")?.unwrap_or(0.0);
    let deriv = match opt_integer(&opts, "deriv")? {
        None => 0,
        Some(d) if d < 0 => {
            return Err(SessionError::runtime(411, "deriv() must be non-negative"));
        }
        Some(d) => d as usize,
    };
    let p = match opt_integer(&opts, "p")? {
        None if deriv > 0 => deriv + 1,
        None => 1,
        Some(v) if v < 0 => return Err(SessionError::runtime(411, "p() must be non-negative")),
        Some(v) => v as usize,
    };
    let q = match opt_integer(&opts, "q")? {
        None | Some(0) => p + 1,
        Some(v) if v <= p as i64 => {
            return Err(SessionError::runtime(125, "q must be greater than p"));
        }
        Some(v) => v as usize,
    };
    if deriv > p {
        return Err(SessionError::runtime(
            125,
            "deriv() can not be larger than p()",
        ));
    }
    let kernel = Kernel::parse_strict(opt_str(&opts, "kernel").unwrap_or(""))?;
    let (vce, cluster) = parse_vce(&opts)?;
    let bwselect_given = opt_str(&opts, "bwselect").is_some_and(|s| !s.trim().is_empty());
    let bwselect = match opt_str(&opts, "bwselect") {
        Some(s) if !s.trim().is_empty() => BwMethod::parse(s)?,
        _ => BwMethod::Mserd,
    };
    let scaleregul = opt_real(&opts, "scaleregul")?.unwrap_or(1.0);
    let masspoints = parse_masspoints(&opts)?;
    let bwcheck = match opt_real(&opts, "bwcheck")? {
        Some(v) if v > 0.0 => Some(v as usize),
        _ => None,
    };
    let bwrestrict = on_off(&opts, "bwrestrict", true)?;
    let covs_drop = on_off(&opts, "covs_drop", true)?;
    // `stdvars(on)` standardises and rescales back; the reported results are unchanged.
    on_off(&opts, "stdvars", false)?;

    let (fuzzy, sharpbw) = match opt_str(&opts, "fuzzy") {
        None => (None, false),
        Some(s) => {
            let toks: Vec<&str> = s.split_whitespace().collect();
            match toks.as_slice() {
                [] => (None, false),
                [t] => (Some((*t).to_string()), false),
                [t, opt] if opt.eq_ignore_ascii_case("sharpbw") => (Some((*t).to_string()), true),
                _ => {
                    return Err(SessionError::runtime(125, "fuzzy() incorrectly specified"));
                }
            }
        }
    };
    let covs: Vec<String> = match opt_str(&opts, "covs") {
        Some(s) if !s.trim().is_empty() => resolve_varlist(session.dataset(), s, false)?,
        _ => Vec::new(),
    };
    let weights = opt_str(&opts, "weights")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    for name in fuzzy
        .iter()
        .chain(&covs)
        .chain(weights.iter())
        .chain(cluster.iter())
    {
        variable_exists(session, name)?;
    }
    if let Some(t) = &fuzzy
        && !is_numeric(session, t)
    {
        return Err(SessionError::runtime(125, format!("{t} must be numeric")));
    }

    let data = load_data(
        session,
        &VarRoles {
            y: &y,
            x: &x,
            t: fuzzy.as_deref(),
            covs: &covs,
            weights: weights.as_deref(),
            cluster: cluster.as_deref(),
        },
        if_expr,
        in_range,
    )?;
    let n = data.n();
    let n_l = data.x.iter().filter(|&&v| v < c).count();
    if n_l == 0 || n_l == n {
        return Err(SessionError::runtime(
            125,
            "c() should be set within the range of the running variable",
        ));
    }
    let kept_covs = if covs_drop {
        noncollinear_covs(&data.z, n, &sorted_cov_order(&covs))
    } else {
        (0..covs.len()).collect()
    };
    let all = opts.contains_key("all");
    Ok((
        RdSetup {
            y,
            x,
            c,
            p,
            q,
            deriv,
            kernel,
            vce,
            cluster,
            fuzzy,
            sharpbw,
            covs,
            kept_covs,
            bwselect,
            bwselect_given,
            scaleregul,
            masspoints,
            bwcheck,
            bwrestrict,
            all,
            data,
        },
        opts,
    ))
}

/// Mass-point detection: `(adjust, share_l, share_r)`.
fn mass_points(setup: &RdSetup, left: &Side, right: &Side) -> (bool, f64, f64) {
    if setup.masspoints == MassPoints::Off {
        return (false, 0.0, 0.0);
    }
    let ml = 1.0 - left.unique_count() as f64 / left.n() as f64;
    let mr = 1.0 - right.unique_count() as f64 / right.n() as f64;
    let detected = ml >= 0.2 || mr >= 0.2;
    (detected && setup.masspoints == MassPoints::Adjust, ml, mr)
}

fn warn_mass_points(session: &mut StataSession, ml: f64, mr: f64) {
    if session.output_enabled() && (ml >= 0.2 || mr >= 0.2) {
        session.write_output_line("Mass points detected in the running variable.");
    }
}

/// Runs the bandwidth selectors `needs` on the setup's sample.
fn run_selection(
    setup: &RdSetup,
    needs: Needs,
    mass_adjust: bool,
) -> Result<Selected, SessionError> {
    let with_t = setup.fuzzy.is_some() && !setup.sharpbw;
    let (left, right) = setup.data.sides(setup.c, with_t, &setup.kept_covs, true);
    let bwcheck = setup.bwcheck.or_else(|| mass_adjust.then_some(10));
    select_bandwidths(
        &BwInputs {
            left: &left,
            right: &right,
            c: setup.c,
            p: setup.p,
            q: setup.q,
            deriv: setup.deriv,
            kernel: setup.kernel,
            vce: setup.vce,
            lay: Layout {
                fuzzy: with_t,
                nz: setup.kept_covs.len(),
            },
            scaleregul: setup.scaleregul,
            bwcheck,
            bwrestrict: setup.bwrestrict,
            mass_adjust,
        },
        needs,
    )
}

/// Sample size of the CER rescaling: the number of clusters under clustered variances.
fn cer_size(setup: &RdSetup) -> f64 {
    n_clusters(setup).unwrap_or(setup.data.n() as f64)
}

fn n_clusters(setup: &RdSetup) -> Option<f64> {
    let cl = setup.data.cl.as_ref()?;
    let count = |pred: &dyn Fn(f64) -> bool| -> usize {
        let mut ids: Vec<f64> = cl
            .iter()
            .zip(&setup.data.x)
            .filter(|(_, x)| pred(**x))
            .map(|(g, _)| *g)
            .collect();
        ids.sort_by(f64::total_cmp);
        ids.dedup();
        ids.len()
    };
    let c = setup.c;
    Some((count(&|x| x < c) + count(&|x| x >= c)) as f64)
}

fn two_values(opts: &OptMap, name: &str) -> Result<Option<(f64, f64)>, SessionError> {
    let Some(vals) = opt_reals(opts, name)? else {
        return Ok(None);
    };
    match vals.as_slice() {
        [] => Ok(None),
        [v] => Ok(Some((*v, *v))),
        [l, r] => Ok(Some((*l, *r))),
        _ => Err(SessionError::runtime(
            125,
            format!("{name}() takes at most two values"),
        )),
    }
}

/// `rdrobust depvar runvar [if] [in] [, options]`.
pub fn exec_rdrobust(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (setup, opts) = parse_setup(session, rest, RD_OPTIONS, false)?;
    let level = opt_real(&opts, "level")?.unwrap_or(95.0);
    if !(level > 0.0 && level < 100.0) {
        return Err(SessionError::runtime(
            125,
            "level() must be between 0 and 100",
        ));
    }
    let scalepar = opt_real(&opts, "scalepar")?.unwrap_or(1.0);
    let rho = opt_real(&opts, "rho")?.filter(|r| *r > 0.0);
    let h_given = two_values(&opts, "h")?;
    let b_given = two_values(&opts, "b")?;
    if let Some((l, r)) = h_given {
        if l == 0.0 || r == 0.0 {
            return Err(SessionError::runtime(506, "h() must be positive"));
        }
        if l < 0.0 || r < 0.0 {
            return Err(insufficient());
        }
    }

    let with_t = setup.fuzzy.is_some();
    let (left, right) = setup.data.sides(setup.c, with_t, &setup.kept_covs, true);
    let (mass_adjust, ml, mr) = mass_points(&setup, &left, &right);
    warn_mass_points(session, ml, mr);
    let n = setup.data.n() as f64;

    // Below 20 observations no bandwidth is selected: both sides use the largest distance to
    // the cutoff, exactly as if it had been passed in `h()`.
    let h_given = h_given.or_else(|| {
        let xs = &setup.data.x;
        (xs.len() < SMALL_SAMPLE).then(|| {
            let reach = (setup.c - xs[0]).max(xs[xs.len() - 1] - setup.c);
            (reach, reach)
        })
    });
    let (h, b, bw_label) = if let Some(h) = h_given {
        let b = match (b_given, rho) {
            (Some(b), _) => b,
            (None, Some(r)) => (h.0 / r, h.1 / r),
            (None, None) => h,
        };
        (h, b, "Manual".to_string())
    } else {
        let sel = run_selection(&setup, setup.bwselect.needs(), mass_adjust)?;
        let (h, b) = method_bandwidths(&sel, setup.bwselect, cer_size(&setup), setup.p);
        let b = match rho {
            Some(r) => (h.0 / r, h.1 / r),
            None => b,
        };
        (h, b, setup.bwselect.name().to_string())
    };

    let lay = Layout {
        fuzzy: with_t,
        nz: setup.kept_covs.len(),
    };
    let est = rd_estimate(&EstInputs {
        left: &left,
        right: &right,
        c: setup.c,
        p: setup.p,
        q: setup.q,
        deriv: setup.deriv,
        h,
        b,
        kernel: setup.kernel,
        vce: setup.vce,
        lay,
        scalepar,
    })?;

    let z = normal().inverse_cdf(1.0 - (1.0 - level / 100.0) / 2.0);
    let pv = |t: f64, s: f64| 2.0 * normal().cdf(-(t / s).abs());
    let pv_cl = pv(est.tau_cl, est.se_cl);
    let pv_bc = pv(est.tau_bc, est.se_cl);
    let pv_rb = pv(est.tau_bc, est.se_rb);
    let ci_cl = (est.tau_cl - z * est.se_cl, est.tau_cl + z * est.se_cl);
    let ci_bc = (est.tau_bc - z * est.se_cl, est.tau_bc + z * est.se_cl);
    let ci_rb = (est.tau_bc - z * est.se_rb, est.tau_bc + z * est.se_rb);

    session.clear_estimation();
    {
        let e = session.e_returns_mut();
        e.clear();
        let mut put = |k: &str, v: f64| e.set_scalar(k, scalar(v));
        put("N", n);
        put("N_l", left.n() as f64);
        put("N_r", right.n() as f64);
        put("N_h_l", est.n_h_l as f64);
        put("N_h_r", est.n_h_r as f64);
        put("N_b_l", est.n_b_l as f64);
        put("N_b_r", est.n_b_r as f64);
        put("c", setup.c);
        put("p", setup.p as f64);
        put("q", setup.q as f64);
        put("h_l", h.0);
        put("h_r", h.1);
        put("b_l", b.0);
        put("b_r", b.1);
        put("tau_cl", est.tau_cl);
        put("tau_cl_l", est.tau_cl_l);
        put("tau_cl_r", est.tau_cl_r);
        put("tau_bc", est.tau_bc);
        put("tau_bc_l", est.tau_bc_l);
        put("tau_bc_r", est.tau_bc_r);
        if let Some(g) = n_clusters(&setup) {
            put("n_clust", g);
        }
        if with_t {
            put("tau_T_bc_r", est.tau_t_bc_r);
            put("tau_T_bc_l", est.tau_t_bc_l);
            put("tau_T_cl_r", est.tau_t_cl_r);
            put("tau_T_cl_l", est.tau_t_cl_l);
            put("se_tau_T_rb", est.se_t_rb);
            put("se_tau_T_cl", est.se_t_cl);
            put("tau_T_bc", est.tau_t_bc);
            put("tau_T_cl", est.tau_t_cl);
        }
        put("pv_rb", pv_rb);
        put("pv_bc", pv_bc);
        put("pv_cl", pv_cl);
        put("ci_r_rb", ci_rb.1);
        put("ci_l_rb", ci_rb.0);
        put("ci_r_cl", ci_cl.1);
        put("ci_l_cl", ci_cl.0);
        put("level", level);
        put("se_tau_rb", est.se_rb);
        put("se_tau_cl", est.se_cl);
        put("bias_r", est.bias_r);
        put("bias_l", est.bias_l);

        let cols = named(&["Conventional", "Bias-corrected", "Robust"]);
        e.set_matrix(
            "b",
            matrix(
                named(&["y1"]),
                cols.clone(),
                &[est.tau_cl, est.tau_bc, est.tau_bc],
            ),
        );
        let (v1, v3) = (est.se_cl * est.se_cl, est.se_rb * est.se_rb);
        e.set_matrix(
            "V",
            matrix(
                cols.clone(),
                cols.clone(),
                &[v1, 0.0, 0.0, 0.0, v1, 0.0, 0.0, 0.0, v3],
            ),
        );
        e.set_matrix(
            "ci",
            matrix(
                cols,
                named(&["ll", "ul"]),
                &[ci_cl.0, ci_cl.1, ci_bc.0, ci_bc.1, ci_rb.0, ci_rb.1],
            ),
        );
        let k = setup.p + 1;
        for (name, vals) in [
            ("V_rb_r", &est.v_rb_r),
            ("V_rb_l", &est.v_rb_l),
            ("V_cl_r", &est.v_cl_r),
            ("V_cl_l", &est.v_cl_l),
        ] {
            e.set_matrix(name, matrix(numbered("r", k), numbered("c", k), vals));
        }
        if let Some(g) = &est.gamma {
            // One column per outcome (`y`, then the treatment of a fuzzy design).
            e.set_matrix(
                "coef_covs",
                matrix(numbered("r", g.r), numbered("c", g.c), &g.v),
            );
        }
        e.set_matrix("beta_Y_p_l", column_vector(&est.beta_y_l));
        e.set_matrix("beta_Y_p_r", column_vector(&est.beta_y_r));
        if with_t {
            e.set_matrix("beta_T_p_l", column_vector(&est.beta_t_l));
            e.set_matrix("beta_T_p_r", column_vector(&est.beta_t_r));
        }
        e.set_matrix(
            "bws",
            matrix(
                named(&["h", "b"]),
                named(&["left", "right"]),
                &[h.0, h.1, b.0, b.1],
            ),
        );

        let title = match (with_t, lay.nz > 0) {
            (false, false) => "Sharp RD estimates",
            (false, true) => "Sharp RD estimates (covariate-adjusted)",
            (true, false) => "Fuzzy RD estimates",
            (true, true) => "Fuzzy RD estimates (covariate-adjusted)",
        };
        e.set_macro("precision", "double");
        e.set_macro("cmd", "rdrobust");
        e.set_macro("cmdline", format!("rdrobust {}", rest.trim()));
        e.set_macro("title", title);
        e.set_macro("depvar", setup.y.clone());
        e.set_macro("runningvar", setup.x.clone());
        if let Some(cl) = &setup.cluster {
            e.set_macro("clustvar", cl.clone());
        }
        if lay.nz > 0 {
            let kept: Vec<&str> = setup
                .kept_covs
                .iter()
                .map(|&j| setup.covs[j].as_str())
                .collect();
            e.set_macro("covs", kept.join(" "));
        }
        e.set_macro("vce_type", setup.vce.type_label());
        e.set_macro("vce_select", setup.vce.type_label().to_ascii_lowercase());
        e.set_macro("bwselect", bw_label.clone());
        e.set_macro("kernel", setup.kernel.label());
        e.set_macro(
            "ci_rb",
            format!("[{} ; {}]", round3_text(ci_rb.0), round3_text(ci_rb.1)),
        );
        e.set_macro("properties", "b V");
    }
    session.set_e_sample(Some(setup.data.mask.clone()))?;
    session.set_last_rc(0);

    if session.output_enabled() {
        let lines = rdrobust_display(&RdDisplay {
            setup: &setup,
            est: &est,
            left_n: left.n(),
            right_n: right.n(),
            h,
            b,
            bw_label: &bw_label,
            level,
            z,
            pvs: (pv_cl, pv_rb),
            cis: (ci_cl, ci_rb),
        });
        for line in lines {
            session.write_output_line(&line);
        }
    }
    Ok(())
}

struct RdDisplay<'a> {
    setup: &'a RdSetup,
    est: &'a RdResult,
    left_n: usize,
    right_n: usize,
    h: (f64, f64),
    b: (f64, f64),
    bw_label: &'a str,
    level: f64,
    z: f64,
    pvs: (f64, f64),
    cis: ((f64, f64), (f64, f64)),
}

fn rdrobust_display(d: &RdDisplay<'_>) -> Vec<String> {
    let s = d.setup;
    let est = d.est;
    let mut out = Vec::new();
    let kind = if s.fuzzy.is_some() { "Fuzzy" } else { "Sharp" };
    out.push(String::new());
    out.push(format!(
        "{kind} RD estimates using local polynomial regression."
    ));
    out.push(String::new());
    let n = s.data.n();
    let rows: Vec<(String, String, String)> = vec![
        (
            "Number of obs".into(),
            d.left_n.to_string(),
            d.right_n.to_string(),
        ),
        (
            "Eff. Number of obs".into(),
            est.n_h_l.to_string(),
            est.n_h_r.to_string(),
        ),
        ("Order est. (p)".into(), s.p.to_string(), s.p.to_string()),
        ("Order bias (q)".into(), s.q.to_string(), s.q.to_string()),
        (
            "BW est. (h)".into(),
            format!("{:.3}", d.h.0),
            format!("{:.3}", d.h.1),
        ),
        (
            "BW bias (b)".into(),
            format!("{:.3}", d.b.0),
            format!("{:.3}", d.b.1),
        ),
        (
            "rho (h/b)".into(),
            format!("{:.3}", d.h.0 / d.b.0),
            format!("{:.3}", d.h.1 / d.b.1),
        ),
    ];
    let side = [
        format!("Number of obs  = {n:>12}"),
        format!("BW type        = {:>12}", d.bw_label),
        format!("Kernel         = {:>12}", s.kernel.label()),
        format!("VCE method     = {:>12}", s.vce.type_label()),
    ];
    out.push(format!(
        "{:>19} | {:>10} {:>10}      {}",
        format!("Cutoff c = {}", format_macro_number(s.c)),
        "Left of c",
        "Right of c",
        side[0]
    ));
    out.push(format!(
        "{}+{}      {}",
        "-".repeat(20),
        "-".repeat(22),
        side[1]
    ));
    for (i, (label, l, r)) in rows.iter().enumerate() {
        let extra = side.get(i + 2).cloned().unwrap_or_default();
        let line = format!("{label:>19} | {l:>10} {r:>10}      {extra}");
        out.push(line.trim_end().to_string());
    }
    out.push(String::new());
    if s.fuzzy.is_some() {
        out.push(format!(
            "First-stage estimates. Outcome: {}. Running variable: {}.",
            s.fuzzy.as_deref().unwrap_or(""),
            s.x
        ));
        out.push(format!(
            "    Conventional: {:>10.5}  (se {:.5})",
            est.tau_t_cl, est.se_t_cl
        ));
        out.push(String::new());
    }
    out.push(format!("Outcome: {}. Running variable: {}.", s.y, s.x));
    out.push("-".repeat(78));
    out.push(format!(
        "{:>18} | {:>10} {:>10} {:>8} {:>8}  [{}% Conf. Interval]",
        "Method",
        "Coef.",
        "Std. Err.",
        "z",
        "P>|z|",
        format_macro_number(d.level)
    ));
    out.push(format!("{}+{}", "-".repeat(19), "-".repeat(58)));
    let row = |label: &str, coef: Option<f64>, se: f64, pv: f64, ci: (f64, f64)| -> String {
        let coef_text = coef.map_or_else(|| "-".to_string(), |c| format!("{c:.5}"));
        let zt = coef.map_or_else(|| "-".to_string(), |c| format!("{:.4}", c / se));
        format!(
            "{label:>18} | {coef_text:>10} {se:>10.5} {zt:>8} {pv:>8.3}  {:>10.5} {:>10.5}",
            ci.0, ci.1
        )
    };
    out.push(row(
        "Conventional",
        Some(est.tau_cl),
        est.se_cl,
        d.pvs.0,
        d.cis.0,
    ));
    if s.all {
        let ci_bc = (est.tau_bc - d.z * est.se_cl, est.tau_bc + d.z * est.se_cl);
        let pv_bc = 2.0 * normal().cdf(-(est.tau_bc / est.se_cl).abs());
        out.push(row(
            "Bias-corrected",
            Some(est.tau_bc),
            est.se_cl,
            pv_bc,
            ci_bc,
        ));
        out.push(row("Robust", Some(est.tau_bc), est.se_rb, d.pvs.1, d.cis.1));
    } else {
        out.push(row("Robust", None, est.se_rb, d.pvs.1, d.cis.1));
    }
    out.push("-".repeat(78));
    if !s.kept_covs.is_empty() {
        let kept: Vec<&str> = s.kept_covs.iter().map(|&j| s.covs[j].as_str()).collect();
        out.push(format!(
            "Covariate-adjusted estimates. Additional covariates included: {}",
            kept.join(" ")
        ));
    }
    out
}

/// `rdbwselect depvar runvar [if] [in] [, options]`.
pub fn exec_rdbwselect(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (setup, _opts) = parse_setup(session, rest, BW_OPTIONS, true)?;
    if setup.data.n() < SMALL_SAMPLE {
        return Err(SessionError::runtime(
            2001,
            "not enough observations to perform bandwidth calculations",
        ));
    }
    let with_t = setup.fuzzy.is_some();
    let (left, right) = setup.data.sides(setup.c, with_t, &setup.kept_covs, true);
    let (mass_adjust, ml, mr) = mass_points(&setup, &left, &right);
    warn_mass_points(session, ml, mr);
    let n = setup.data.n() as f64;
    let needs = if setup.all {
        Needs {
            two: true,
            sum: true,
            rd: true,
        }
    } else {
        setup.bwselect.needs()
    };
    let sel = run_selection(&setup, needs, mass_adjust)?;
    let methods: Vec<BwMethod> = if setup.all {
        BwMethod::ALL.to_vec()
    } else {
        vec![setup.bwselect]
    };
    let results: Vec<BwResult> = methods
        .iter()
        .map(|&m| {
            let (h, b) = method_bandwidths(&sel, m, cer_size(&setup), setup.p);
            (m, h, b)
        })
        .collect();

    session.clear_estimation();
    {
        let e = session.e_returns_mut();
        e.clear();
        let mut put = |k: &str, v: f64| e.set_scalar(k, scalar(v));
        put("N", n);
        put("N_l", left.n() as f64);
        put("N_r", right.n() as f64);
        put("c", setup.c);
        put("p", setup.p as f64);
        put("q", setup.q as f64);
        if let Some(g) = n_clusters(&setup) {
            put("n_clust", g);
        }
        if setup.all {
            // `: e(scalars)` order of Stata 19.5 for `all`.
            let get = |m: BwMethod| {
                results
                    .iter()
                    .find(|r| r.0 == m)
                    .copied()
                    .unwrap_or((m, (0.0, 0.0), (0.0, 0.0)))
            };
            let (_, h, b) = get(BwMethod::Mserd);
            put("h_mserd", h.0);
            put("b_mserd", b.0);
            let (_, h, b) = get(BwMethod::Msesum);
            put("h_msesum", h.0);
            put("b_msesum", b.0);
            let (_, h, b) = get(BwMethod::Msetwo);
            put("h_msetwo_l", h.0);
            put("h_msetwo_r", h.1);
            put("b_msetwo_l", b.0);
            put("b_msetwo_r", b.1);
            let (_, h, b) = get(BwMethod::Msecomb1);
            put("h_msecomb1", h.0);
            put("b_msecomb1", b.0);
            let (_, h, b) = get(BwMethod::Msecomb2);
            put("h_msecomb2_l", h.0);
            put("h_msecomb2_r", h.1);
            put("b_msecomb2_l", b.0);
            put("b_msecomb2_r", b.1);
            let (_, h, b) = get(BwMethod::Cercomb2);
            put("b_cercomb2_r", b.1);
            put("b_cercomb2_l", b.0);
            put("h_cercomb2_r", h.1);
            put("h_cercomb2_l", h.0);
            let (_, h, b) = get(BwMethod::Cercomb1);
            put("b_cercomb1", b.0);
            put("h_cercomb1", h.0);
            let (_, h, b) = get(BwMethod::Certwo);
            put("b_certwo_r", b.1);
            put("b_certwo_l", b.0);
            put("h_certwo_r", h.1);
            put("h_certwo_l", h.0);
            let (_, h, b) = get(BwMethod::Cersum);
            put("b_cersum", b.0);
            put("h_cersum", h.0);
            let (_, h, b) = get(BwMethod::Cerrd);
            put("b_cerrd", b.0);
            put("h_cerrd", h.0);
        } else {
            let (m, h, b) = results[0];
            let name = m.name();
            if m.two_sided() {
                put(&format!("h_{name}_l"), h.0);
                put(&format!("h_{name}_r"), h.1);
                put(&format!("b_{name}_l"), b.0);
                put(&format!("b_{name}_r"), b.1);
            } else {
                put(&format!("h_{name}"), h.0);
                put(&format!("b_{name}"), b.0);
            }
        }
        // `e(mat_h)`/`e(mat_b)`: the last reported selector's (left, right) pair.
        let (_, h, b) = *results.last().expect("at least one selector");
        let cols = numbered("c", 2);
        e.set_matrix("mat_h", matrix(numbered("r", 1), cols.clone(), &[h.0, h.1]));
        e.set_matrix("mat_b", matrix(numbered("r", 1), cols, &[b.0, b.1]));

        let mut title = format!(
            "RD bandwidth selection ({})",
            if with_t { "fuzzy" } else { "sharp" }
        );
        if !setup.covs.is_empty() {
            title.push_str(", covariate-adjusted");
        }
        e.set_macro("precision", "double");
        e.set_macro("cmd", "rdbwselect");
        e.set_macro("cmdline", format!("rdbwselect {}", rest.trim()));
        e.set_macro("title", title);
        e.set_macro("depvar", setup.y.clone());
        e.set_macro("runningvar", setup.x.clone());
        if let Some(cl) = &setup.cluster {
            e.set_macro("clustvar", cl.clone());
        }
        if !setup.covs.is_empty() {
            e.set_macro("covs", setup.covs.join(" "));
        }
        e.set_macro("vce_type", setup.vce.type_label());
        e.set_macro("vce_select", setup.vce.type_label().to_ascii_lowercase());
        if !setup.all && setup.bwselect_given {
            e.set_macro("bwselect", setup.bwselect.name());
        }
        e.set_macro("kernel", setup.kernel.label());
    }
    session.set_last_rc(0);

    if session.output_enabled() {
        let mut lines = vec![
            String::new(),
            "Bandwidth estimators for local polynomial regression".to_string(),
            String::new(),
            format!(
                "     Cutoff c = {:<6} | Left of c  Right of c      Number of obs  = {:>10}",
                format_macro_number(setup.c),
                setup.data.n()
            ),
            format!(
                "{}+{}      Kernel         = {:>10}",
                "-".repeat(20),
                "-".repeat(22),
                setup.kernel.label()
            ),
            format!(
                "{:>19} | {:>10} {:>10}      VCE method     = {:>10}",
                "Number of obs",
                left.n(),
                right.n(),
                setup.vce.type_label()
            ),
            format!("{:>19} | {:>10} {:>10}", "Order est. (p)", setup.p, setup.p),
            format!("{:>19} | {:>10} {:>10}", "Order bias (q)", setup.q, setup.q),
            String::new(),
            format!("Outcome: {}. Running variable: {}.", setup.y, setup.x),
            "-".repeat(64),
            format!(
                "{:>15} | {:>11} {:>11} {:>11} {:>11}",
                "", "BW est. (h)", "", "BW bias (b)", ""
            ),
            format!(
                "{:>15} | {:>11} {:>11} {:>11} {:>11}",
                "Method", "Left of c", "Right of c", "Left of c", "Right of c"
            ),
            format!("{}+{}", "-".repeat(16), "-".repeat(47)),
        ];
        for (m, h, b) in &results {
            let mut line = String::new();
            let _ = write!(
                line,
                "{:>15} | {:>11.3} {:>11.3} {:>11.3} {:>11.3}",
                m.name(),
                h.0,
                h.1,
                b.0,
                b.1
            );
            lines.push(line);
        }
        lines.push("-".repeat(64));
        for line in lines {
            session.write_output_line(&line);
        }
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------
// rdplot
// ------------------------------------------------------------------------------------------

const RDPLOT_OPTIONS: &[&str] = &[
    "c",
    "p",
    "nbins",
    "binselect",
    "scale",
    "kernel",
    "weights",
    "h",
    "covs",
    "covs_eval",
    "covs_drop",
    "support",
    "masspoints",
    "ci",
    "shade",
    "genvars",
    "hide",
    "graph_options",
    "nochecks",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BinSelect {
    Es,
    Espr,
    Esmv,
    Esmvpr,
    Qs,
    Qspr,
    Qsmv,
    Qsmvpr,
}

impl BinSelect {
    fn parse(raw: &str) -> Result<Self, SessionError> {
        Ok(match raw.trim().to_ascii_lowercase().as_str() {
            "" | "esmv" => Self::Esmv,
            "es" => Self::Es,
            "espr" => Self::Espr,
            "esmvpr" => Self::Esmvpr,
            "qs" => Self::Qs,
            "qspr" => Self::Qspr,
            "qsmv" => Self::Qsmv,
            "qsmvpr" => Self::Qsmvpr,
            other => {
                return Err(SessionError::runtime(
                    3499,
                    format!("binselect incorrectly specified: {other}"),
                ));
            }
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Es => "es",
            Self::Espr => "espr",
            Self::Esmv => "esmv",
            Self::Esmvpr => "esmvpr",
            Self::Qs => "qs",
            Self::Qspr => "qspr",
            Self::Qsmv => "qsmv",
            Self::Qsmvpr => "qsmvpr",
        }
    }

    fn quantile_spaced(self) -> bool {
        matches!(self, Self::Qs | Self::Qspr | Self::Qsmv | Self::Qsmvpr)
    }

    fn description(self) -> &'static str {
        match self {
            Self::Es => "evenly spaced number of bins using spacings estimators",
            Self::Espr => "evenly spaced number of bins using polynomial regression",
            Self::Esmv => {
                "evenly spaced mimicking variance number of bins using spacings estimators"
            }
            Self::Esmvpr => {
                "evenly spaced mimicking variance number of bins using polynomial regression"
            }
            Self::Qs => "quantile spaced number of bins using spacings estimators",
            Self::Qspr => "quantile spaced number of bins using polynomial regression",
            Self::Qsmv => {
                "quantile spaced mimicking variance number of bins using spacings estimators"
            }
            Self::Qsmvpr => {
                "quantile spaced mimicking variance number of bins using polynomial regression"
            }
        }
    }
}

/// OLS of each `ys` column on raw `x^0..x^k`.
fn ols_poly_raw(x: &[f64], ys: &[&[f64]], k: usize) -> Option<Vec<Vec<f64>>> {
    let r = poly(x, 0.0, k);
    let ones = vec![1.0; x.len()];
    let inv = sym_inverse(&cross_w(&r, &ones, &r))?;
    Some(
        ys.iter()
            .map(|y| {
                let ym = Mat::from_cols(&[y.to_vec()]);
                let b = inv.mul(&cross_w(&r, &ones, &ym));
                (0..b.r).map(|i| b.at(i, 0)).collect()
            })
            .collect(),
    )
}

fn polyval(g: &[f64], x: f64) -> f64 {
    g.iter().rev().fold(0.0, |acc, &b| acc * x + b)
}

fn dpolyval(g: &[f64], x: f64) -> f64 {
    let mut out = 0.0;
    let mut pw = 1.0;
    for (j, gj) in g.iter().enumerate().skip(1) {
        out += j as f64 * gj * pw;
        pw *= x;
    }
    out
}

fn var_s(y: &[f64]) -> f64 {
    let n = y.len() as f64;
    let m = y.iter().sum::<f64>() / n;
    y.iter().map(|v| (v - m).powi(2)).sum::<f64>() / (n - 1.0)
}

/// Spacings/regression ingredients of the CCT (2015) bin selectors for one side.
struct BinSide {
    var_y: f64,
    b_es: f64,
    b_qs: f64,
    v_es_hat: f64,
    v_es_chk: f64,
    v_qs_hat: f64,
    v_qs_chk: f64,
}

fn bin_side(x: &[f64], y: &[f64], range: f64, n_total: f64) -> BinSide {
    let n = x.len() as f64;
    let y2: Vec<f64> = y.iter().map(|v| v * v).collect();
    let (g1, g2) = match ols_poly_raw(x, &[y, &y2], 4) {
        Some(g) => (g[0].clone(), g[1].clone()),
        None => (vec![f64::NAN; 5], vec![f64::NAN; 5]),
    };
    let vy = var_s(y);
    let sigma2 = |xv: f64| {
        let s = polyval(&g2, xv) - polyval(&g1, xv).powi(2);
        if s < 0.0 { vy } else { s }
    };
    let (mut sum_dx_dy2, mut sum_dx_s2, mut sum_dx2_mu, mut sum_dy2) = (0.0, 0.0, 0.0, 0.0);
    for i in 1..x.len() {
        let dx = x[i] - x[i - 1];
        let dy = y[i] - y[i - 1];
        let xb = 0.5 * (x[i] + x[i - 1]);
        sum_dx_dy2 += dx * dy * dy;
        sum_dx_s2 += dx * sigma2(xb);
        sum_dx2_mu += dx * dx * dpolyval(&g1, xb).powi(2);
        sum_dy2 += dy * dy;
    }
    let sum_mu2: f64 = x.iter().map(|&v| dpolyval(&g1, v).powi(2)).sum();
    let sum_s2: f64 = x.iter().map(|&v| sigma2(v)).sum();
    BinSide {
        var_y: vy,
        b_es: (range * range / (12.0 * n_total)) * sum_mu2,
        b_qs: (n * n / (24.0 * n_total)) * sum_dx2_mu,
        v_es_hat: (0.5 / range) * sum_dx_dy2,
        v_es_chk: (1.0 / range) * sum_dx_s2,
        v_qs_hat: (1.0 / (2.0 * n)) * sum_dy2,
        v_qs_chk: (1.0 / n) * sum_s2,
    }
}

/// Unrounded optimal number of bins of one side.
fn j_star(s: &BinSide, method: BinSelect, n_total: f64) -> f64 {
    let dw = |b: f64, v: f64| (((2.0 * b) / v) * n_total).powf(1.0 / 3.0);
    let mv = |v: f64| (s.var_y / v) * (n_total / n_total.ln().powi(2));
    match method {
        BinSelect::Es => dw(s.b_es, s.v_es_hat),
        BinSelect::Espr => dw(s.b_es, s.v_es_chk),
        BinSelect::Qs => dw(s.b_qs, s.v_qs_hat),
        BinSelect::Qspr => dw(s.b_qs, s.v_qs_chk),
        BinSelect::Esmv => mv(s.v_es_hat),
        BinSelect::Esmvpr => mv(s.v_es_chk),
        BinSelect::Qsmv => mv(s.v_qs_hat),
        BinSelect::Qsmvpr => mv(s.v_qs_chk),
    }
}

fn round_bins(j: f64) -> usize {
    if j.is_finite() && j >= 1.0 {
        j.ceil() as usize
    } else {
        1
    }
}

/// Ascending bin edges of one side (`j + 1` values).
fn bin_edges(xs: &[f64], j: usize, lo: f64, hi: f64, quantile: bool) -> Vec<f64> {
    let mut edges = Vec::with_capacity(j + 1);
    edges.push(lo);
    if quantile {
        for k in 1..j {
            let q = quantile_type2(xs, k as f64 / j as f64);
            edges.push(f64::from(q as f32));
        }
    } else {
        let w = (hi - lo) / j as f64;
        for k in 1..j {
            edges.push(lo + k as f64 * w);
        }
    }
    edges.push(hi);
    edges
}

/// Evenly spaced left edges are anchored at the cutoff: `c - (J - k) w`.
fn even_left_edges(c: f64, lo: f64, j: usize) -> Vec<f64> {
    let w = (c - lo) / j as f64;
    let mut edges: Vec<f64> = (0..j).map(|k| c - (j - k) as f64 * w).collect();
    edges.push(c);
    edges
}

fn even_right_edges(c: f64, hi: f64, j: usize) -> Vec<f64> {
    let w = (hi - c) / j as f64;
    let mut edges = vec![c];
    edges.extend((1..=j).map(|k| c + k as f64 * w));
    edges
}

/// Zero-based bin of `x` (bins closed on the left; the top bin also holds its upper edge).
fn bin_index(edges: &[f64], x: f64) -> usize {
    let j = edges.len() - 1;
    edges[1..j].iter().filter(|&&e| e <= x).count()
}

/// Weighted polynomial fit of one side: `(beta (o+1) x m, gamma-parts)`.
struct PolyFit {
    beta: Mat,
    parts: Option<GammaParts>,
}

fn poly_fit(
    side: &Side,
    c: f64,
    p: usize,
    h: f64,
    kernel: Kernel,
    lay: Layout,
) -> Result<PolyFit, SessionError> {
    let w_all = side.weights(c, h, kernel);
    let (ind, win) = weighted_window(side, &w_all);
    if win.n() <= p {
        return Err(insufficient());
    }
    let w: Vec<f64> = ind.iter().map(|&i| w_all[i]).collect();
    let r = poly(&win.x, c, p);
    let inv_g = sym_inverse(&cross_w(&r, &w, &r)).ok_or_else(insufficient)?;
    let dm = win.dmat();
    let beta = inv_g.mul(&cross_w(&r, &w, &dm));
    let parts = (lay.nz > 0).then(|| gamma_parts(&r, &w, &dm, &inv_g, lay));
    Ok(PolyFit { beta, parts })
}

struct BinStats {
    n: usize,
    lo: f64,
    hi: f64,
    mean_x: f64,
    mean_y: f64,
    se_y: f64,
    ci: (f64, f64),
}

/// `rdplot depvar runvar [if] [in] [, options]`.
pub fn exec_rdplot(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (main, opts_raw) = split_options(rest);
    let opts = collect_options(opts_raw, RDPLOT_OPTIONS)?;
    let (var_part, if_expr, in_range) = extract_if_in(main)?;
    if var_part.split_whitespace().next().is_none() {
        return Err(SessionError::runtime(100, "varlist required"));
    }
    let vars = resolve_varlist(session.dataset(), var_part.trim(), false)?;
    if vars.len() < 2 {
        return Err(SessionError::runtime(100, "too few variables specified"));
    }
    let (y, x) = (vars[0].clone(), vars[1].clone());
    if !is_numeric(session, &y) {
        return Err(SessionError::runtime(2001, format!("{y} must be numeric")));
    }
    if !is_numeric(session, &x) {
        return Err(SessionError::runtime(125, format!("{x} must be numeric")));
    }
    let c = opt_real(&opts, "c")?.unwrap_or(0.0);
    let p = match opt_integer(&opts, "p")? {
        None => 4,
        Some(v) if v < 0 => return Err(SessionError::runtime(411, "p() must be non-negative")),
        Some(v) => v as usize,
    };
    let nbins = match opt_reals(&opts, "nbins")? {
        None => None,
        Some(v) => {
            if v.iter().any(|&b| b.is_nan() || b < 0.0) {
                return Err(SessionError::runtime(411, "nbins() must be non-negative"));
            }
            match v.as_slice() {
                [] => None,
                [a] if *a > 0.0 => Some((a.round(), a.round())),
                [a, b] if *a > 0.0 && *b > 0.0 => Some((a.round(), b.round())),
                [_] | [_, _] => None,
                _ => {
                    return Err(SessionError::runtime(
                        125,
                        "nbins() takes at most two values",
                    ));
                }
            }
        }
    };
    let binselect = BinSelect::parse(opt_str(&opts, "binselect").unwrap_or(""))?;
    let scale = match opt_reals(&opts, "scale")? {
        None => (1.0, 1.0),
        Some(v) => match v.as_slice() {
            [] => (1.0, 1.0),
            [a] => (*a, *a),
            [a, b] => (*a, *b),
            _ => {
                return Err(SessionError::runtime(
                    125,
                    "scale() takes at most two values",
                ));
            }
        },
    };
    if [scale.0, scale.1].iter().any(|s| s.is_nan() || *s <= 0.0) {
        return Err(SessionError::runtime(111, "scale() must be positive"));
    }
    let kernel = Kernel::parse_lenient(opt_str(&opts, "kernel").unwrap_or(""));
    let covs_eval_zero = opt_str(&opts, "covs_eval").is_some_and(|s| s.trim() == "0");
    let covs_drop = on_off(&opts, "covs_drop", true)?;
    let ci_level = opt_real(&opts, "ci")?;
    let shade = opts.contains_key("shade");
    let hide = opts.contains_key("hide");
    let genvars = opts.contains_key("genvars");
    let support = match opt_reals(&opts, "support")? {
        Some(v) if v.len() == 2 => Some((v[0], v[1])),
        _ => None,
    };
    let h_given = two_values(&opts, "h")?;
    let covs: Vec<String> = match opt_str(&opts, "covs") {
        Some(s) if !s.trim().is_empty() => resolve_varlist(session.dataset(), s, false)?,
        _ => Vec::new(),
    };
    let weights = opt_str(&opts, "weights")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    for name in covs.iter().chain(weights.iter()) {
        variable_exists(session, name)?;
    }
    const GENVARS: [&str; 11] = [
        "rdplot_id",
        "rdplot_N",
        "rdplot_min_bin",
        "rdplot_max_bin",
        "rdplot_mean_bin",
        "rdplot_mean_x",
        "rdplot_mean_y",
        "rdplot_se_y",
        "rdplot_ci_l",
        "rdplot_ci_r",
        "rdplot_hat_y",
    ];
    if genvars {
        for name in GENVARS {
            if session.dataset().variable(name).is_some() {
                return Err(SessionError::runtime(
                    110,
                    format!("variable {name} already defined"),
                ));
            }
        }
    }

    let data = load_data(
        session,
        &VarRoles {
            y: &y,
            x: &x,
            t: None,
            covs: &covs,
            weights: weights.as_deref(),
            cluster: None,
        },
        if_expr,
        in_range,
    )?;
    let n = data.n();
    let n_l = data.x.iter().filter(|&&v| v < c).count();
    if n_l == 0 || n_l == n {
        return Err(SessionError::runtime(
            125,
            "c() should be set within the range of the running variable",
        ));
    }
    // Black-box: `rdplot` keeps the varlist order of the covariates (`e(coef_covs)` rows).
    let kept_covs = if covs_drop {
        noncollinear_covs(&data.z, n, &(0..covs.len()).collect::<Vec<_>>())
    } else {
        (0..covs.len()).collect()
    };
    let nz = kept_covs.len();
    let (left, right) = data.sides(c, false, &kept_covs, true);
    let nf = n as f64;

    let mut x_min = data.x[0];
    let mut x_max = data.x[n - 1];
    if let Some((lo, hi)) = support {
        x_min = x_min.min(lo);
        x_max = x_max.max(hi);
    }
    let range_l = c - x_min;
    let range_r = x_max - c;
    let (h_l, h_r) = h_given.unwrap_or((range_l, range_r));

    // Global polynomial fit.
    let lay = Layout { fuzzy: false, nz };
    let fit_l = poly_fit(&left, c, p, h_l, kernel, lay)?;
    let fit_r = poly_fit(&right, c, p, h_r, kernel, lay)?;
    let gamma = match (&fit_l.parts, &fit_r.parts) {
        (Some(gl), Some(gr)) => Some(gl.pooled(gr).solve()?),
        _ => None,
    };
    let s = s_sharp(gamma.as_ref(), lay);
    let coef = |fit: &PolyFit| -> Vec<f64> {
        (0..=p)
            .map(|r| (0..lay.m()).map(|j| s[j] * fit.beta.at(r, j)).sum())
            .collect()
    };
    let coef_l = coef(&fit_l);
    let coef_r = coef(&fit_r);
    let gamma_y: Vec<f64> = gamma
        .as_ref()
        .map(|g| (0..nz).map(|j| g.at(j, 0)).collect())
        .unwrap_or_default();
    // `|x - c| <= h`: exact at the support endpoints, where `c - h_l == x_min` may round off.
    let n_h_l = left.x.iter().filter(|&&v| (v - c).abs() <= h_l).count();
    let n_h_r = right.x.iter().filter(|&&v| (v - c).abs() <= h_r).count();

    // Number of bins.
    let (j_l, j_r) = nbins.unwrap_or_else(|| {
        let yl = &left.d[0];
        let yr = &right.d[0];
        let sl = bin_side(&left.x, yl, range_l, nf);
        let sr = bin_side(&right.x, yr, range_r, nf);
        (
            round_bins(j_star(&sl, binselect, nf)) as f64,
            round_bins(j_star(&sr, binselect, nf)) as f64,
        )
    });
    let j_l = (j_l * scale.0).round() as usize;
    let j_r = (j_r * scale.1).round() as usize;
    if j_l == 0 || j_r == 0 {
        return Err(SessionError::runtime(
            111,
            "nbins() and scale() leave no bins on one side of the cutoff",
        ));
    }

    // Bins.
    let lo = x_min - BIN_NUDGE;
    let hi = x_max + BIN_NUDGE;
    let (edges_l, edges_r) = if binselect.quantile_spaced() {
        (
            bin_edges(&left.x, j_l, lo, c, true),
            bin_edges(&right.x, j_r, c, hi, true),
        )
    } else {
        (even_left_edges(c, lo, j_l), even_right_edges(c, hi, j_r))
    };
    // Bin of each sorted observation, as (side-signed id, zero-based index).
    let ids: Vec<i64> = data
        .x
        .iter()
        .map(|&v| {
            if v < c {
                -((j_l - bin_index(&edges_l, v)) as i64)
            } else {
                bin_index(&edges_r, v) as i64 + 1
            }
        })
        .collect();
    let y_adj: Option<Vec<f64>> = (nz > 0 && !covs_eval_zero).then(|| {
        bin_fe_fitted(
            &ids,
            &data.y,
            &kept_covs
                .iter()
                .map(|&j| data.z[j].clone())
                .collect::<Vec<_>>(),
        )
    });
    let ystat = y_adj.as_ref().unwrap_or(&data.y);
    let mut groups: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (i, &id) in ids.iter().enumerate() {
        groups.entry(id).or_default().push(i);
    }
    let tcrit = |df: f64| -> f64 {
        let Some(level) = ci_level else {
            return f64::NAN;
        };
        let prob = (1.0 + level / 100.0) / 2.0;
        if df < 1.0 {
            return f64::NAN;
        }
        super::postest::invttail(df, 1.0 - prob)
    };
    let mut stats: BTreeMap<i64, BinStats> = BTreeMap::new();
    for (&id, members) in &groups {
        let k = members.len();
        let kf = k as f64;
        let mean_x = members.iter().map(|&i| data.x[i]).sum::<f64>() / kf;
        let mean_y = members.iter().map(|&i| ystat[i]).sum::<f64>() / kf;
        let se_y = if k > 1 {
            let ss = members
                .iter()
                .map(|&i| (ystat[i] - mean_y).powi(2))
                .sum::<f64>();
            (ss / (kf - 1.0)).sqrt() / kf.sqrt()
        } else {
            f64::NAN
        };
        let (blo, bhi) = if id < 0 {
            let idx = (j_l as i64 + id) as usize;
            (edges_l[idx], edges_l[idx + 1])
        } else {
            let idx = (id - 1) as usize;
            (edges_r[idx], edges_r[idx + 1])
        };
        // Without `ci()` the interval collapses to the mean (`t = 0`), still missing for a
        // single-observation bin.
        let t = if ci_level.is_some() {
            tcrit(kf - 1.0)
        } else {
            0.0
        };
        let ci = (mean_y - t * se_y, mean_y + t * se_y);
        stats.insert(
            id,
            BinStats {
                n: k,
                lo: blo,
                hi: bhi,
                mean_x,
                mean_y,
                se_y,
                ci,
            },
        );
    }
    let hat = |v: f64| -> f64 {
        let co = if v < c { &coef_l } else { &coef_r };
        let d = v - c;
        let mut acc = 0.0;
        let mut pw = 1.0;
        for b in co {
            acc += b * pw;
            pw *= d;
        }
        acc
    };

    // Generated variables (dataset order).
    if genvars {
        let n_obs = session.dataset().n_obs();
        let mut cols: Vec<Vec<f64>> = vec![vec![f64::NAN; n_obs]; GENVARS.len()];
        for (i, &row) in data.rows.iter().enumerate() {
            let st = &stats[&ids[i]];
            let vals = [
                ids[i] as f64,
                st.n as f64,
                st.lo,
                st.hi,
                0.5 * (st.lo + st.hi),
                st.mean_x,
                st.mean_y,
                st.se_y,
                st.ci.0,
                st.ci.1,
                hat(data.x[i]),
            ];
            for (col, v) in cols.iter_mut().zip(vals) {
                col[row] = v;
            }
        }
        for (name, col) in GENVARS.iter().zip(cols) {
            let data_col =
                ColumnData::Double(col.into_iter().map(PackedDouble::from_f64_lossy).collect());
            session
                .dataset_mut()
                .add_variable(StataVariable::new(*name, data_col))?;
        }
    }

    // e() results.
    session.clear_estimation();
    {
        let e = session.e_returns_mut();
        e.clear();
        let mut put = |k: &str, v: f64| e.set_scalar(k, scalar(v));
        put("N", nf);
        put("N_l", left.n() as f64);
        put("N_r", right.n() as f64);
        put("N_h_l", n_h_l as f64);
        put("N_h_r", n_h_r as f64);
        put("c", c);
        put("p", p as f64);
        put("J_star_l", j_l as f64);
        put("J_star_r", j_r as f64);
        if nz > 0 {
            e.set_matrix("coef_covs", column_vector(&gamma_y));
        }
        e.set_matrix("coef_r", column_vector(&coef_r));
        e.set_matrix("coef_l", column_vector(&coef_l));
        e.set_macro("eq_r", rdplot_equation("coef_r", p));
        e.set_macro("eq_l", rdplot_equation("coef_l", p));
        e.set_macro("precision", "double");
        e.set_macro("cmd", "rdplot");
        e.set_macro("title", "RD plot");
        e.set_macro("cmdline", format!("rdplot {}", rest.trim()));
        e.set_macro("runningvar", x.clone());
        e.set_macro("depvar", y.clone());
        e.set_macro("binselect", binselect.name());
    }
    session.set_last_rc(0);

    if session.output_enabled() {
        let lines = [
            String::new(),
            format!("RD Plot with {}", binselect.description()),
            String::new(),
            format!(
                "     Cutoff c = {:<6} | Left of c  Right of c      Number of obs  = {:>10}",
                format_macro_number(c),
                n
            ),
            format!(
                "{}+{}      Kernel         = {:>10}",
                "-".repeat(20),
                "-".repeat(22),
                kernel.label()
            ),
            format!(
                "{:>19} | {:>10} {:>10}",
                "Number of obs",
                left.n(),
                right.n()
            ),
            format!("{:>19} | {:>10} {:>10}", "Eff. Number of obs", n_h_l, n_h_r),
            format!("{:>19} | {:>10} {:>10}", "Order poly. fit (p)", p, p),
            format!("{:>19} | {:>10.3} {:>10.3}", "BW poly. fit (h)", h_l, h_r),
            format!("{:>19} | {:>10} {:>10}", "Number of bins", j_l, j_r),
            format!(
                "{:>19} | {:>10.3} {:>10.3}",
                "Bin length",
                (c - x_min) / j_l as f64,
                (x_max - c) / j_r as f64
            ),
        ];
        for line in lines {
            session.write_output_line(&line);
        }
    }

    if !hide {
        let spec = rdplot_spec(&RdplotGraph {
            y: &y,
            x: &x,
            c,
            p,
            x_min,
            x_max,
            stats: &stats,
            coef_l: &coef_l,
            coef_r: &coef_r,
            ci_level,
            shade,
            graph_options: opt_str(&opts, "graph_options"),
            binselect,
            j: (j_l, j_r),
            command: format!("rdplot {}", rest.trim()),
        });
        record_rdplot(session, spec)?;
    }
    Ok(())
}

/// `e(eq_l)`/`e(eq_r)` exactly as posted (the cutoff placeholder is empty in Stata 19.5).
fn rdplot_equation(name: &str, p: usize) -> String {
    let mut eq = " ".repeat(2 * p);
    let _ = write!(eq, "y = {name}[1, 1]*(x-)^0 ");
    for j in 1..=p {
        let _ = write!(eq, "  + {name}[{j}+1, 1]*(x-)^{j}");
    }
    eq
}

/// Single-precision fitted values `alpha_bin + z'gamma` of the pooled bin fixed-effects
/// regression of `y` on the covariates.
fn bin_fe_fitted(ids: &[i64], y: &[f64], z: &[Vec<f64>]) -> Vec<f64> {
    let n = y.len();
    let k = z.len();
    let mut groups: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
    for (i, &id) in ids.iter().enumerate() {
        groups.entry(id).or_default().push(i);
    }
    let mut yd = vec![0.0; n];
    let mut zd = vec![vec![0.0; n]; k];
    let mut means: BTreeMap<i64, (f64, Vec<f64>)> = BTreeMap::new();
    for (&id, members) in &groups {
        let m = members.len() as f64;
        let my = members.iter().map(|&i| y[i]).sum::<f64>() / m;
        let mz: Vec<f64> = (0..k)
            .map(|j| members.iter().map(|&i| z[j][i]).sum::<f64>() / m)
            .collect();
        for &i in members {
            yd[i] = y[i] - my;
            for j in 0..k {
                zd[j][i] = z[j][i] - mz[j];
            }
        }
        means.insert(id, (my, mz));
    }
    let zm = Mat::from_cols(&zd);
    let ones = vec![1.0; n];
    let gamma: Vec<f64> = match sym_inverse(&cross_w(&zm, &ones, &zm)) {
        Some(inv) => {
            let g = inv.mul(&cross_w(&zm, &ones, &Mat::from_cols(&[yd])));
            (0..k).map(|j| g.at(j, 0)).collect()
        }
        None => vec![0.0; k],
    };
    (0..n)
        .map(|i| {
            let (my, mz) = &means[&ids[i]];
            let alpha = my - (0..k).map(|j| mz[j] * gamma[j]).sum::<f64>();
            let fitted = alpha + (0..k).map(|j| z[j][i] * gamma[j]).sum::<f64>();
            f64::from(fitted as f32)
        })
        .collect()
}

struct RdplotGraph<'a> {
    y: &'a str,
    x: &'a str,
    c: f64,
    p: usize,
    x_min: f64,
    x_max: f64,
    stats: &'a BTreeMap<i64, BinStats>,
    coef_l: &'a [f64],
    coef_r: &'a [f64],
    ci_level: Option<f64>,
    shade: bool,
    graph_options: Option<&'a str>,
    binselect: BinSelect,
    j: (usize, usize),
    command: String,
}

/// Points of the fitted polynomial on an even grid of each side.
fn fit_grid(coef: &[f64], c: f64, from: f64, to: f64) -> Vec<(f64, f64)> {
    const GRID: usize = 500;
    (0..GRID)
        .map(|k| {
            let v = from + (to - from) * k as f64 / (GRID - 1) as f64;
            let d = v - c;
            let mut acc = 0.0;
            let mut pw = 1.0;
            for b in coef {
                acc += b * pw;
                pw *= d;
            }
            (v, acc)
        })
        .filter(|(a, b)| a.is_finite() && b.is_finite())
        .collect()
}

fn rdplot_spec(g: &RdplotGraph<'_>) -> PlotSpec {
    let mut spec = PlotSpec::new("", PlotKind::Twoway);
    spec.command = Some(g.command.clone());
    spec.title = Some("Regression function fit".to_string());
    spec.x_title = Some(g.x.to_string());
    spec.y_title = Some(g.y.to_string());
    spec.x_lines = vec![g.c];
    let points: Vec<(f64, f64)> = g
        .stats
        .values()
        .map(|s| (0.5 * (s.lo + s.hi), s.mean_y))
        .filter(|(a, b)| a.is_finite() && b.is_finite())
        .collect();
    if let Some(level) = g.ci_level {
        let intervals: Vec<(f64, f64, f64)> = g
            .stats
            .values()
            .map(|s| (0.5 * (s.lo + s.hi), s.ci.0, s.ci.1))
            .filter(|(a, b, c)| a.is_finite() && b.is_finite() && c.is_finite())
            .collect();
        let style = if g.shade {
            LayerStyle {
                fill_opacity: Some(0.3),
                ..LayerStyle::default()
            }
        } else {
            LayerStyle::default()
        };
        spec.layers.push(PlotLayer::Rcap {
            label: Some(format!("{}% CI", format_macro_number(level))),
            intervals,
            panel: None,
            style,
            palette_slot: Some(0),
        });
    }
    spec.layers.push(PlotLayer::Scatter {
        label: Some("Sample average within bin".to_string()),
        points,
        panel: None,
        style: LayerStyle::default(),
        palette_slot: Some(0),
    });
    let label = format!("Polynomial fit of order {}", g.p);
    spec.layers.push(PlotLayer::Line {
        label: Some(label.clone()),
        points: fit_grid(
            g.coef_l,
            g.c,
            g.x_min,
            g.c - 1e-12 * (g.c - g.x_min).abs().max(1.0),
        ),
        panel: None,
        style: LayerStyle::default(),
        palette_slot: Some(1),
    });
    spec.layers.push(PlotLayer::Line {
        label: Some(label),
        points: fit_grid(g.coef_r, g.c, g.c, g.x_max),
        panel: None,
        style: LayerStyle::default(),
        palette_slot: Some(1),
    });
    spec.legend.show = false;
    let meta = &mut spec.metadata;
    meta.insert("command".into(), serde_json::json!("rdplot"));
    meta.insert("binselect".into(), serde_json::json!(g.binselect.name()));
    meta.insert("cutoff".into(), serde_json::json!(g.c));
    meta.insert("J_star_l".into(), serde_json::json!(g.j.0));
    meta.insert("J_star_r".into(), serde_json::json!(g.j.1));
    meta.insert("p".into(), serde_json::json!(g.p));
    if let Some(level) = g.ci_level {
        meta.insert("ci_level".into(), serde_json::json!(level));
        meta.insert(
            "ci_style".into(),
            serde_json::json!(if g.shade { "shade" } else { "rcap" }),
        );
    }
    if let Some(go) = g.graph_options.filter(|s| !s.trim().is_empty()) {
        meta.insert("graph_options".into(), serde_json::json!(go.trim()));
    }
    spec
}

fn record_rdplot(session: &mut StataSession, mut spec: PlotSpec) -> Result<(), SessionError> {
    spec.name = Some("Graph".to_string());
    spec.id = session.next_plot_id();
    crate::commands::graphics::finalize_plot(&mut spec);
    spec.validate()
        .map_err(|err| SessionError::runtime(459, format!("invalid plot: {err}")))?;
    session.install_retained_plot(spec, false, true);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equation_macro_matches_stata_layout() {
        assert_eq!(
            rdplot_equation("coef_l", 1),
            "  y = coef_l[1, 1]*(x-)^0   + coef_l[1+1, 1]*(x-)^1"
        );
        assert_eq!(
            rdplot_equation("coef_r", 2),
            "    y = coef_r[1, 1]*(x-)^0   + coef_r[1+1, 1]*(x-)^1  + coef_r[2+1, 1]*(x-)^2"
        );
    }

    #[test]
    fn ci_text_rounds_like_stata_macro_expansion() {
        assert_eq!(round3_text(0.5699), ".5700000000000001");
        assert_eq!(round3_text(-0.0637), "-.064");
        assert_eq!(round3_text(1.23449), "1.234");
        assert_eq!(round3_text(0.0699), ".07");
    }

    #[test]
    fn quantile_edges_are_single_precision() {
        let xs: Vec<f64> = (1..=10).map(|v| f64::from(v) / 7.0).collect();
        let e = bin_edges(&xs, 2, 0.0, 2.0, true);
        assert_eq!(e[1], f64::from(quantile_type2(&xs, 0.5) as f32));
        assert_eq!(bin_index(&e, e[1]), 1);
    }

    #[test]
    fn rdplot_records_a_plot_spec_unless_hidden() {
        let mut session = StataSession::new(std::env::temp_dir());
        session
            .run_script(
                "set obs 200\n\
                 generate double x = mod(_n * 37, 200) / 100 - 1\n\
                 generate double y = 1 + x + (x >= 0) + mod(_n, 7) / 10\n",
            )
            .unwrap();
        session
            .run_script("quietly rdplot y x, nbins(5 4) ci(90)")
            .unwrap();
        assert_eq!(session.plots().len(), 1);
        let plot = session.latest_plot().unwrap();
        assert_eq!(plot.kind, PlotKind::Twoway);
        assert_eq!(plot.x_lines, vec![0.0]);
        let kinds: Vec<&str> = plot.layers.iter().map(PlotLayer::type_name).collect();
        assert_eq!(kinds, ["rcap", "scatter", "line", "line"]);
        let PlotLayer::Scatter { points, .. } = &plot.layers[1] else {
            panic!("bin means layer");
        };
        assert_eq!(points.len(), 9);
        assert_eq!(plot.metadata["J_star_l"], serde_json::json!(5));
        assert_eq!(plot.metadata["ci_level"], serde_json::json!(90.0));
        assert!(plot.svg.as_deref().is_some_and(|svg| svg.contains("<svg")));

        session
            .run_script("quietly rdplot y x, nbins(5 4) hide")
            .unwrap();
        assert_eq!(session.plots().len(), 1, "hide records no plot");
    }

    #[test]
    fn cer_scaling_uses_sample_size() {
        let sel = Selected {
            h_mserd: 0.3,
            b_mserd: 0.5,
            ..Selected::default()
        };
        let (h, b) = method_bandwidths(&sel, BwMethod::Cerrd, 1000.0, 1);
        assert!((h.0 - 0.3 * 1000f64.powf(-0.05)).abs() < 1e-15);
        assert_eq!(b, (0.5, 0.5));
    }
}
