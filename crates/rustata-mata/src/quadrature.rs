//! Nodes and weights of Gauss-Hermite quadrature.

/// Compute `n`-point standard-normal Gauss-Hermite quadrature nodes `z_k` and **log probability
/// weights** `ln(p_k)` such that `E[g(Z)] = integral phi(z) g(z) dz ≈ sum_k exp(ln(p_k)) g(z_k)`.
///
/// Uses Sturm-sequence bisection on the symmetric tridiagonal probabilist's Hermite Jacobi matrix
/// (`J_{k-1,k} = sqrt(k)`) followed by Newton polishing on the dynamically rescaled orthonormal
/// probabilist's Hermite recurrence `sqrt(k) h_k(z) = z h_{k-1}(z) - sqrt(k-1) h_{k-2}(z)` to
/// evaluate `ln(p_k) = -ln(n) - 2 * ln|h_{n-1}(z_k)|` directly in log space.
///
/// Unlike Golub-Welsch (`v_0^2`), which hits an `f64` eigenvector floor around `1e-32` for
/// `n >= 58` (corrupting adaptive quadrature terms `ln(p_k) + z_k^2/2`), this remains accurate
/// to machine precision (`~1e-15`) across the full Stata `intpoints(4..195)` range and beyond.
#[must_use]
pub fn gauss_hermite_normal_log(n: usize) -> (Vec<f64>, Vec<f64>) {
    if n <= 1 {
        return (vec![0.0], vec![0.0]);
    }
    // Sturm count of eigenvalues of the probabilist's Hermite Jacobi matrix strictly < x.
    let count_lt = |x: f64| -> usize {
        let mut c = 0usize;
        let mut d = -x;
        if d < 0.0 {
            c += 1;
        }
        for k in 1..n {
            if d.abs() < 1e-300 {
                d = if d < 0.0 { -1e-300 } else { 1e-300 };
            }
            d = -x - (k as f64) / d;
            if d < 0.0 {
                c += 1;
            }
        }
        c
    };
    // Dynamically rescaled orthonormal probabilist's Hermite evaluation:
    // returns `(h_n_scaled, h_{n-1}_scaled, log_scale)` where `h_k(z) = h_k_scaled * exp(log_scale)`.
    let eval_h_scaled = |z: f64| -> (f64, f64, f64) {
        let mut h0 = 1.0_f64;
        let mut h1 = z;
        let mut log_scale = 0.0_f64;
        const LN_1E100: f64 = 230.258_509_299_404_58;
        for k in 2..=n {
            let kf = k as f64;
            let h2 = (z * h1 - (kf - 1.0).sqrt() * h0) / kf.sqrt();
            h0 = h1;
            h1 = h2;
            let m = h0.abs().max(h1.abs());
            if m > 1e100 {
                h0 *= 1e-100;
                h1 *= 1e-100;
                log_scale += LN_1E100;
            } else if m > 0.0 && m < 1e-100 {
                h0 *= 1e100;
                h1 *= 1e100;
                log_scale -= LN_1E100;
            }
        }
        (h1, h0, log_scale)
    };

    let nf = n as f64;
    let sqrt_n = nf.sqrt();
    let ln_n = nf.ln();
    let bound = (4.0 * nf + 4.0).sqrt();
    let half = n / 2;
    let mut pos: Vec<(f64, f64)> = Vec::with_capacity(half);
    for idx in (n - half)..n {
        let mut lo = 0.0_f64;
        let mut hi = bound;
        for _ in 0..64 {
            let mid = 0.5 * (lo + hi);
            if count_lt(mid) <= idx {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        let mut z = 0.5 * (lo + hi);
        for _ in 0..6 {
            let (hn, hn1, _) = eval_h_scaled(z);
            if hn1 == 0.0 || !hn1.is_finite() {
                break;
            }
            let step = hn / (sqrt_n * hn1);
            z -= step;
            if step.abs() <= 1e-15 * z.abs().max(1.0) {
                break;
            }
        }
        let (_, hn1, log_scale) = eval_h_scaled(z);
        let lnw = -ln_n - 2.0 * (hn1.abs().ln() + log_scale);
        pos.push((z, lnw));
    }

    let mut z_out = Vec::with_capacity(n);
    let mut lnw_out = Vec::with_capacity(n);
    for &(z, lnw) in pos.iter().rev() {
        z_out.push(-z);
        lnw_out.push(lnw);
    }
    if n % 2 == 1 {
        let (_, hn1, log_scale) = eval_h_scaled(0.0);
        z_out.push(0.0);
        lnw_out.push(-ln_n - 2.0 * (hn1.abs().ln() + log_scale));
    }
    for &(z, lnw) in &pos {
        z_out.push(z);
        lnw_out.push(lnw);
    }
    (z_out, lnw_out)
}

/// The nodes of `n`-point Gauss-Hermite quadrature in ascending order, and its weights for
/// `exp(-x^2)`.
#[must_use]
pub fn gauss_hermite(n: usize) -> (Vec<f64>, Vec<f64>) {
    let (mut nodes, mut weights) = gauss_hermite_normal_log(n);
    for node in &mut nodes {
        *node *= std::f64::consts::FRAC_1_SQRT_2;
    }
    for weight in &mut weights {
        *weight = weight.exp() * std::f64::consts::PI.sqrt();
    }
    (nodes, weights)
}
