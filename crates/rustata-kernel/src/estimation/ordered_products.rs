//! Matrix products whose cells are the sums of a plain loop over the rows, bit for bit.
//!
//! `faer` adds with fused instructions and in blocks, so it rounds differently from the loops of the
//! estimators. Here every cell adds one rounded product after the other in the order of the rows.
//! Only the order of the cells changes: a group of cells that fits into the registers takes a block
//! of rows at once, so that a large matrix does not go through the cache for every row.

use std::ops::Range;

use faer::traits::pulp::bytemuck::{cast_slice, cast_slice_mut};
use faer::traits::pulp::{Arch, Simd, WithSimd};

use crate::estimation::design_rows::balanced_ranges;
use crate::parallel::for_each_task;

/// Rows that a group of cells takes at once: as many as leave their part of `y` in the first cache.
const BLOCK_ROWS: usize = 32;

/// Vectors of cells that stay in registers at once. The processor starts two additions in a cycle
/// and needs four cycles for each, so with fewer it would wait for the last sum of the same cell.
const TILE: usize = 8;

/// With fewer columns than this, the plain loop is as fast.
pub(crate) const FEW_COLS: usize = 6;

/// A matrix in a slice: the entry of row `r` and column `c` is at `r * row + c * col`.
#[derive(Clone, Copy)]
pub(crate) struct Table<'a> {
    data: &'a [f64],
    cols: usize,
    row: usize,
    col: usize,
}

impl<'a> Table<'a> {
    /// Rows of `cols` entries, one after the other.
    pub(crate) fn rows(data: &'a [f64], cols: usize) -> Self {
        Self {
            data,
            cols,
            row: cols,
            col: 1,
        }
    }

    /// Row `r`, copied to `buffer` if it is not in one piece.
    #[inline(always)]
    fn at<'s>(&self, r: usize, buffer: &'s mut [f64]) -> &'s [f64]
    where
        'a: 's,
    {
        let row = &self.data[r * self.row..];
        if self.col == 1 {
            return &row[..self.cols];
        }
        let buffer = &mut buffer[..self.cols];
        for (to, from) in buffer.iter_mut().zip(row.iter().step_by(self.col)) {
            *to = *from;
        }
        buffer
    }

    /// The transpose of `rows` rows of `cols` entries.
    pub(crate) fn transposed(data: &'a [f64], rows: usize, cols: usize) -> Self {
        Self {
            data,
            cols: rows,
            row: 1,
            col: cols,
        }
    }
}

/// The cells of a product to compute, by row `a` and column `c`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cells {
    All,
    /// `c <= a`
    Lower,
    /// `c >= a`
    Upper,
}

impl Cells {
    /// The columns to compute in row `a`, of `cols`.
    pub(crate) fn columns(self, a: usize, cols: usize) -> Range<usize> {
        match self {
            Self::All => 0..cols,
            Self::Lower => 0..cols.min(a + 1),
            Self::Upper => a.min(cols)..cols,
        }
    }
}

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
        if self.rows == 0 || self.x.cols == 0 || self.y.cols == 0 {
            return;
        }
        if self.y.cols < FEW_COLS {
            let cols = self.y.cols;
            // One loop for each kind, so that the compiler knows the columns.
            return match self.cells {
                Cells::All => self.add_plainly(out, stride, |_| 0..cols),
                Cells::Lower => self.add_plainly(out, stride, |a| 0..cols.min(a + 1)),
                Cells::Upper => self.add_plainly(out, stride, |a| a.min(cols)..cols),
            };
        }
        // About a millisecond of work, which is worth a second thread.
        let few = self.rows * self.x.cols * self.y.cols < 5_000_000;
        let cost = |a| self.cells.columns(a, self.y.cols).len() + 1;
        let cost: Vec<usize> = (0..self.x.cols).map(cost).collect();
        let ranges = balanced_ranges(&cost, if few { 1 } else { threads });
        let mut left = out;
        let mut tasks = Vec::with_capacity(ranges.len());
        for a in ranges {
            let (out, rest) = left.split_at_mut((a.len() * stride).min(left.len()));
            left = rest;
            tasks.push(Task {
                products: self,
                a,
                out,
                stride,
            });
        }
        for_each_task(threads, tasks, |task| Arch::new().dispatch(task));
    }
}

impl<F: Fn(usize) -> f64> Products<'_, F> {
    #[inline(always)]
    fn add_plainly(self, out: &mut [f64], stride: usize, columns: impl Fn(usize) -> Range<usize>) {
        let (x, y) = (self.x, self.y);
        let (mut x_row, mut y_row) = (vec![0.0; x.cols], [0.0; FEW_COLS]);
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

/// The rows `a` of the product.
struct Task<'a, F> {
    products: Products<'a, F>,
    a: Range<usize>,
    out: &'a mut [f64],
    stride: usize,
}

/// Adds up `R` rows of the product at `C` vectors of cells, which stay in registers. A row of `sums`
/// and of `y` has `width` vectors, a row of `factors` has `tiled` numbers.
#[inline(always)]
fn add_tile<S: Simd, const R: usize, const C: usize>(
    simd: S,
    (factors, tiled): (&[f64], usize),
    y: &[S::f64s],
    sums: &mut [S::f64s],
    width: usize,
) {
    let mut now = [[simd.splat_f64s(0.0); C]; R];
    for (now, sums) in now.iter_mut().zip(sums.chunks(width)) {
        now.copy_from_slice(&sums[..C]);
    }
    for (f, y) in factors.chunks(tiled).zip(y.chunks(width)) {
        let f: &[f64; R] = f.first_chunk().expect("R rows are left");
        let y: &[S::f64s; C] = y.first_chunk().expect("C vectors are left");
        for (now, &f) in now.iter_mut().zip(f) {
            let f = simd.splat_f64s(f);
            for (now, &y) in now.iter_mut().zip(y) {
                *now = simd.add_f64s(*now, simd.mul_f64s(f, y));
            }
        }
    }
    for (now, sums) in now.iter().zip(sums.chunks_mut(width)) {
        sums[..C].copy_from_slice(now);
    }
}

/// `WithSimd` selects the instruction set that everything inlined here is compiled for.
impl<F: Fn(usize) -> f64> WithSimd for Task<'_, F> {
    type Output = ();

    #[inline(always)]
    fn with_simd<S: Simd>(self, simd: S) {
        let Products { x, y, cells, .. } = self.products;
        // The cells and a block of `y`. Their rows are filled up to whole vectors, and there are
        // rows of cells for whole tiles.
        let width = y.cols.div_ceil(S::F64_LANES);
        let filled = width * S::F64_LANES;
        let tiled = self.a.len().next_multiple_of(TILE);
        let mut sums = vec![simd.splat_f64s(0.0); tiled * width];
        let block_rows = BLOCK_ROWS.min(self.products.rows);
        let mut block = vec![simd.splat_f64s(0.0); block_rows * width];
        // `f_r x_ra` for a block of rows.
        let mut factors = vec![0.0; block_rows * tiled];
        for (k, out) in self.out.chunks(self.stride).take(self.a.len()).enumerate() {
            let sums = &mut cast_slice_mut(&mut sums)[k * filled..];
            let columns = cells.columns(self.a.start + k, y.cols);
            sums[columns.clone()].copy_from_slice(&out[columns]);
        }

        for start in (0..self.products.rows).step_by(BLOCK_ROWS) {
            let rows = BLOCK_ROWS.min(self.products.rows - start);
            let values: &mut [f64] = cast_slice_mut(&mut block);
            for (k, row) in values.chunks_exact_mut(filled).take(rows).enumerate() {
                let from = &y.data[(start + k) * y.row..];
                if y.col == 1 {
                    row[..y.cols].copy_from_slice(&from[..y.cols]);
                } else {
                    for (v, from) in row[..y.cols].iter_mut().zip(from.iter().step_by(y.col)) {
                        *v = *from;
                    }
                }
            }
            let factors = &mut factors[..rows * tiled];
            for (k, row) in factors.chunks_exact_mut(tiled).enumerate() {
                let row = &mut row[..self.a.len()];
                let f = (self.products.f)(start + k);
                let from = &x.data[(start + k) * x.row + self.a.start * x.col..];
                if x.col == 1 {
                    row.iter_mut().zip(from).for_each(|(to, x)| *to = f * x);
                } else {
                    let from = from.iter().step_by(x.col);
                    row.iter_mut().zip(from).for_each(|(to, x)| *to = f * x);
                }
            }

            let mut at = 0;
            while at < width {
                let vectors = match width - at {
                    8.. => 8,
                    4.. => 4,
                    2.. => 2,
                    _ => 1,
                };
                let here = at * S::F64_LANES..(at + vectors) * S::F64_LANES;
                for k in (0..self.a.len()).step_by(TILE / vectors) {
                    let first = self.a.start + k;
                    let last = self.a.end.min(first + TILE / vectors) - 1;
                    if cells.columns(first, y.cols).start >= here.end
                        || cells.columns(last, y.cols).end <= here.start
                    {
                        continue;
                    }
                    let factors = (&factors[k..], tiled);
                    let (y, sums) = (&block[at..], &mut sums[k * width + at..]);
                    match vectors {
                        8 => add_tile::<S, 1, 8>(simd, factors, y, sums, width),
                        4 => add_tile::<S, 2, 4>(simd, factors, y, sums, width),
                        2 => add_tile::<S, 4, 2>(simd, factors, y, sums, width),
                        _ => add_tile::<S, 8, 1>(simd, factors, y, sums, width),
                    }
                }
                at += vectors;
            }
        }

        let sums: &[f64] = cast_slice(&sums);
        let rows = self.out.chunks_mut(self.stride).zip(sums.chunks(filled));
        for (k, (out, sums)) in rows.take(self.a.len()).enumerate() {
            let columns = cells.columns(self.a.start + k, y.cols);
            out[columns.clone()].copy_from_slice(&sums[columns]);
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
