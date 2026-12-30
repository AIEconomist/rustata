//! Matrix products whose cells are the sums of a plain loop over the rows, bit for bit.
//!
//! `faer` adds with fused instructions and in blocks, so it rounds differently from the loops of the
//! estimators. Here every cell adds one rounded product after the other in the order of the rows.
//! Only the order of the cells changes: a group of cells that fits into the registers takes a block
//! of rows at once, so that a large matrix does not go through the cache for every row.

use std::ops::Range;

use rustata_mata::ordered_products::RowRange;
pub(crate) use rustata_mata::ordered_products::{Cells, Table};

use crate::estimation::design_rows::balanced_ranges;
use crate::parallel::for_each_task;

/// With fewer columns than this, the plain loop is as fast.
pub(crate) const FEW_COLS: usize = 6;

/// `out[a * stride + c] += (f_r x_ra) y_rc` for `r` in `0..rows`, one after the other.
#[derive(Clone, Copy)]
pub(crate) struct Products<'a, F> {
    pub(crate) rows: usize,
    pub(crate) x: Table<'a>,
    pub(crate) f: F,
    pub(crate) y: Table<'a>,
    pub(crate) cells: Cells,
}

impl<F: Fn(usize) -> f64 + Copy + Send + Sync> Products<'_, F> {
    pub(crate) fn add_to(self, out: &mut [f64], stride: usize, threads: usize) {
        let (x_cols, y_cols) = (self.x.cols(), self.y.cols());
        if self.rows == 0 || x_cols == 0 || y_cols == 0 {
            return;
        }
        if y_cols < FEW_COLS {
            let cols = y_cols;
            // One loop for each kind, so that the compiler knows the columns.
            return match self.cells {
                Cells::All => self.add_plainly(out, stride, |_| 0..cols),
                Cells::Lower => self.add_plainly(out, stride, |a| 0..cols.min(a + 1)),
                Cells::Upper => self.add_plainly(out, stride, |a| a.min(cols)..cols),
            };
        }
        // About a millisecond of work, which is worth a second thread.
        let few = self.rows * x_cols * y_cols < 5_000_000;
        let cost = |a| self.cells.columns(a, y_cols).len() + 1;
        let cost: Vec<usize> = (0..x_cols).map(cost).collect();
        let ranges = balanced_ranges(&cost, if few { 1 } else { threads });
        let f = |first: usize, out: &mut [f64]| {
            out.iter_mut()
                .zip(first..)
                .for_each(|(out, r)| *out = (self.f)(r));
        };
        let mut left = out;
        let mut tasks = Vec::with_capacity(ranges.len());
        for a in ranges {
            let (out, rest) = left.split_at_mut((a.len() * stride).min(left.len()));
            left = rest;
            tasks.push(RowRange {
                rows: self.rows,
                x: self.x,
                f: &f,
                y: self.y,
                cells: self.cells,
                a,
                out,
                stride,
            });
        }
        for_each_task(threads, tasks, RowRange::add);
    }
}

impl<F: Fn(usize) -> f64> Products<'_, F> {
    #[inline(always)]
    fn add_plainly(self, out: &mut [f64], stride: usize, columns: impl Fn(usize) -> Range<usize>) {
        let (x, y) = (self.x, self.y);
        let (mut x_row, mut y_row) = (vec![0.0; x.cols()], [0.0; FEW_COLS]);
        for r in 0..self.rows {
            let (f, x, y) = ((self.f)(r), x.at(r, &mut x_row), y.at(r, &mut y_row));
            for ((a, x), out) in x.iter().enumerate().zip(out.chunks_mut(stride)) {
                let fx = f * x;
                let columns = columns(a);
                let out = out[columns.clone()].iter_mut();
                out.zip(&y[columns]).for_each(|(out, y)| *out += fx * y);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_cell_has_the_bits_of_the_plain_loop() {
        let value = |i: usize| ((i * i % 9973) as f64 * 0.377).sin() * 10f64.powi(i as i32 % 7 - 3);
        // Few columns, fewer and more rows than a block, all widths of the groups of cells, work for
        // two threads.
        let shapes = [
            (1, 1, 1),
            (40, 3, 5),
            (40, 5, 3),
            (5, 3, 8),
            (32, 7, 15),
            (70, 12, 90),
            (1500, 60, 61),
        ];
        for (rows, x_cols, y_cols) in shapes {
            let x: Vec<f64> = (0..rows * x_cols).map(value).collect();
            let y: Vec<f64> = (0..rows * y_cols).map(|i| value(3 * i + 1)).collect();
            let turned: Vec<f64> = (0..x_cols)
                .flat_map(|a| x.iter().skip(a).step_by(x_cols).copied())
                .collect();
            let stride = y_cols + 2;
            let start: Vec<f64> = (0..x_cols * stride).map(value).collect();
            for cells in [Cells::All, Cells::Lower, Cells::Upper] {
                let mut old = start.clone();
                for r in 0..rows {
                    for a in 0..x_cols {
                        for c in cells.columns(a, y_cols) {
                            old[a * stride + c] += value(r) * x[r * x_cols + a] * y[r * y_cols + c];
                        }
                    }
                }
                let tables = [
                    Table::rows(&x, x_cols),
                    Table::transposed(&turned, x_cols, rows),
                ];
                for (x, threads) in tables.into_iter().zip([1, 3]) {
                    let mut new = start.clone();
                    let products = Products {
                        rows,
                        x,
                        f: value,
                        y: Table::rows(&y, y_cols),
                        cells,
                    };
                    products.add_to(&mut new, stride, threads);
                    let same = old
                        .iter()
                        .zip(&new)
                        .all(|(a, b)| a.to_bits() == b.to_bits());
                    assert!(same, "{rows} rows, {x_cols} x {y_cols} cells, {cells:?}");
                }
            }
        }
    }
}
