//! Exact stack-allocated small-size linear-algebra fast paths (`T00b`).
//!
//! Every routine in this module preserves 100% bit-identical (`to_bits()`) parity per
//! `docs/adr/2026-12-12-mata-numerical-parity-contract.md`:
//! - exact left-to-right `p = 0..k` summation order with `+0.0`-seeded accumulators;
//! - zero `unsafe` code.

use crate::error::MataResult;
use crate::linalg::{FACTOR_TOL, INVSYM_ABS_TOL, INVSYM_REL_TOL, effective_tol, missing_matrix};
use crate::value::{MataReal, Matrix, RealMatrix, alloc_elements};

/// Exact stack-allocated `invsym(A)` (`order.is_none()`) for `N = 2` and `N = 3`, reproducing
/// `linalg::invsym` lower-triangle sweep arithmetic, pivot tie-breaking, and tolerances to the
/// last bit.
#[allow(clippy::needless_range_loop)]
pub(crate) fn invsym_tiny<const N: usize>(a: &RealMatrix) -> MataResult<RealMatrix> {
    let src = a.as_slice();
    if src.iter().any(|v| v.is_missing()) {
        return missing_matrix(N, N);
    }
    let mut m = [[0.0f64; N]; N];
    for i in 0..N {
        for j in 0..=i {
            let v = src[i * N + j].to_stata_double();
            m[i][j] = v;
            m[j][i] = v;
        }
    }
    let mut orig = [0.0f64; N];
    for k in 0..N {
        orig[k] = m[k][k];
    }
    let mut swept = [false; N];
    let mut dropped = [false; N];
    loop {
        let mut best: Option<usize> = None;
        for k in 0..N {
            if swept[k] || dropped[k] {
                continue;
            }
            if best.is_none_or(|b| m[k][k] > m[b][b]) {
                best = Some(k);
            }
        }
        let Some(k) = best else { break };
        let d = m[k][k];
        if !(d >= INVSYM_ABS_TOL && d > INVSYM_REL_TOL * orig[k]) {
            dropped[k] = true;
            continue;
        }
        let mut col = [0.0f64; N];
        for i in 0..N {
            col[i] = m[i][k];
        }
        for i in 0..N {
            if i == k {
                continue;
            }
            for j in 0..=i {
                if j == k {
                    continue;
                }
                let v = m[i][j] - col[i] * (col[j] / d);
                m[i][j] = v;
                m[j][i] = v;
            }
        }
        for i in 0..N {
            if i != k {
                let v = col[i] / d;
                m[i][k] = v;
                m[k][i] = v;
            }
        }
        m[k][k] = -1.0 / d;
        swept[k] = true;
    }
    let mut data = alloc_elements(N, N)?;
    for i in 0..N {
        for j in 0..N {
            if swept[i] && swept[j] {
                let (r, c) = if i >= j { (i, j) } else { (j, i) };
                data.push(MataReal::new(-m[r][c]));
            } else {
                data.push(MataReal::ZERO);
            }
        }
    }
    Matrix::from_vec(N, N, data)
}

/// Exact stack-allocated `cholinv(A [, tol])` for `N = 2` and `N = 3`, reproducing
/// `linalg::cholinv` lower-triangle Cholesky, tolerance check, and triangular solves to the
/// last bit.
#[allow(clippy::needless_range_loop)]
pub(crate) fn cholinv_tiny<const N: usize>(
    a: &RealMatrix,
    tol: Option<f64>,
) -> MataResult<RealMatrix> {
    let src = a.as_slice();
    if src.iter().any(|v| v.is_missing()) {
        return missing_matrix(N, N);
    }
    let mut l = [[0.0f64; N]; N];
    for j in 0..N {
        let mut s = src[j * N + j].to_stata_double();
        for p in 0..j {
            s -= l[j][p] * l[j][p];
        }
        if s.is_nan() || s <= 0.0 || !s.is_finite() {
            return missing_matrix(N, N);
        }
        let d = s.sqrt();
        l[j][j] = d;
        for i in j + 1..N {
            let mut t = src[i * N + j].to_stata_double();
            for p in 0..j {
                t -= l[i][p] * l[j][p];
            }
            l[i][j] = t / d;
        }
    }
    let mut diag_sum = 0.0f64;
    for k in 0..N {
        diag_sum += l[k][k].abs();
    }
    let mean = diag_sum / N as f64;
    let eta = effective_tol(FACTOR_TOL * mean, tol);
    for k in 0..N {
        let d = l[k][k];
        if !d.is_finite() || d.abs() <= eta {
            return missing_matrix(N, N);
        }
    }
    let mut inv = [0.0f64; 9];
    for c in 0..N {
        let mut y = [0.0f64; N];
        for i in 0..N {
            let mut s = if i == c { 1.0 } else { 0.0 };
            for p in 0..i {
                s -= l[i][p] * y[p];
            }
            y[i] = s / l[i][i];
        }
        let mut x = [0.0f64; N];
        for i in (0..N).rev() {
            let mut s = y[i];
            for p in i + 1..N {
                s -= l[p][i] * x[p];
            }
            x[i] = s / l[i][i];
        }
        for r in 0..N {
            inv[r * N + c] = x[r];
        }
    }
    let mut data = alloc_elements(N, N)?;
    for &v in &inv[..N * N] {
        data.push(MataReal::new(v));
    }
    Matrix::from_vec(N, N, data)
}

/// Hoisted-scan, stack-accumulated unrolled tiny `matmul` for non-scalar `n * k * m <= 64`
/// (`n >= 1, k >= 1, m >= 1`), preserving exact `p = 0..k` summation order and `+0.0`-seeded
/// accumulators.
#[allow(clippy::needless_range_loop)]
pub(crate) fn matmul_tiny(a: &RealMatrix, b: &RealMatrix) -> MataResult<RealMatrix> {
    let (n, k, m) = (a.rows(), a.cols(), b.cols());
    debug_assert!(n >= 1 && k >= 1 && m >= 1 && n <= 64 && k <= 64 && m <= 64 && n * k * m <= 64);
    let av = a.as_slice();
    let bv = b.as_slice();

    let any_missing = a.has_missing() || b.has_missing();
    if !any_missing {
        match (n, k, m) {
            (2, 2, 2) => {
                let a00 = av[0].to_stata_double();
                let a01 = av[1].to_stata_double();
                let a10 = av[2].to_stata_double();
                let a11 = av[3].to_stata_double();
                let b00 = bv[0].to_stata_double();
                let b01 = bv[1].to_stata_double();
                let b10 = bv[2].to_stata_double();
                let b11 = bv[3].to_stata_double();
                let mut data = alloc_elements(2, 2)?;
                data.push(MataReal::new((0.0 + a00 * b00) + a01 * b10));
                data.push(MataReal::new((0.0 + a00 * b01) + a01 * b11));
                data.push(MataReal::new((0.0 + a10 * b00) + a11 * b10));
                data.push(MataReal::new((0.0 + a10 * b01) + a11 * b11));
                return Matrix::from_vec(2, 2, data);
            }
            (3, 3, 3) => {
                let mut data = alloc_elements(3, 3)?;
                let b00 = bv[0].to_stata_double();
                let b01 = bv[1].to_stata_double();
                let b02 = bv[2].to_stata_double();
                let b10 = bv[3].to_stata_double();
                let b11 = bv[4].to_stata_double();
                let b12 = bv[5].to_stata_double();
                let b20 = bv[6].to_stata_double();
                let b21 = bv[7].to_stata_double();
                let b22 = bv[8].to_stata_double();
                for i in 0..3 {
                    let a0 = av[i * 3].to_stata_double();
                    let a1 = av[i * 3 + 1].to_stata_double();
                    let a2 = av[i * 3 + 2].to_stata_double();
                    data.push(MataReal::new(((0.0 + a0 * b00) + a1 * b10) + a2 * b20));
                    data.push(MataReal::new(((0.0 + a0 * b01) + a1 * b11) + a2 * b21));
                    data.push(MataReal::new(((0.0 + a0 * b02) + a1 * b12) + a2 * b22));
                }
                return Matrix::from_vec(3, 3, data);
            }
            (4, 4, 4) => {
                let mut data = alloc_elements(4, 4)?;
                let mut bf = [0.0f64; 16];
                for idx in 0..16 {
                    bf[idx] = bv[idx].to_stata_double();
                }
                for i in 0..4 {
                    let a0 = av[i * 4].to_stata_double();
                    let a1 = av[i * 4 + 1].to_stata_double();
                    let a2 = av[i * 4 + 2].to_stata_double();
                    let a3 = av[i * 4 + 3].to_stata_double();
                    for j in 0..4 {
                        let s = (((0.0 + a0 * bf[j]) + a1 * bf[4 + j]) + a2 * bf[8 + j])
                            + a3 * bf[12 + j];
                        data.push(MataReal::new(s));
                    }
                }
                return Matrix::from_vec(4, 4, data);
            }
            _ => {
                let mut acc = [0.0f64; 64];
                for i in 0..n {
                    let out_row = &mut acc[i * m..(i + 1) * m];
                    let a_row = &av[i * k..(i + 1) * k];
                    for (p, &x) in a_row.iter().enumerate() {
                        let xv = x.to_stata_double();
                        let b_row = &bv[p * m..(p + 1) * m];
                        for (o, &y) in out_row.iter_mut().zip(b_row) {
                            *o += xv * y.to_stata_double();
                        }
                    }
                }
                if n == 1 && m == 1 {
                    return Ok(Matrix::scalar(MataReal::new(acc[0])));
                }
                let mut data = alloc_elements(n, m)?;
                for &v in &acc[..n * m] {
                    data.push(MataReal::new(v));
                }
                return Matrix::from_vec(n, m, data);
            }
        }
    }

    // At least one input cell is missing: exact stack per-cell missing propagation (`p = 0..k`).
    let mut out = [0.0f64; 64];
    let mut miss = [false; 64];
    for i in 0..n {
        let out_row = &mut out[i * m..(i + 1) * m];
        let miss_row = &mut miss[i * m..(i + 1) * m];
        let a_row = &av[i * k..(i + 1) * k];
        for (p, &x) in a_row.iter().enumerate() {
            let xm = x.is_missing();
            let xv = x.to_stata_double();
            let b_row = &bv[p * m..(p + 1) * m];
            for j in 0..m {
                let y = b_row[j];
                if xm || y.is_missing() {
                    miss_row[j] = true;
                } else {
                    out_row[j] += xv * y.to_stata_double();
                }
            }
        }
    }
    if n == 1 && m == 1 {
        return Ok(Matrix::scalar(if miss[0] {
            MataReal::MISSING
        } else {
            MataReal::new(out[0])
        }));
    }
    let mut data = alloc_elements(n, m)?;
    for idx in 0..(n * m) {
        data.push(if miss[idx] {
            MataReal::MISSING
        } else {
            MataReal::new(out[idx])
        });
    }
    Matrix::from_vec(n, m, data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::linalg::{cholinv, invsym};
    use crate::value::{MAX_MATA_DOUBLE, MissingTag};
    use crate::vm::{matmul_scalar_ref, matmul_tracked};

    struct SplitMix64(u64);

    impl SplitMix64 {
        fn next_u64(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn next_f64_unit(&mut self) -> f64 {
            // [-1, 1]
            let bits = (self.next_u64() >> 11) as f64 * (1.0 / ((1u64 << 53) as f64));
            bits * 2.0 - 1.0
        }

        /// Draw a stratified finite `MataReal`-valid double covering subnormals, extreme
        /// exponents, exact integers, boundaries, signed zeros, and normal values.
        fn next_hazard_f64(&mut self) -> f64 {
            const POOL: &[f64] = &[
                0.0,
                -0.0,
                1.0,
                -1.0,
                2.0,
                -2.0,
                0.5,
                -0.5,
                1e-308,
                -1e-308,
                1e-280,
                1e-19,
                1e-18,
                5e-20,
                1e-13,
                1e-9,
                7e-10,
                1.0 + 1e-9,
                1.0 + 7e-10,
                1e-16,
                1e16,
                1e20,
                -1e20,
                1e150,
                -1e150,
                6e307,
                -6e307,
                MAX_MATA_DOUBLE,
                -MAX_MATA_DOUBLE,
            ];
            let r = self.next_u64() % 100;
            if r < 45 {
                POOL[(self.next_u64() as usize) % POOL.len()]
            } else if r < 75 {
                let exp = ((self.next_u64() % 610) as i32) - 305;
                let mant = self.next_f64_unit();
                let x = mant * 2.0f64.powi(exp);
                if x.is_finite() && x.abs() <= MAX_MATA_DOUBLE {
                    x
                } else {
                    1.0
                }
            } else {
                // Near-integer / small scale
                ((self.next_u64() % 17) as f64) - 8.0
            }
        }

        fn next_mata_real(&mut self, allow_missing: bool) -> MataReal {
            if allow_missing && self.next_u64().is_multiple_of(20) {
                let tag = MissingTag::ALL[(self.next_u64() as usize) % MissingTag::ALL.len()];
                return MataReal::missing(tag);
            }
            MataReal::new(self.next_hazard_f64())
        }
    }

    fn assert_real_bits_eq(label: &str, got: &RealMatrix, expected: &RealMatrix) {
        assert_eq!(got.shape(), expected.shape(), "{label}: shape mismatch");
        for (idx, (a, b)) in got.as_slice().iter().zip(expected.as_slice()).enumerate() {
            assert_eq!(
                a.to_stata_double().to_bits(),
                b.to_stata_double().to_bits(),
                "{label}: element {idx} bit mismatch: got {a:?}, expected {b:?}"
            );
        }
    }

    #[test]
    fn tiny_invsym_matches_reference_one_million_cases_bit_for_bit() {
        let mut rng = SplitMix64(0xA1E1_4400_0000_0002);
        // 500,000 2×2 + 500,000 3×3 = 1,000,000 cases, including asymmetric upper triangles,
        // exact 1e-9 / 1e-19 boundaries, ties, zero/negative pivots, and missing entries.
        for case_idx in 0..500_000usize {
            let mut vals = [MataReal::ZERO; 4];
            match case_idx % 8 {
                0 => {
                    // Exact 1e-9 boundary & asymmetric upper triangle
                    let d = if case_idx & 8 == 0 { 1e-9 } else { 7e-10 };
                    vals = [
                        MataReal::ONE,
                        MataReal::new(rng.next_hazard_f64()), // ignored upper triangle
                        MataReal::ONE,
                        MataReal::new(1.0 + d),
                    ];
                }
                1 => {
                    // Exact 1e-19 boundary
                    let d = if case_idx & 8 == 0 { 1e-19 } else { 5e-20 };
                    vals = [
                        MataReal::ONE,
                        MataReal::new(999.0),
                        MataReal::ZERO,
                        MataReal::new(d),
                    ];
                }
                2 => {
                    // Exact diagonal tie
                    let v = rng.next_hazard_f64();
                    let off = rng.next_hazard_f64();
                    vals = [
                        MataReal::new(v),
                        MataReal::new(-off),
                        MataReal::new(off),
                        MataReal::new(v),
                    ];
                }
                _ => {
                    for slot in &mut vals {
                        *slot = rng.next_mata_real(case_idx % 16 == 7);
                    }
                }
            }
            let m = Matrix::from_vec(2, 2, vals.to_vec()).unwrap();
            let got = invsym_tiny::<2>(&m).unwrap();
            let expected = invsym(&m, None).unwrap();
            assert_real_bits_eq(&format!("invsym2#{case_idx}"), &got, &expected);
        }
        for case_idx in 0..500_000usize {
            let mut vals = [MataReal::ZERO; 9];
            match case_idx % 8 {
                0 => {
                    // Collinear / 1e-9 boundary with asymmetric upper triangle
                    let d = if case_idx & 8 == 0 { 1e-9 } else { 7e-10 };
                    vals = [
                        MataReal::ONE,
                        MataReal::new(42.0),
                        MataReal::new(-17.0),
                        MataReal::ONE,
                        MataReal::new(1.0 + d),
                        MataReal::new(123.0),
                        MataReal::new(0.5),
                        MataReal::new(0.5),
                        MataReal::new(1.0),
                    ];
                }
                1 => {
                    // Exact diagonal ties
                    let v = rng.next_hazard_f64();
                    for slot in &mut vals {
                        *slot = MataReal::new(rng.next_hazard_f64());
                    }
                    vals[0] = MataReal::new(v);
                    vals[4] = MataReal::new(v);
                    vals[8] = MataReal::new(v);
                }
                _ => {
                    for slot in &mut vals {
                        *slot = rng.next_mata_real(case_idx % 16 == 7);
                    }
                }
            }
            let m = Matrix::from_vec(3, 3, vals.to_vec()).unwrap();
            let got = invsym_tiny::<3>(&m).unwrap();
            let expected = invsym(&m, None).unwrap();
            assert_real_bits_eq(&format!("invsym3#{case_idx}"), &got, &expected);
        }
    }

    #[test]
    fn tiny_cholinv_matches_reference_one_million_cases_bit_for_bit() {
        let mut rng = SplitMix64(0xA1E1_4400_0000_0003);
        const TOLS: &[Option<f64>] = &[
            None,
            Some(0.0),
            Some(-0.0),
            Some(1.0),
            Some(10.0),
            Some(1e-6),
            Some(-1e-13),
            Some(-0.5),
            Some(-10.0),
        ];
        // 500,000 2×2 + 500,000 3×3 = 1,000,000 cases.
        for case_idx in 0..500_000usize {
            let tol = TOLS[(rng.next_u64() as usize) % TOLS.len()];
            let mut vals = [MataReal::ZERO; 4];
            if case_idx.is_multiple_of(3) {
                // Construct PD lower triangle L*L' with asymmetric upper junk.
                let l00 = rng.next_f64_unit().abs() * 4.0 + 0.1;
                let l10 = rng.next_f64_unit() * 2.0;
                let l11 = if case_idx.is_multiple_of(9) {
                    1e-14
                } else {
                    rng.next_f64_unit().abs() * 4.0 + 0.1
                };
                vals = [
                    MataReal::new(l00 * l00),
                    MataReal::new(rng.next_hazard_f64()), // ignored upper triangle
                    MataReal::new(l10 * l00),
                    MataReal::new(l10 * l10 + l11 * l11),
                ];
            } else {
                for slot in &mut vals {
                    *slot = rng.next_mata_real(case_idx % 16 == 7);
                }
            }
            let m = Matrix::from_vec(2, 2, vals.to_vec()).unwrap();
            let got = cholinv_tiny::<2>(&m, tol).unwrap();
            let expected = cholinv(&m, tol).unwrap();
            assert_real_bits_eq(&format!("cholinv2#{case_idx} tol={tol:?}"), &got, &expected);
        }
        for case_idx in 0..500_000usize {
            let tol = TOLS[(rng.next_u64() as usize) % TOLS.len()];
            let mut vals = [MataReal::ZERO; 9];
            if case_idx.is_multiple_of(3) {
                let l00 = rng.next_f64_unit().abs() * 3.0 + 0.1;
                let l10 = rng.next_f64_unit() * 2.0;
                let l11 = rng.next_f64_unit().abs() * 3.0 + 0.1;
                let l20 = rng.next_f64_unit() * 2.0;
                let l21 = rng.next_f64_unit() * 2.0;
                let l22 = if case_idx.is_multiple_of(9) {
                    1e-14
                } else {
                    rng.next_f64_unit().abs() * 3.0 + 0.1
                };
                vals = [
                    MataReal::new(l00 * l00),
                    MataReal::new(rng.next_hazard_f64()),
                    MataReal::new(rng.next_hazard_f64()),
                    MataReal::new(l10 * l00),
                    MataReal::new(l10 * l10 + l11 * l11),
                    MataReal::new(rng.next_hazard_f64()),
                    MataReal::new(l20 * l00),
                    MataReal::new(l20 * l10 + l21 * l11),
                    MataReal::new(l20 * l20 + l21 * l21 + l22 * l22),
                ];
            } else {
                for slot in &mut vals {
                    *slot = rng.next_mata_real(case_idx % 16 == 7);
                }
            }
            let m = Matrix::from_vec(3, 3, vals.to_vec()).unwrap();
            let got = cholinv_tiny::<3>(&m, tol).unwrap();
            let expected = cholinv(&m, tol).unwrap();
            assert_real_bits_eq(&format!("cholinv3#{case_idx} tol={tol:?}"), &got, &expected);
        }
    }

    #[test]
    fn exhaustive_small_world_matmul_and_transpose_are_bit_identical() {
        let mut rng = SplitMix64(0xA1E1_4400_0000_0004);
        // Exhaustive 10×10×10 = 1,000 shapes in {0..=9}^3, both missing-free (incl. -0.0)
        // and with-missing!
        for n in 0..=9usize {
            for k in 0..=9usize {
                for m in 0..=9usize {
                    for allow_missing in [false, true] {
                        let a_data: Vec<MataReal> = (0..(n * k))
                            .map(|_| rng.next_mata_real(allow_missing))
                            .collect();
                        let b_data: Vec<MataReal> = (0..(k * m))
                            .map(|_| rng.next_mata_real(allow_missing))
                            .collect();
                        let a = Matrix::from_vec(n, k, a_data).unwrap();
                        let b = Matrix::from_vec(k, m, b_data).unwrap();
                        let (got, _, _) = matmul_tracked(&a, &b).unwrap();
                        let expected = matmul_scalar_ref(&a, &b).unwrap();
                        assert_real_bits_eq(
                            &format!("matmul({n},{k},{m},miss={allow_missing})"),
                            &got,
                            &expected,
                        );
                    }
                }
            }
        }
        // Exhaustive {0..=9}^2 plus SIMD/cache boundary sizes for try_transpose vs unblocked.
        let mut shapes: Vec<(usize, usize)> = Vec::new();
        for r in 0..=9 {
            for c in 0..=9 {
                shapes.push((r, c));
            }
        }
        for &d in &[15, 16, 17, 31, 32, 33, 64] {
            shapes.push((d, d));
            shapes.push((d, 7));
            shapes.push((7, d));
            shapes.push((1, d));
            shapes.push((d, 1));
        }
        for (r, c) in shapes {
            let data: Vec<MataReal> = (0..(r * c)).map(|_| rng.next_mata_real(true)).collect();
            let mat = Matrix::from_vec(r, c, data).unwrap();
            let got = mat.try_transpose().unwrap();
            let expected = mat.try_transpose_unblocked().unwrap();
            assert_real_bits_eq(&format!("transpose({r},{c})"), &got, &expected);
        }
    }
}
