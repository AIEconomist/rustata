//! `vce(hc2 clustvar [, dfadjust])` and `vce(hc3 clustvar [, dfadjust])` of `regress`.
//!
//! The scores of cluster `g` are `X_g' (I - H_gg)^p e_g` with the leverages `H_gg` of its rows and
//! `p` = -1/2 (HC2) or -1 (HC3), in data scaled by the root of the weights. Checked against
//! Stata 19.5: no factor for the number of clusters, and the generalized inverse where a cluster
//! alone decides a coefficient.
//!
//! `dfadjust` gives every coefficient the degrees of freedom of Bell and McCaffrey (2002),
//! `tr(Q)^2 / tr(Q^2)`, where `Q` is the covariance of its cluster scores under equal and
//! independent errors.

use faer::{Mat, MatRef, Side};

use super::{VceDesign, compute_unit_invariant_wald_f};
use crate::dataset::ColumnData;
use crate::estimation::group_numbers::number_rows;
use crate::estimation::ml_common::wald_invsym;
use crate::session::{CancelToken, SessionError};

/// What `vce(hc2 clustvar)` asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClusterHc {
    pub(crate) var: String,
    pub(crate) hc3: bool,
    pub(crate) dfadjust: bool,
    /// The option `hc2` or `hc3` stands beside `vce(hc2 clustvar)`.
    pub(crate) is_repeated: bool,
}

pub(super) struct ClusterHcFit {
    pub(super) v: Mat<f64>,
    pub(super) n_clust: usize,
    /// `e(adj_df)` of the kept coefficients. Empty without `dfadjust`.
    pub(super) adj_df: Vec<f64>,
}

/// A direction of a cluster with this much leverage or more is decided by the cluster alone.
const FULL_LEVERAGE: f64 = 1.0 - 5e-12;

pub(super) fn compute(
    design: &VceDesign<'_>,
    residuals: &[f64],
    w_eff: Option<&[f64]>,
    spec: &ClusterHc,
    clusters: (&ColumnData, &[usize]),
    cancel: &CancelToken,
) -> Result<ClusterHcFit, SessionError> {
    let (n, k) = (residuals.len(), design.design_rank());
    let (ids, n_clust) = number_rows(clusters.0, clusters.1);
    if n_clust < 2 {
        let adj_df = vec![f64::NAN; if spec.dfadjust { k } else { 0 }];
        let v = Mat::zeros(k, k);
        return Ok(ClusterHcFit { v, n_clust, adj_df });
    }
    let root = root_of_bread(design)?;
    let to_coefficients = to_coefficients(design, &root);

    // The rows of the design, scaled by the root of the weights, one cluster after the other.
    let roots: Vec<f64> = match w_eff {
        Some(weights) => weights.iter().map(|w| w.sqrt()).collect(),
        None => vec![1.0; n],
    };
    let width = design.data_width();
    let mut data = vec![0.0; n * width.max(1)];
    design.fill_weighted_design_tile_flat(0, n, &roots, &[], false, &mut data, n);
    let mut starts = vec![0usize; n_clust + 1];
    for &id in &ids {
        starts[id as usize + 1] += 1;
    }
    for g in 0..n_clust {
        starts[g + 1] += starts[g];
    }
    let mut next = starts.clone();
    let mut order = vec![0usize; n];
    for (row, &id) in ids.iter().enumerate() {
        order[next[id as usize]] = row;
        next[id as usize] += 1;
    }

    let power = if spec.hc3 { -1.0 } else { -0.5 };
    let mut scores = Mat::<f64>::zeros(k, n_clust);
    let mut df = spec.dfadjust.then(|| AdjustedDf::new(&to_coefficients));
    for g in 0..n_clust {
        if cancel.is_cancelled() {
            return Err(SessionError::interrupted());
        }
        let rows = &order[starts[g]..starts[g + 1]];
        let x = Mat::from_fn(rows.len(), k, |i, j| match j < width {
            true => data[j * n + rows[i]],
            false => roots[rows[i]],
        });
        // An orthonormal basis of the regressors: `H_gg` is `u u'`, and
        // `u' (I - u u')^p` is `(I - u'u)^p u'`.
        let u = &x * &root;
        let leverage = u.transpose() * &u;
        let error = Mat::from_fn(rows.len(), 1, |i, _| roots[rows[i]] * residuals[rows[i]]);
        let adjust = power_of_rest(&leverage, power)?;
        let score = &adjust * (u.transpose() * &error);
        scores.col_mut(g).copy_from(score.col(0));
        if let Some(df) = &mut df {
            df.add(&leverage, &(&adjust * to_coefficients.transpose()));
        }
    }
    let scores = &to_coefficients * &scores;
    let v = &scores * scores.transpose();
    let v = Mat::from_fn(k, k, |i, j| v[(i.max(j), i.min(j))]);
    let adj_df = df.map_or_else(Vec::new, |df| df.finish());
    Ok(ClusterHcFit { v, n_clust, adj_df })
}

/// `e(df_m)` and `e(F)`, the test that all `slopes` are zero.
///
/// Black-box Stata 19.5: coefficients that depend on each other are tested with `invsym()` of their
/// covariance and `e(df_m)` is its rank. `e(F)` is missing unless there are more clusters than
/// coefficients, the constant among them.
pub(super) fn model_test(
    b: &[f64],
    v: &Mat<f64>,
    slopes: &[usize],
    n_clust: usize,
) -> (f64, Option<f64>) {
    let (k, m) = (b.len(), slopes.len());
    let cells: Vec<f64> = (0..k * k).map(|at| v[(at / k, at % k)]).collect();
    let (wald, rank) = wald_invsym(b, &cells, k, slopes);
    let f = match rank == m {
        true => compute_unit_invariant_wald_f(b, v, slopes),
        false => Some(wald / rank as f64).filter(|f| f.is_finite()),
    };
    (rank as f64, f.filter(|_| n_clust > k))
}

/// `L` with `L L' = (X'WX)^-1`, for the centered regressors and the constant if there is one.
fn root_of_bread(design: &VceDesign<'_>) -> Result<Mat<f64>, SessionError> {
    let k = design.design_rank();
    let bread = match design {
        VceDesign::Centered {
            s_inv, inv_n_eff, ..
        } => Mat::from_fn(k, k, |i, j| match (i + 1 == k, j + 1 == k) {
            (false, false) => s_inv[(i, j)],
            (true, true) => *inv_n_eff,
            _ => 0.0,
        }),
        VceDesign::Uncentered { xtx_inv, .. } => (*xtx_inv).clone(),
    };
    // Regressors in very different units: factor the matrix with a diagonal of ones.
    let scale: Vec<f64> = (0..k).map(|j| bread[(j, j)].sqrt()).collect();
    let unit = Mat::from_fn(k, k, |i, j| bread[(i, j)] / scale[i] / scale[j]);
    let factor = unit
        .llt(Side::Lower)
        .map_err(|_| SessionError::runtime(504, "matrix not positive definite"))?;
    let lower = factor.L();
    Ok(Mat::from_fn(k, k, |i, j| scale[i] * lower[(i, j)]))
}

/// From the orthonormal basis to the coefficients: the constant is that of regressors as typed.
fn to_coefficients(design: &VceDesign<'_>, root: &Mat<f64>) -> Mat<f64> {
    let mut map = root.clone();
    if let VceDesign::Centered { x_bar, .. } = design {
        let last = map.nrows() - 1;
        for j in 0..map.ncols() {
            let shift: f64 = (0..last).map(|i| x_bar[i] * root[(i, j)]).sum();
            map[(last, j)] -= shift;
        }
    }
    map
}

/// `(I - leverage)^power`, and zero in the directions that the cluster alone decides.
fn power_of_rest(leverage: &Mat<f64>, power: f64) -> Result<Mat<f64>, SessionError> {
    let k = leverage.nrows();
    let eigen = leverage
        .self_adjoint_eigen(Side::Lower)
        .map_err(|_| SessionError::runtime(504, "matrix has missing values"))?;
    let (vectors, values): (MatRef<'_, f64>, _) = (eigen.U(), eigen.S().column_vector());
    let scaled = Mat::from_fn(k, k, |i, j| {
        let value = values[j].max(0.0);
        if value >= FULL_LEVERAGE {
            return 0.0;
        }
        vectors[(i, j)] * (1.0 - value).powf(power)
    });
    Ok(&scaled * vectors.transpose())
}

/// The sums behind `tr(Q)` and `tr(Q^2)` of every coefficient. With `p_g = (I - t_g)^p c` for the
/// leverages `t_g` and the coefficient's row `c`, `Q_gh` is `(g = h) p_g't_g p_g - q_g'q_h`, where
/// `q_g = t_g p_g`.
struct AdjustedDf {
    /// The variance of each coefficient under equal and independent errors, over that of an error.
    variance: Vec<f64>,
    trace: Vec<f64>,
    squares: Vec<f64>,
    products: Vec<Mat<f64>>,
}

impl AdjustedDf {
    fn new(to_coefficients: &Mat<f64>) -> Self {
        let k = to_coefficients.nrows();
        let square = |j| to_coefficients.row(j).squared_norm_l2();
        Self {
            variance: (0..k).map(square).collect(),
            trace: vec![0.0; k],
            squares: vec![0.0; k],
            products: vec![Mat::zeros(k, k); k],
        }
    }

    /// Add a cluster. The columns of `p` belong to the coefficients.
    fn add(&mut self, leverage: &Mat<f64>, p: &Mat<f64>) {
        let q = leverage * p;
        for (c, product) in self.products.iter_mut().enumerate() {
            let (p, q) = (p.col(c), q.col(c));
            let own = p.transpose() * q;
            let shared = q.transpose() * q;
            self.trace[c] += own - shared;
            self.squares[c] += own * own - 2.0 * own * shared;
            *product += q * q.transpose();
        }
    }

    /// Missing where no cluster tells anything about the variance of a coefficient (`i.cl` with
    /// clusters `cl`): what is left of `Q` is rounding, as the standard error is.
    fn finish(self) -> Vec<f64> {
        let of = |j: usize| {
            let trace = self.trace[j];
            let square = self.squares[j] + self.products[j].squared_norm_l2();
            let is_rounding =
                trace <= 1e-12 * self.variance[j] || square <= 1e-12 * self.variance[j].powi(2);
            if is_rounding {
                f64::NAN
            } else {
                trace * trace / square
            }
        };
        (0..self.trace.len()).map(of).collect()
    }
}
