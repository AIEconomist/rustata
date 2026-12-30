//! Sums over rows with the bits of a plain loop: each cell adds its products one row after the
//! other, in the order of the rows. Only the cells are taken several at a time.

/// How many rows of `q` columns are taken at once, so that they stay in the nearest cache.
#[must_use]
pub fn rows_at_once(q: usize) -> usize {
    (2_048 / q.max(1)).clamp(16, 256)
}

/// Adds `left[i, a] * right[i, b]` to `sums[a, b]` for the rows `i` in their order. The matrices
/// are stored by row: `left` has `p` columns, `right` has `q`, and `sums` is `p` by `q`.
#[inline(never)]
pub fn add_products(sums: &mut [f64], left: &[f64], right: &[f64], p: usize, q: usize) {
    debug_assert!(sums.len() == p * q && left.len() * q == right.len() * p);
    if sums.is_empty() {
        return;
    }
    #[cfg(target_arch = "x86_64")]
    if std::is_x86_feature_detected!("avx") {
        #[target_feature(enable = "avx")]
        fn wide(sums: &mut [f64], left: &[f64], right: &[f64], p: usize, q: usize) {
            add_products_by_tiles(sums, left, right, p, q);
        }
        // SAFETY: The processor has AVX, as checked above.
        return unsafe { wide(sums, left, right, p, q) };
    }
    add_products_by_tiles(sums, left, right, p, q);
}

#[inline(always)]
fn add_products_by_tiles(sums: &mut [f64], left: &[f64], right: &[f64], p: usize, q: usize) {
    let rows = rows_at_once(q);
    for (left, right) in left.chunks(rows * p).zip(right.chunks(rows * q)) {
        let mut a = 0;
        while a + 4 <= p {
            add_strip::<4>(&mut sums[a * q..], &left[a..], right, p, q);
            a += 4;
        }
        while a < p {
            add_strip::<1>(&mut sums[a * q..], &left[a..], right, p, q);
            a += 1;
        }
    }
}

#[inline(always)]
fn add_strip<const P: usize>(sums: &mut [f64], left: &[f64], right: &[f64], p: usize, q: usize) {
    let mut b = 0;
    while b + 8 <= q {
        add_tile::<P, 8>(&mut sums[b..], left, &right[b..], p, q);
        b += 8;
    }
    while b + 4 <= q {
        add_tile::<P, 4>(&mut sums[b..], left, &right[b..], p, q);
        b += 4;
    }
    while b < q {
        add_tile::<P, 1>(&mut sums[b..], left, &right[b..], p, q);
        b += 1;
    }
}

#[inline(always)]
fn add_tile<const P: usize, const Q: usize>(
    sums: &mut [f64],
    left: &[f64],
    right: &[f64],
    p: usize,
    q: usize,
) {
    let mut tile = [[0.0; Q]; P];
    for (a, cells) in tile.iter_mut().enumerate() {
        cells.copy_from_slice(&sums[a * q..][..Q]);
    }
    for (l, r) in left.chunks(p).zip(right.chunks(q)) {
        let (l, r) = (&l[..P], &r[..Q]);
        for (cells, x) in tile.iter_mut().zip(l) {
            for (cell, y) in cells.iter_mut().zip(r) {
                *cell += x * y;
            }
        }
    }
    for (a, cells) in tile.iter().enumerate() {
        sums[a * q..][..Q].copy_from_slice(cells);
    }
}

/// Adds `x * y[j] / total` to each `sums[j]`.
#[inline(never)]
pub fn add_shares(sums: &mut [f64], x: f64, y: &[f64], total: f64) {
    #[cfg(target_arch = "x86_64")]
    if sums.len() >= 4 && std::is_x86_feature_detected!("avx") {
        #[target_feature(enable = "avx")]
        fn wide(sums: &mut [f64], x: f64, y: &[f64], total: f64) {
            add_shares_in_turn(sums, x, y, total);
        }
        // SAFETY: The processor has AVX, as checked above.
        return unsafe { wide(sums, x, y, total) };
    }
    add_shares_in_turn(sums, x, y, total);
}

#[inline(always)]
fn add_shares_in_turn(sums: &mut [f64], x: f64, y: &[f64], total: f64) {
    for (sum, y) in sums.iter_mut().zip(y) {
        *sum += x * y / total;
    }
}

/// The products of the rows of `x`, which has the columns of `b`, with `b`, plus `offset`. Each adds
/// its terms in the order of the columns.
#[inline(never)]
#[must_use]
pub fn row_products(x: &[f64], b: &[f64], offset: &[f64]) -> Vec<f64> {
    const AT_ONCE: usize = 8;
    let k = b.len();
    let mut out = Vec::with_capacity(offset.len());
    for (offset, x) in offset.chunks(AT_ONCE).zip(x.chunks(AT_ONCE * k)) {
        // `-0.0` is the sum of no terms.
        let mut sums = [-0.0; AT_ONCE];
        for (j, b) in b.iter().enumerate() {
            for (sum, x) in sums.iter_mut().zip(x[j..].iter().step_by(k)) {
                *sum += x * b;
            }
        }
        out.extend(sums.iter().zip(offset).map(|(sum, offset)| sum + offset));
    }
    out
}

/// As [`row_products`], of a matrix stored by column.
#[inline(never)]
#[must_use]
pub fn column_products(columns: &[&[f64]], b: &[f64], offset: &[f64]) -> Vec<f64> {
    const AT_ONCE: usize = 1_024;
    let mut out = vec![-0.0; offset.len()];
    for (start, sums) in (0..).step_by(AT_ONCE).zip(out.chunks_mut(AT_ONCE)) {
        for (column, b) in columns.iter().zip(b) {
            for (sum, x) in sums.iter_mut().zip(&column[start..]) {
                *sum += x * b;
            }
        }
        for (sum, offset) in sums.iter_mut().zip(&offset[start..]) {
            *sum += offset;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numbers of very different size and both signs, with some zeros of either sign.
    fn numbers(n: usize, seed: u64) -> Vec<f64> {
        let mut state = seed;
        (0..n)
            .map(|_| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1);
                let u = (state >> 33) as f64 / 2_147_483_648.0 - 0.5;
                match (state >> 20) % 16 {
                    0 => 0.0,
                    1 => -0.0,
                    power => u * 10f64.powi(power as i32 - 8),
                }
            })
            .collect()
    }

    fn bits(x: &[f64]) -> Vec<u64> {
        x.iter().map(|x| x.to_bits()).collect()
    }

    #[test]
    fn products_have_the_bits_of_a_loop_over_the_rows() {
        for (n, p, q) in [
            (0, 3, 2),
            (1, 1, 1),
            (7, 2, 13),
            (300, 5, 4),
            (301, 9, 23),
            (150, 21, 21),
            (40, 6, 130),
        ] {
            let (left, right) = (numbers(n * p, 7), numbers(n * q, 11));
            let mut sums = numbers(p * q, 13);
            let mut expected = sums.clone();
            for i in 0..n {
                for a in 0..p {
                    for b in 0..q {
                        expected[a * q + b] += left[i * p + a] * right[i * q + b];
                    }
                }
            }
            add_products(&mut sums, &left, &right, p, q);
            assert_eq!(bits(&sums), bits(&expected), "{n} rows, {p} by {q}");
        }
    }

    #[test]
    fn shares_and_row_products_have_the_bits_of_a_loop() {
        for (n, k) in [(1, 1), (9, 3), (1_030, 5), (17, 12)] {
            let (x, b, offset) = (numbers(n * k, 3), numbers(k, 5), numbers(n, 17));
            let expected: Vec<f64> = (0..n)
                .map(|i| (0..k).map(|j| x[i * k + j] * b[j]).sum::<f64>() + offset[i])
                .collect();
            assert_eq!(bits(&row_products(&x, &b, &offset)), bits(&expected));
            let columns: Vec<Vec<f64>> = (0..k)
                .map(|j| (0..n).map(|i| x[i * k + j]).collect())
                .collect();
            let columns: Vec<&[f64]> = columns.iter().map(Vec::as_slice).collect();
            assert_eq!(
                bits(&column_products(&columns, &b, &offset)),
                bits(&expected)
            );
            let mut sums = numbers(k, 19);
            let expected: Vec<f64> = sums
                .iter()
                .zip(&b)
                .map(|(s, b)| s + 0.3 * b / 7.0)
                .collect();
            add_shares(&mut sums, 0.3, &b, 7.0);
            assert_eq!(bits(&sums), bits(&expected));
        }
    }
}
