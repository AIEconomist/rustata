//! Sums of products of vectors in the upper triangle of a symmetric matrix, stored by rows.

/// Adds `e (H_prev + x D_prev' + D_prev x' + b x x')` to `cur`. `H_prev` and `cur` hold the upper
/// triangle by rows.
pub fn add_hessian_step(
    mut cur: &mut [f64],
    mut prev: &[f64],
    d_prev: &[f64],
    x: &[f64],
    b_prev: f64,
    e: f64,
) {
    for a in 0..x.len() {
        let (xa, da, bxa) = (x[a], d_prev[a], b_prev * x[a]);
        let (row, cur_rest) = cur.split_at_mut(x.len() - a);
        let (h_row, prev_rest) = prev.split_at(x.len() - a);
        let terms = h_row.iter().zip(&d_prev[a..]).zip(&x[a..]);
        for (cell, ((h, dc), xc)) in row.iter_mut().zip(terms) {
            *cell += e * (h + xa * dc + xc * da + bxa * xc);
        }
        (cur, prev) = (cur_rest, prev_rest);
    }
}

/// Adds `x D' + D x' + b x x'` to `cells`, the upper triangle by rows.
pub fn add_shift(mut cells: &mut [f64], d: &[f64], x: &[f64], b: f64) {
    for (a, (xa, da)) in x.iter().zip(d).enumerate() {
        let (row, rest) = cells.split_at_mut(x.len() - a);
        let terms = row.iter_mut().zip(d[a..].iter().zip(&x[a..]));
        terms.for_each(|(cell, (dc, xc))| *cell += xa * dc + xc * da + b * xa * xc);
        cells = rest;
    }
}

/// Adds `e x x'` to `cells`, the upper triangle by rows.
pub fn add_outer_product(mut cells: &mut [f64], x: &[f64], e: f64) {
    for (a, xa) in x.iter().enumerate() {
        let (row, rest) = cells.split_at_mut(x.len() - a);
        if *xa != 0.0 {
            let row = row.iter_mut().zip(&x[a..]);
            row.for_each(|(cell, xc)| *cell += e * (xa * xc));
        }
        cells = rest;
    }
}

/// Copies the upper triangle by rows to a full symmetric matrix.
#[must_use]
pub fn unpack_upper(cells: &[f64], p: usize) -> Vec<f64> {
    let mut full = vec![0.0; p * p];
    let mut cells = cells.iter();
    for a in 0..p {
        for (c, v) in (a..p).zip(&mut cells) {
            full[a * p + c] = *v;
            full[c * p + a] = *v;
        }
    }
    full
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cells_are_those_of_the_formulas() {
        for p in [1_usize, 2, 5, 9] {
            let number = |k: usize| ((k * 37 + p) % 23) as f64 / 7.0 - 1.5;
            let x: Vec<f64> = (0..p).map(number).collect();
            let d: Vec<f64> = (0..p).map(|k| number(k + 50)).collect();
            let old: Vec<f64> = (0..p * (p + 1) / 2).map(|k| number(k + 90)).collect();
            let prev: Vec<f64> = old.iter().map(|h| h * 0.7 - 0.2).collect();
            let (mut outer, mut shift, mut step) = (old.clone(), old.clone(), old.clone());
            add_outer_product(&mut outer, &x, 0.3);
            add_shift(&mut shift, &d, &x, 0.3);
            add_hessian_step(&mut step, &prev, &d, &x, 0.3, 1.7);
            for (k, (a, c)) in (0..p).flat_map(|a| (a..p).map(move |c| (a, c))).enumerate() {
                let new = if x[a] == 0.0 {
                    old[k]
                } else {
                    old[k] + 0.3 * (x[a] * x[c])
                };
                assert_eq!(outer[k].to_bits(), new.to_bits());
                let new = old[k] + (x[a] * d[c] + x[c] * d[a] + 0.3 * x[a] * x[c]);
                assert_eq!(shift[k].to_bits(), new.to_bits());
                let new = prev[k] + x[a] * d[c] + x[c] * d[a] + 0.3 * x[a] * x[c];
                assert_eq!(step[k].to_bits(), (old[k] + 1.7 * new).to_bits());
            }
        }
    }
}
