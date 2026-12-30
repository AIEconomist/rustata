//! The regressor rows of panels, without the columns that are zero in a whole panel.
//!
//! The few rows of a panel have only a few levels of a factor. A panel adds exact zeros to all cells
//! of a gradient or of a Hessian that belong to another level. A sum that starts at 0.0 is never
//! -0.0, so leaving out these zeros changes no bit.

use crate::estimation::design_rows::DesignRows;
use crate::estimation::ordered_products::{Cells, Products, Table};

/// With fewer columns, there is not much to leave out.
const MANY_COLS: usize = 8;

/// Fewer rows, or fewer values in all rows, are not worth a copy of the cells that they change:
/// with 5 rows, the plain loop is as fast for up to 200 columns, with 10 rows for up to 16.
const FEW_ROWS: usize = 8;
const FEW_VALUES: usize = 200;

/// Up to this size, no product of regressors, coefficients, weights and probabilities overflows.
/// Zero times a number that is not finite is not zero.
const LARGE: f64 = 1e60;

/// The columns in which some row of a panel is not zero, and the rows with these columns only.
pub(crate) struct PanelColumns {
    /// Where the columns and the values of each panel start, and where the last ones end.
    starts: Vec<(usize, usize)>,
    cols: Vec<u32>,
    vals: Vec<f64>,
}

impl PanelColumns {
    /// `None` if that saves less than three quarters of the products of two columns, or if a value
    /// is so large that a product with a zero might matter.
    pub(crate) fn of<'p>(
        x: &DesignRows<'_>,
        p: usize,
        panels: impl Iterator<Item = &'p [usize]>,
    ) -> Option<Self> {
        if p < MANY_COLS {
            return None;
        }
        let row = |i: usize| x.nonzero_row(i, f64::MAX / LARGE);
        let mut found = Self {
            starts: vec![(0, 0)],
            cols: Vec::new(),
            vals: Vec::new(),
        };
        let mut place = vec![usize::MAX; p];
        let (mut all, mut left) = (0, 0);
        for rows in panels {
            let first = found.cols.len();
            for &i in rows {
                for &c in row(i)?.0 {
                    if place[c as usize] == usize::MAX {
                        place[c as usize] = 0;
                        found.cols.push(c);
                    }
                }
            }
            let cols = &mut found.cols[first..];
            cols.sort_unstable();
            for (at, &c) in cols.iter().enumerate() {
                place[c as usize] = at;
            }
            for &i in rows {
                let start = found.vals.len();
                found.vals.resize(start + cols.len(), 0.0);
                let (own, values) = row(i)?;
                for (&c, &v) in own.iter().zip(values) {
                    found.vals[start + place[c as usize]] = v;
                }
            }
            for &c in &*cols {
                place[c as usize] = usize::MAX;
            }
            all += rows.len() * p * p;
            left += rows.len() * cols.len() * cols.len();
            found.starts.push((found.cols.len(), found.vals.len()));
        }
        (4 * left <= all).then_some(found)
    }

    /// The columns of the panel `g` in ascending order, and its rows one after the other.
    pub(crate) fn panel(&self, g: usize) -> (&[u32], &[f64]) {
        let ((cols, vals), end) = (self.starts[g], self.starts[g + 1]);
        (&self.cols[cols..end.0], &self.vals[vals..end.1])
    }
}

/// Whether the products of the coefficients `b` with the zeros that [`PanelColumns`] leaves out are
/// zeros, and all of its other ones are finite.
pub(crate) fn small(b: &[f64]) -> bool {
    b.iter().all(|b| b.abs() <= LARGE)
}

/// `out[a * p + c] += (f_r x_ra) y_rc` for the rows `r`, one after the other, where `x` and `y` have
/// the columns `cols` only, or all of the `p` columns.
pub(crate) fn add_products(
    out: &mut [f64],
    p: usize,
    cols: Option<&[u32]>,
    (x, y): (&[f64], &[f64]),
    f: impl Fn(usize) -> f64 + Copy + Send + Sync,
) {
    let k = cols.map_or(p, <[u32]>::len);
    if k == 0 {
        return;
    }
    let rows = x.len() / k;
    if rows < FEW_ROWS || x.len() < FEW_VALUES {
        for r in 0..rows {
            let y = &y[r * k..][..k];
            for (a, x) in x[r * k..][..k].iter().enumerate() {
                let fx = f(r) * x;
                match cols {
                    None => {
                        let row = out[a * p..][..p].iter_mut();
                        row.zip(y).for_each(|(cell, y)| *cell += fx * y);
                    }
                    Some(cols) => {
                        let row = &mut out[cols[a] as usize * p..][..p];
                        for (&c, y) in cols.iter().zip(y) {
                            row[c as usize] += fx * y;
                        }
                    }
                }
            }
        }
        return;
    }
    let products = Products {
        rows,
        x: Table::rows(x, k),
        f,
        y: Table::rows(y, k),
        cells: Cells::All,
    };
    let Some(cols) = cols else {
        return products.add_to(out, p, 1);
    };
    let mut cells = Vec::with_capacity(k * k);
    for &a in cols {
        let row = &out[a as usize * p..][..p];
        cells.extend(cols.iter().map(|&c| row[c as usize]));
    }
    products.add_to(&mut cells, k, 1);
    for (&a, cells) in cols.iter().zip(cells.chunks_exact(k)) {
        let row = &mut out[a as usize * p..][..p];
        for (&c, cell) in cols.iter().zip(cells) {
            row[c as usize] = *cell;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rows of `p` columns with a value in the first one and in one or two others.
    fn dummies(n: usize, p: usize) -> Vec<f64> {
        let mut x = vec![0.0; n * p];
        for (i, row) in x.chunks_exact_mut(p).enumerate() {
            row[0] = (i as f64 * 0.7).sin();
            row[1 + i * i % 17 % (p - 1)] = 1.0;
            row[1 + i * 7 % (p - 1)] = -0.5;
        }
        x
    }

    #[test]
    fn panels_keep_their_values() {
        let (n, p) = (60, 40);
        let x = dummies(n, p);
        // The rows of a panel do not lie side by side, and one has no row.
        let mut panels: Vec<Vec<usize>> = (0..12)
            .map(|g| (0..n).filter(|i| i % 12 == g).collect())
            .collect();
        panels.insert(3, Vec::new());
        let rows = || panels.iter().map(Vec::as_slice);
        let compact = PanelColumns::of(&DesignRows::nonzero_of(&x, n, p), p, rows()).unwrap();
        for (g, rows) in panels.iter().enumerate() {
            let (cols, vals) = compact.panel(g);
            assert!(cols.is_sorted() && vals.len() == rows.len() * cols.len());
            for (at, &i) in rows.iter().enumerate() {
                let mut row = vec![0.0; p];
                for (&c, v) in cols.iter().zip(&vals[at * cols.len()..]) {
                    row[c as usize] = *v;
                }
                assert_eq!(row, x[i * p..(i + 1) * p]);
            }
        }
        // All rows in one panel have most of the columns.
        let one: Vec<usize> = (0..n).collect();
        let whole = PanelColumns::of(&DesignRows::nonzero_of(&x, n, p), p, [&one[..]].into_iter());
        assert!(whole.is_none());
        // Zero times the square of such a value is not a number.
        let mut large = x.clone();
        large[0] = 1e61;
        assert!(PanelColumns::of(&DesignRows::nonzero_of(&large, n, p), p, rows()).is_none());
        assert!(small(&[1.0, -3e59]) && !small(&[1.0, f64::NAN]) && !small(&[1e61]));
    }

    #[test]
    fn products_of_some_columns_have_the_bits_of_all() {
        // Blocks of rows, and the plain loop for a few of them
        same_products(40);
        same_products(7);
    }

    fn same_products(n: usize) {
        let p = 24;
        let x = dummies(n, p);
        let y: Vec<f64> = x.iter().map(|x| x * 1.7).collect();
        let f = |r: usize| (r as f64 * 1.3).cos();
        let start: Vec<f64> = (0..p * p).map(|i| (i as f64).sin()).collect();
        let mut plain = start.clone();
        for r in 0..n {
            for a in 0..p {
                for c in 0..p {
                    plain[a * p + c] += f(r) * x[r * p + a] * y[r * p + c];
                }
            }
        }
        let used: Vec<u32> = (0..p as u32)
            .filter(|&c| x.iter().skip(c as usize).step_by(p).any(|v| *v != 0.0))
            .collect();
        let of = |all: &[f64]| -> Vec<f64> {
            let rows = all.chunks_exact(p);
            rows.flat_map(|row| used.iter().map(|&c| row[c as usize]))
                .collect()
        };
        for (cols, (x, y)) in [
            (None, (x.clone(), y.clone())),
            (Some(&used[..]), (of(&x), of(&y))),
        ] {
            let mut out = start.clone();
            add_products(&mut out, p, cols, (&x, &y), f);
            let bits = |m: &[f64]| m.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
            assert_eq!(bits(&out), bits(&plain));
        }
    }
}
