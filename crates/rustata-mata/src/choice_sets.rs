//! Sums over all ways to choose some rows of a group, for conditional logit.

use crate::triangles::{add_hessian_step, add_outer_product, add_shift, unpack_upper};

/// The highest derivative of `ln B_g(d)` that [`Choices`] forms.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
pub enum DpOrder {
    Value,
    Gradient,
    Hessian,
}

/// The logarithm of half the smallest positive `f64`. A smaller product rounds to zero.
const LN_UNDERFLOW: f64 = -745.133_219_101_941_1;

/// `ln B_g(d)`, the score and the information.
pub type Sums = (f64, Vec<f64>, Vec<f64>);

/// A group of `rows`, of which `d` are chosen. `y` marks the chosen rows in the data, and `off` has
/// the offsets.
pub struct Choices<'a> {
    pub rows: &'a [usize],
    pub d: usize,
    pub y: &'a [bool],
    pub off: &'a [f64],
}

impl Choices<'_> {
    /// Exact Krailo-Pike (1984) / Howard (1972) differentiated DP for the group: returns the sum of
    /// the indices of the chosen rows, and with it `ln B_g(d)`, the score
    /// `sum_{i in g} y_i x_i - d(ln B)/db`, and `d^2(ln B)/(db db')`, with dynamic scaling so even
    /// large groups (`n_g = 200+`) never overflow or underflow. Derivatives above `order` are left
    /// empty.
    ///
    /// Stata does not scale. With several choices per group it calls coefficients infeasible where
    /// `B_g(d)`, with the indices measured from the largest one, underflows (observed black-box with
    /// `from()` and `iterate(0)`; factors below `e^-709` count as zero). `ln B_g(d)` is infinite
    /// there, because where `clogit` starts and which steps it halves depend on it.
    ///
    /// The derivatives compare each set of `d` rows with the likeliest one, the `d` largest indices:
    /// one of those rows counts, negatively, where it is left out, and any other where it is
    /// chosen. This changes neither the score nor the information. Where a regressor predicts the
    /// choice almost perfectly, both are tiny. As differences of sums over whole sets they would
    /// be rounding errors, and variances could be negative.
    ///
    /// `x` has the regressors of all rows of the data, `b.len()` for each.
    #[inline(never)]
    #[must_use]
    pub fn sums(&self, x: &[f64], b: &[f64], order: DpOrder) -> (f64, Sums) {
        let row = |at: usize| &x[self.rows[at] * b.len()..][..b.len()];
        self.sums_of(row, b, order)
    }

    /// As [`Self::sums`], where `x` has the regressors of the rows of this group only.
    #[inline(never)]
    #[must_use]
    pub fn sums_of_panel(&self, x: &[f64], b: &[f64], order: DpOrder) -> (f64, Sums) {
        let row = |at: usize| &x[at * b.len()..][..b.len()];
        self.sums_of(row, b, order)
    }

    /// `row(at)` has the regressors of the row `rows[at]`. This is generic, but only used here, so
    /// that this crate compiles it.
    fn sums_of<'x>(
        &self,
        row: impl Fn(usize) -> &'x [f64],
        b: &[f64],
        order: DpOrder,
    ) -> (f64, Sums) {
        let (rows, d) = (self.rows, self.d);
        let (ng, p) = (rows.len(), b.len());
        let mut etas = Vec::with_capacity(ng);
        let (mut max_eta, mut origin, mut chosen) = (f64::NEG_INFINITY, 0, 0.0);
        for (at, &i) in rows.iter().enumerate() {
            let terms = row(at).iter().zip(b);
            let eta = terms.fold(self.off[i], |e, (x, b)| e + x * b);
            if eta > max_eta {
                (max_eta, origin) = (eta, at);
            }
            if self.y[i] {
                chosen += eta;
            }
            etas.push(eta);
        }

        // Entries per `k`: the value, its gradient, and the upper triangle of its Hessian by rows.
        let n_grad = if order >= DpOrder::Gradient { p } else { 0 };
        let n_hess = if order == DpOrder::Hessian {
            p * (p + 1) / 2
        } else {
            0
        };
        let mut b_dp = vec![0.0; d + 1];
        let mut d_dp = vec![0.0; (d + 1) * n_grad];
        let mut h_dp = vec![0.0; (d + 1) * n_hess];
        b_dp[0] = 1.0;
        let mut log_scale = 0.0;
        let mut z = vec![0.0; n_grad];
        let mut score = vec![0.0; n_grad];
        // With one choice, that set is the row `origin`, and `z` is zero there.
        let compares = d > 1 && order > DpOrder::Value;
        let mut likeliest = vec![false; if compares { ng } else { 0 }];
        if !likeliest.is_empty() {
            let mut by_eta: Vec<usize> = (0..ng).collect();
            by_eta
                .select_nth_unstable_by(d - 1, |a, b| etas[*b].total_cmp(&etas[*a]).then(a.cmp(b)));
            by_eta[..d].iter().for_each(|&idx| likeliest[idx] = true);
        }

        for (idx, (&i, eta)) in rows.iter().zip(&etas).enumerate() {
            let e = match eta - max_eta {
                far if far < -709.0 && d > 1 => 0.0,
                near => near.exp(),
            };
            let likely = likeliest.get(idx) == Some(&true);
            for (z, (x, x0)) in z.iter_mut().zip(row(idx).iter().zip(row(origin))) {
                *z = if likely { x0 - x } else { x - x0 };
            }
            if self.y[i] != likely {
                score.iter_mut().zip(&z).for_each(|(sum, z)| *sum += z);
            }
            if d == 1 {
                // One choice per group: `B = sum e`, and its derivatives are the weighted sums of
                // `z` and `z z'`. The other terms of the recursion are zero, and `B <= n_g` needs
                // no rescaling.
                b_dp[1] += e;
                let grad = d_dp[n_grad..].iter_mut();
                grad.zip(&z).for_each(|(cell, z)| *cell += e * z);
                if order < DpOrder::Hessian {
                    continue;
                }
                add_outer_product(&mut h_dp[n_hess..], &z, e);
                continue;
            }
            let k_hi = (idx + 1).min(d);
            let k_lo = (idx + 1 + d).saturating_sub(ng);
            for k in (k_lo..=k_hi).rev() {
                if likely && b_dp[k] != 0.0 {
                    // The sets without this row
                    let d_cur = &mut d_dp[k * n_grad..(k + 1) * n_grad];
                    if order == DpOrder::Hessian {
                        let h_cur = &mut h_dp[k * n_hess..(k + 1) * n_hess];
                        add_shift(h_cur, d_cur, &z, b_dp[k]);
                    }
                    let cells = d_cur.iter_mut().zip(&z);
                    cells.for_each(|(cell, z)| *cell += b_dp[k] * z);
                }
                let b_prev = if k == 0 { 0.0 } else { b_dp[k - 1] };
                if b_prev == 0.0 {
                    continue;
                }
                b_dp[k] += e * b_prev;
                if order == DpOrder::Value {
                    continue;
                }
                if likely {
                    for (cells, width) in [(&mut d_dp, n_grad), (&mut h_dp, n_hess)] {
                        let (prev, cur) =
                            cells[(k - 1) * width..(k + 1) * width].split_at_mut(width);
                        let cells = cur.iter_mut().zip(prev);
                        cells.for_each(|(cell, prev)| *cell += e * *prev);
                    }
                    continue;
                }
                let (d_prev, d_cur) = d_dp[(k - 1) * p..(k + 1) * p].split_at_mut(p);
                if order == DpOrder::Hessian {
                    let steps = &mut h_dp[(k - 1) * n_hess..(k + 1) * n_hess];
                    let (h_prev, h_cur) = steps.split_at_mut(n_hess);
                    add_hessian_step(h_cur, h_prev, d_prev, &z, b_prev, e);
                }
                for (cell, (d_prev, z)) in d_cur.iter_mut().zip(d_prev.iter().zip(&z)) {
                    *cell += e * (d_prev + b_prev * z);
                }
            }
            // Periodic dynamic rescaling to keep B_dp well inside finite f64 range
            let max_b = b_dp.iter().copied().fold(0.0f64, f64::max);
            if max_b > 1e100 || (max_b > 0.0 && max_b < 1e-100) {
                let inv = 1.0 / max_b;
                log_scale += max_b.ln();
                for v in b_dp.iter_mut().chain(&mut d_dp).chain(&mut h_dp) {
                    *v *= inv;
                }
            }
        }

        let bd = b_dp[d];
        let ln_bd = bd.ln() + log_scale;
        if !(bd > 0.0 && bd.is_finite()) || (d > 1 && ln_bd < LN_UNDERFLOW) {
            return (chosen, (f64::INFINITY, vec![0.0; p], vec![0.0; p * p]));
        }
        let ln_b = ln_bd + (d as f64) * max_eta;
        let mu: Vec<f64> = d_dp[d * n_grad..].iter().map(|v| v / bd).collect();
        score.iter_mut().zip(&mu).for_each(|(sum, mu)| *sum -= mu);
        let mut cov = Vec::new();
        if order == DpOrder::Hessian {
            cov = unpack_upper(&h_dp[d * n_hess..], p);
            for (a, row) in cov.chunks_exact_mut(p.max(1)).enumerate() {
                let row = row.iter_mut().zip(&mu);
                row.for_each(|(cell, mu_c)| *cell = *cell / bd - mu[a] * mu_c);
            }
        }
        (chosen, (ln_b, score, cov))
    }
}
