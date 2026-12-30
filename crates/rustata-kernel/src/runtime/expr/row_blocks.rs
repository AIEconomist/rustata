//! The values of an expression for many rows, in blocks of up to [`FLAT_BLOCK_LEN`] rows: with one
//! thread and with several, because an expression costs several times as much row by row.

use super::{
    BoundEvalCtx, BoundNumExpr, FLAT_BLOCK_LEN, FlatChunk, FlatOp, PreparedCols, RunningSumState,
};

/// At most [`FLAT_BLOCK_LEN`] rows in ascending order.
pub(crate) enum RowBlock<'a> {
    /// The first row and how many.
    Contig(usize, usize),
    Rows(&'a [usize]),
}

impl RowBlock<'_> {
    pub(crate) fn len(&self) -> usize {
        match self {
            Self::Contig(_, len) => *len,
            Self::Rows(rows) => rows.len(),
        }
    }

    pub(crate) fn places(&self) -> FlatChunk<'_> {
        match *self {
            Self::Contig(start, _) => FlatChunk::Contig(start),
            Self::Rows(rows) => FlatChunk::Rows(rows),
        }
    }
}

/// The rows of a statement that takes most of the rows in a part of the data.
#[derive(Clone, Copy)]
pub(crate) struct DenseRows<'a> {
    pub(crate) first: usize,
    pub(crate) end: usize,
    /// Of all rows, which ones are taken. `None` takes all from `first` to `end`.
    pub(crate) mask: Option<&'a [bool]>,
}

impl DenseRows<'_> {
    pub(crate) fn span(&self) -> usize {
        self.end.saturating_sub(self.first)
    }

    /// Those of the `len` rows from `start` on that are taken. `places` has room for them.
    #[inline]
    pub(crate) fn block<'p>(
        &self,
        start: usize,
        len: usize,
        places: &'p mut [usize; FLAT_BLOCK_LEN],
    ) -> RowBlock<'p> {
        let first = start.max(self.first).min(self.end);
        let end = (start + len).min(self.end).max(first);
        let Some(mask) = self.mask else {
            return RowBlock::Contig(first, end - first);
        };
        let mut taken = 0;
        for (row, &on) in (first..end).zip(&mask[first..end]) {
            places[taken] = row;
            taken += usize::from(on);
        }
        if taken == end - first {
            RowBlock::Contig(first, taken)
        } else {
            RowBlock::Rows(&places[..taken])
        }
    }
}

impl FlatOp {
    fn is_light(self) -> bool {
        matches!(
            self,
            Self::Const(_)
                | Self::Col(_)
                | Self::RowNum
                | Self::NObs
                | Self::ESample
                | Self::Unary(_)
                | Self::Add
                | Self::Sub
                | Self::Mul
                | Self::Eq
                | Self::Ne
                | Self::Lt
                | Self::Le
                | Self::Gt
                | Self::Ge
                | Self::And
                | Self::Or
                | Self::IsMissing
        )
    }
}

impl BoundNumExpr {
    /// Computes the values for `rows` and puts them at the beginning of `values`.
    #[inline]
    pub(crate) fn eval_row_block<'v>(
        &self,
        prep: &PreparedCols<'_>,
        ctx: &BoundEvalCtx<'_>,
        sums: Option<&mut [RunningSumState]>,
        rows: &RowBlock<'_>,
        values: &'v mut [f64; FLAT_BLOCK_LEN],
    ) -> &'v [f64] {
        let values = &mut values[..rows.len()];
        if values.is_empty() {
            return values;
        }
        match (rows, sums) {
            (RowBlock::Contig(start, _), Some(sums)) => {
                self.eval_block_packed_with_sums(prep, ctx, Some(sums), *start, values);
            }
            (RowBlock::Contig(start, _), None) => {
                self.eval_block_packed_prepared(prep, ctx, *start, values);
            }
            (RowBlock::Rows(rows), Some(sums)) => {
                self.eval_rows_packed_with_sums(prep, ctx, Some(sums), rows, values);
            }
            (RowBlock::Rows(rows), None) => {
                self.eval_rows_packed_prepared(prep, ctx, rows, values);
            }
        }
        values
    }

    /// Whether packed values lose nothing, so that they can stand for what [`Self::eval_pure`]
    /// returns. The others may compute a number that is too large for a `double` of Stata: packed
    /// it is missing, but `replace` still has to see that it does not fit into a `byte`.
    pub(crate) fn packed_is_exact(&self) -> bool {
        match self {
            Self::Col(_) | Self::Flat(_) => true,
            Self::Const(value) => value.to_packed_double().to_stata_num() == *value,
            _ => false,
        }
    }

    /// Whether the values cost about as little as it takes to read and write a cell, as in
    /// `y + 0.01 * x`. If they replace what they are computed from, one thread is faster than
    /// several, which have to keep the new values somewhere before they write them.
    pub(crate) fn is_light(&self) -> bool {
        let Self::Flat(prog) = self else {
            return matches!(self, Self::Const(_) | Self::Col(_));
        };
        prog.ops.len() <= 6 && prog.ops.iter().all(|op| op.is_light())
    }

    /// `of(value)` for the `rows` and `elsewhere` for the other rows of `0..n_obs`, computed by
    /// several threads, and how many of the results are `counted`: `elsewhere` never is. `None` if
    /// one thread should do it.
    #[cfg(not(target_arch = "wasm32"))]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn collect_in_parallel<T: Copy + Send + Sync>(
        &self,
        threads: usize,
        prep: &PreparedCols<'_>,
        ctx: &BoundEvalCtx<'_>,
        n_obs: usize,
        rows: DenseRows<'_>,
        elsewhere: T,
        of: impl Fn(f64) -> T + Send + Sync,
        counted: impl Fn(T) -> bool + Send + Sync,
    ) -> Option<(Vec<T>, usize)> {
        if threads <= 1 || rows.span() < crate::parallel::PARALLEL_EXPR_THRESHOLD {
            return None;
        }
        crate::parallel::collect_blocks::<_, _, FLAT_BLOCK_LEN>(
            threads,
            n_obs,
            elsewhere,
            || ([0.0; FLAT_BLOCK_LEN], [0; FLAT_BLOCK_LEN]),
            |(values, places), start, cells| {
                let taken = rows.block(start, cells.len(), places);
                let values = self.eval_row_block(prep, ctx, None, &taken, values);
                match taken {
                    // An empty block may stand behind the last cell.
                    _ if values.is_empty() => 0,
                    RowBlock::Contig(first, len) => {
                        let cells = &mut cells[first - start..][..len];
                        for (cell, &value) in cells.iter_mut().zip(values) {
                            *cell = of(value);
                        }
                        cells.iter().filter(|cell| counted(**cell)).count()
                    }
                    RowBlock::Rows(rows) => {
                        let mut count = 0;
                        for (&row, &value) in rows.iter().zip(values) {
                            let cell = of(value);
                            cells[row - start] = cell;
                            count += usize::from(counted(cell));
                        }
                        count
                    }
                }
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_have_exactly_the_rows_that_are_taken() {
        let mask: Vec<bool> = (0..300)
            .map(|row| (64..128).contains(&row) || row % 7 == 3)
            .collect();
        for (first, end) in [
            (0, 300),
            (10, 290),
            (70, 75),
            (64, 128),
            (100, 100),
            (299, 300),
        ] {
            for mask in [None, Some(mask.as_slice())] {
                let rows = DenseRows { first, end, mask };
                let wanted: Vec<usize> = (first..end)
                    .filter(|&row| mask.is_none_or(|mask| mask[row]))
                    .collect();
                let mut found = Vec::new();
                let mut places = [0; FLAT_BLOCK_LEN];
                for start in (0..300).step_by(FLAT_BLOCK_LEN) {
                    let len = (300 - start).min(FLAT_BLOCK_LEN);
                    match rows.block(start, len, &mut places) {
                        RowBlock::Contig(first, len) => found.extend(first..first + len),
                        RowBlock::Rows(rows) => found.extend(rows),
                    }
                }
                assert_eq!(found, wanted, "{first}..{end}, mask {}", mask.is_some());
            }
        }
    }
}
