//! Eigenvalues by rotations of two rows and columns at a time.

/// Cyclic Jacobi eigendecomposition of the symmetric `n x n` row-major matrix `a`: returns
/// `(eigenvalues, eigenvectors)` with the eigenvectors as the columns of a row-major matrix.
#[inline(never)]
#[must_use]
pub fn jacobi_symmetric(a: &[f64], n: usize) -> (Vec<f64>, Vec<f64>) {
    let mut m = a.to_vec();
    // Row `k` is eigenvector `k` until the end, so that a rotation works on rows.
    let mut v = vec![0.0; n * n];
    for i in 0..n {
        v[i * n + i] = 1.0;
    }
    let scale: f64 = m.iter().map(|x| x * x).sum::<f64>().sqrt();
    for _sweep in 0..100 {
        let off: f64 = (0..n)
            .flat_map(|i| (0..n).filter(move |&j| j != i).map(move |j| (i, j)))
            .map(|(i, j)| m[i * n + j] * m[i * n + j])
            .sum::<f64>()
            .sqrt();
        if off <= f64::EPSILON * 1e-2 * scale.max(f64::MIN_POSITIVE) || off == 0.0 {
            break;
        }
        let before = (m.clone(), v.clone());
        for p in 0..n {
            for q in p + 1..n {
                let apq = m[p * n + q];
                if apq == 0.0 {
                    continue;
                }
                let app = m[p * n + p];
                let aqq = m[q * n + q];
                let theta = (aqq - app) / (2.0 * apq);
                let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                let t = if theta == 0.0 { 1.0 } else { t };
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                rotate_columns(&mut m, n, (p, q), (c, s));
                rotate_rows(&mut m, n, (p, q), (c, s));
                rotate_rows(&mut v, n, (p, q), (c, s));
            }
        }
        // The next sweep depends on nothing but these two tables. After a sweep that changed no bit,
        // no later one changes any. The limit above is often out of reach, so this ends most calls.
        if same_bits(&m, &before.0) && same_bits(&v, &before.1) {
            break;
        }
    }
    let values: Vec<f64> = (0..n).map(|i| m[i * n + i]).collect();
    let vectors = (0..n * n).map(|k| v[k % n * n + k / n]).collect();
    (values, vectors)
}

fn same_bits(a: &[f64], b: &[f64]) -> bool {
    a.iter().zip(b).all(|(a, b)| a.to_bits() == b.to_bits())
}

/// Rows `p` and `q > p` of a row-major table with `n` columns become `c p - s q` and `s p + c q`.
fn rotate_rows(table: &mut [f64], n: usize, (p, q): (usize, usize), (c, s): (f64, f64)) {
    let (upper, lower) = table.split_at_mut(q * n);
    for (x, y) in upper[p * n..][..n].iter_mut().zip(&mut lower[..n]) {
        (*x, *y) = (c * *x - s * *y, s * *x + c * *y);
    }
}

/// The same for columns `p` and `q`.
fn rotate_columns(table: &mut [f64], n: usize, (p, q): (usize, usize), (c, s): (f64, f64)) {
    for row in table.chunks_exact_mut(n) {
        let (x, y) = (row[p], row[q]);
        row[p] = c * x - s * y;
        row[q] = s * x + c * y;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_and_vectors_belong_to_the_matrix() {
        let n = 6;
        let cell = |i: usize, j: usize| ((i.min(j) * 5 + i.max(j) * 3) % 7) as f64 - 2.0;
        let a: Vec<f64> = (0..n * n).map(|k| cell(k / n, k % n)).collect();
        let (values, vectors) = jacobi_symmetric(&a, n);
        for (i, j) in (0..n * n).map(|k| (k / n, k % n)) {
            let product: f64 = (0..n).map(|k| a[i * n + k] * vectors[k * n + j]).sum();
            assert!((product - values[j] * vectors[i * n + j]).abs() < 1e-12);
        }
    }

    /// All 100 sweeps, one cell after the other.
    fn every_sweep(a: &[f64], n: usize) -> (Vec<f64>, Vec<f64>) {
        let (mut m, mut v) = (a.to_vec(), vec![0.0; n * n]);
        (0..n).for_each(|i| v[i * n + i] = 1.0);
        let scale = m.iter().map(|x| x * x).sum::<f64>().sqrt();
        for _ in 0..100 {
            let cells = (0..n * n).filter(|k| k / n != k % n);
            let off = cells.map(|k| m[k] * m[k]).sum::<f64>().sqrt();
            if off <= f64::EPSILON * 1e-2 * scale.max(f64::MIN_POSITIVE) || off == 0.0 {
                break;
            }
            for (p, q) in (0..n).flat_map(|p| (p + 1..n).map(move |q| (p, q))) {
                let pq = m[p * n + q];
                if pq == 0.0 {
                    continue;
                }
                let theta = (m[q * n + q] - m[p * n + p]) / (2.0 * pq);
                let t = theta.signum() / (theta.abs() + (theta * theta + 1.0).sqrt());
                let t = if theta == 0.0 { 1.0 } else { t };
                let c = 1.0 / (t * t + 1.0).sqrt();
                let s = t * c;
                let turn = |table: &mut [f64], i: usize, j: usize| {
                    let (x, y) = (table[i], table[j]);
                    (table[i], table[j]) = (c * x - s * y, s * x + c * y);
                };
                (0..n).for_each(|k| turn(&mut m, k * n + p, k * n + q));
                (0..n).for_each(|k| turn(&mut m, p * n + k, q * n + k));
                (0..n).for_each(|k| turn(&mut v, k * n + p, k * n + q));
            }
        }
        ((0..n).map(|i| m[i * n + i]).collect(), v)
    }

    #[test]
    fn the_early_end_and_the_loops_over_rows_change_no_bit() {
        let mut state = 12345_u64;
        let mut number = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 11) as f64 / (1_u64 << 53) as f64 - 0.5
        };
        for n in 0..14 {
            for kind in 0..6 {
                let mut a = vec![0.0; n * n];
                for (i, j) in (0..n).flat_map(|i| (i..n).map(move |j| (i, j))) {
                    let x = match kind {
                        0 => number(),
                        1 => (number() * 6.0).round(),
                        2 => 1.0 + 5.0 * f64::from(u8::from(i == j)),
                        3 => number() * f64::from(u8::from(i == j)),
                        4 => number() * 10_f64.powi((i + j) as i32 * 2 - 20),
                        _ if i == 0 && j + 1 == n => f64::NAN,
                        _ => number(),
                    };
                    (a[i * n + j], a[j * n + i]) = (x, x);
                }
                // Cells that are missing may differ in the bits nobody reads.
                let bits = |x: Vec<f64>| -> Vec<u64> {
                    x.iter()
                        .map(|x| if x.is_nan() { 0 } else { x.to_bits() })
                        .collect()
                };
                let (values, vectors) = jacobi_symmetric(&a, n);
                let (plain_values, plain_vectors) = every_sweep(&a, n);
                assert_eq!(
                    bits(values),
                    bits(plain_values),
                    "values, n = {n}, kind {kind}"
                );
                assert_eq!(
                    bits(vectors),
                    bits(plain_vectors),
                    "vectors, n = {n}, kind {kind}"
                );
            }
        }
    }
}
