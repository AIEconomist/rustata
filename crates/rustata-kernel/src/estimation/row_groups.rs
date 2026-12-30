//! Robust variances of a design with many dummies, from groups of rows with the same dummies.
//!
//! `vce(robust)` is the sum of `m^2 (B z)(B z)'` over the rows `z` of the design, where `m` is the
//! residual times the weight and `B` is `(X'WX)^-1`. `B z` has no zeros even if `z` has little else,
//! so with 1,000 dummies every row costs millions of operations. But the rows with the same dummies
//! differ only in a few other columns. Householder reflections, which do not change the sum, turn
//! the rows `m z` of such a group into one row that has everything they share, and rows that are zero
//! except in the other columns. The latter are pooled over all groups, and a QR makes a small triangle
//! of them. [`RowGroups::reduced_rows`] are these few rows: their sum of products is the one of
//! all rows `m z`. As no sum of products is formed on the way, an ill-conditioned design loses no
//! digits in this. `B` is then applied to these rows with more digits than a number has, because the
//! errors of this step are no longer averaged over all rows of the data.
//!
//! `vce(hc2)` and `vce(hc3)` also need `z' B z` of every row, which splits the same way.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};

use faer::linalg::matmul::matmul;
use faer::{Accum, Mat, Par};

use super::design_column::{ColumnRef, DesignColumn, for_each_listed};
use super::gram::clear_upper_avx_state;
use super::product_factor::{Double, MIN_LISTED, combine, has_fused_instructions};
use crate::dataset::FxBuildHasher;
use crate::parallel::for_each_task;
use crate::session::{CancelToken, SessionError};

/// Below this number of rows times columns squared the sum over all rows takes about 0.1 seconds.
const MIN_WORK: f64 = 1e9;
/// The groups must save this factor by the estimate of [`RowGroups::find`].
const MIN_GAIN: f64 = 3.0;
/// Every term needs memory for all rows.
const MAX_TERMS: usize = 16;
const BLOCK_ROWS: usize = 256;
const TASK_ROWS: usize = 16_384;
const NO_CELL: u32 = u32::MAX;

/// The columns `cols[j]`, less `pivots[j]` and `means[j]` if there is a constant, which is last.
#[derive(Clone, Copy)]
pub(super) struct Design<'a> {
    pub(super) cols: &'a [ColumnRef<'a>],
    pub(super) shifts: Option<(&'a [f64], &'a [f64])>,
}

impl Design<'_> {
    fn shifted(&self, slot: usize, value: f64) -> f64 {
        match self.shifts {
            Some((pivots, means)) => (value - pivots[slot]) - means[slot],
            None => value,
        }
    }

    fn width(&self) -> usize {
        self.cols.len() + usize::from(self.shifts.is_some())
    }
}

/// Columns of the design that never share a row: as a rule the cells of a factor term.
struct Term {
    /// The columns of the cells.
    slots: Vec<usize>,
    cell_of_row: Vec<u32>,
    /// The value of a row in the column of its cell; empty if all of them are 1.
    value_of_row: Vec<f64>,
}

impl Term {
    fn value(&self, row: usize) -> f64 {
        self.value_of_row.get(row).copied().unwrap_or(1.0)
    }

    /// The column in which a row has a value.
    fn slot_of(&self, row: usize) -> Option<usize> {
        self.slots.get(self.cell_of_row[row] as usize).copied()
    }

    /// The terms, and the columns that are in none. `None` if there are too many terms.
    fn all(cols: &[ColumnRef<'_>], n_rows: usize) -> Option<(Vec<Self>, Vec<usize>)> {
        let (mut terms, mut stored) = (Vec::<Self>::new(), Vec::new());
        for (slot, col) in cols.iter().enumerate() {
            let Some((rows, values)) = col.listed(0, n_rows) else {
                stored.push(slot);
                continue;
            };
            let fits = |term: &Self| {
                let mut cells = rows.iter().map(|&row| term.cell_of_row[row as usize]);
                cells.all(|cell| cell == NO_CELL)
            };
            if !terms.last().is_some_and(fits) {
                if terms.len() == MAX_TERMS {
                    return None;
                }
                terms.push(Self {
                    slots: Vec::new(),
                    cell_of_row: vec![NO_CELL; n_rows],
                    value_of_row: Vec::new(),
                });
            }
            let term = terms.last_mut().expect("just added");
            let cell = term.slots.len() as u32;
            term.slots.push(slot);
            if !values.is_empty() && term.value_of_row.is_empty() {
                term.value_of_row = vec![1.0; n_rows];
            }
            for_each_listed(rows, values, |row, value| {
                term.cell_of_row[row] = cell;
                if let Some(place) = term.value_of_row.get_mut(row) {
                    *place = value;
                }
            });
        }
        Some((terms, stored))
    }
}

/// Which rows are in which group.
struct Grouping {
    group_of_row: Vec<u32>,
    n_groups: usize,
}

impl Grouping {
    /// Splits the groups by the cells of `term`.
    fn split(&self, term: &Term) -> Self {
        let n_cells = term.slots.len() + 1;
        let size = self.n_groups as u64 * n_cells as u64;
        // The dummies and the slopes of thousands of firms have millions of pairs of cells, but the same
        // groups. So a table is only for few pairs.
        let mut table = Vec::new();
        let mut map = HashMap::<u64, u32, FxBuildHasher>::default();
        if size <= 4 * self.group_of_row.len() as u64 {
            table = vec![NO_CELL; size as usize];
        }
        let mut n_groups = 0;
        let cells = self.group_of_row.iter().zip(&term.cell_of_row);
        let group_of_row = cells
            .map(|(&group, &cell)| {
                let pair =
                    u64::from(group) * n_cells as u64 + u64::from(cell).min(n_cells as u64 - 1);
                let number = match table.get_mut(pair as usize) {
                    Some(number) => number,
                    None => map.entry(pair).or_insert(NO_CELL),
                };
                if *number == NO_CELL {
                    *number = n_groups;
                    n_groups += 1;
                }
                *number
            })
            .collect();
        Self {
            group_of_row,
            n_groups: n_groups as usize,
        }
    }
}

/// A column in which the rows of a group differ.
#[derive(Clone, Copy)]
enum Loose {
    Stored,
    /// The column of a cell of a loose term.
    Cell(usize, u32),
}

/// A point in the middle of the rows of a group.
struct Center {
    /// The columns in which the rows differ: one for every shared term with values (`None` if the
    /// group has no such column, as the base of a factor), and the loose columns.
    slots: Vec<Option<usize>>,
    /// The weighted means of these columns of the design, or almost, but exact if a column is the
    /// same in all rows.
    values: Vec<f64>,
}

impl Center {
    fn columns(&self) -> impl Iterator<Item = (usize, f64)> {
        let columns = self.slots.iter().zip(&self.values);
        columns.filter_map(|(&slot, &value)| Some((slot?, value)))
    }
}

/// The rows of a design in groups that have the same dummies.
pub(super) struct RowGroups<'a> {
    design: Design<'a>,
    /// All rows of a group are in the same cell of these terms.
    shared: Vec<Term>,
    loose_terms: Vec<Term>,
    loose: Vec<(usize, Loose)>,
    /// The rows of group `g` are `rows[starts[g]..starts[g + 1]]`.
    rows: Vec<u32>,
    starts: Vec<usize>,
}

impl<'a> RowGroups<'a> {
    /// `None` if the sum over all rows is not much more work.
    pub(super) fn find(design: Design<'a>) -> Option<Self> {
        Self::find_from(design, MIN_WORK, MIN_GAIN)
    }

    fn find_from(design: Design<'a>, min_work: f64, min_gain: f64) -> Option<Self> {
        let n_rows = design.cols.first()?.n_rows();
        let width = design.width() as f64;
        let is_list = |col: &ColumnRef<'_>| col.listed(0, 0).is_some();
        if n_rows as f64 * width * width < min_work || !design.cols.iter().any(is_list) {
            return None;
        }
        let (mut terms, stored) = Term::all(design.cols, n_rows)?;
        terms.sort_by_key(|term| std::cmp::Reverse(term.slots.len()));

        // Split by a term if that makes the whole less work. `lead` is the number of rows that
        // remain of a group, `loose` the number of columns in which its rows differ.
        let work = |n_groups: usize, lead: usize, loose: usize| {
            let (lead, loose) = (lead as f64, loose as f64);
            let reflections = 4.0 * lead * (lead + loose) + 3.0 * loose * loose;
            3.0 * (n_groups as f64 * lead + loose) * width * width
                + n_rows as f64 * (reflections + 50.0 * (lead + loose))
        };
        let mut groups = Grouping {
            group_of_row: vec![0; n_rows],
            n_groups: 1,
        };
        let mut lead = 1;
        let mut n_loose = design.cols.len();
        let mut best = f64::INFINITY;
        let (mut shared, mut loose_terms) = (Vec::new(), Vec::new());
        for term in terms {
            let lead_then = lead + usize::from(!term.value_of_row.is_empty());
            let loose_then = n_loose - term.slots.len();
            let then = groups.split(&term);
            let work_then = work(then.n_groups, lead_then, loose_then);
            if work_then < best {
                (best, groups, lead, n_loose) = (work_then, then, lead_then, loose_then);
                shared.push(term);
            } else {
                loose_terms.push(term);
            }
        }
        if best * min_gain > 3.0 * n_rows as f64 * width * width {
            return None;
        }

        let mut starts = vec![0; groups.n_groups + 1];
        for &group in &groups.group_of_row {
            starts[group as usize + 1] += 1;
        }
        for group in 0..groups.n_groups {
            starts[group + 1] += starts[group];
        }
        let mut next = starts.clone();
        let mut rows = vec![0; n_rows];
        for (row, &group) in groups.group_of_row.iter().enumerate() {
            let place = &mut next[group as usize];
            rows[*place] = row as u32;
            *place += 1;
        }
        let cells = loose_terms.iter().enumerate().flat_map(|(t, term)| {
            let slots = term.slots.iter().zip(0..);
            slots.map(move |(&slot, cell)| (slot, Loose::Cell(t, cell)))
        });
        let stored = stored.into_iter().map(|slot| (slot, Loose::Stored));
        let loose = cells.chain(stored).collect();
        Some(Self {
            design,
            shared,
            loose_terms,
            loose,
            rows,
            starts,
        })
    }

    fn n_groups(&self) -> usize {
        self.starts.len() - 1
    }

    fn group(&self, group: usize) -> &[u32] {
        &self.rows[self.starts[group]..self.starts[group + 1]]
    }

    /// The shared terms with values: a group may have a column with such values from each.
    fn slopes(&self) -> impl Iterator<Item = &Term> {
        let with_values = |term: &&Term| !term.value_of_row.is_empty();
        self.shared.iter().filter(with_values)
    }

    /// The center of a group, with weights of `size`. It is summed up from the row with the largest
    /// weight: the values of a row with next to no weight may be so large that the others vanish
    /// beside them.
    fn center(&self, rows: &[u32], size: impl Fn(usize) -> f64) -> Center {
        let mut largest = (rows[0], size(rows[0] as usize));
        for &row in &rows[1..] {
            let size = size(row as usize);
            if size > largest.1 {
                largest = (row, size);
            }
        }
        let slopes = self.slopes().map(|term| term.slot_of(rows[0] as usize));
        let loose = self.loose.iter().map(|&(slot, _)| Some(slot));
        let slots: Vec<_> = slopes.chain(loose).collect();
        let mut sums = vec![0.0; slots.len()];
        let mut total = 0.0;
        let mut center = Center {
            values: sums.clone(),
            slots,
        };
        let mut from = sums.clone();
        self.write_differences(&[largest.0], &center, |_| 1.0, &mut from);
        center.values = from;
        for rows in rows.chunks(BLOCK_ROWS) {
            total += rows.iter().map(|&row| size(row as usize)).sum::<f64>();
            let mut differences = vec![0.0; rows.len() * sums.len()];
            self.write_differences(rows, &center, &size, &mut differences);
            for (sum, column) in sums.iter_mut().zip(differences.chunks_exact(rows.len())) {
                *sum += column.iter().sum::<f64>();
            }
        }
        if total > 0.0 {
            for (value, sum) in center.values.iter_mut().zip(sums) {
                *value += sum / total;
            }
        }
        center
    }

    /// Runs of groups with about [`TASK_ROWS`] rows.
    fn tasks(&self) -> Vec<Range<usize>> {
        let mut tasks = Vec::new();
        let mut from = 0;
        for past in 1..=self.n_groups() {
            let n_rows = self.starts[past] - self.starts[from];
            if n_rows >= TASK_ROWS || past == self.n_groups() {
                tasks.push(from..past);
                from = past;
            }
        }
        tasks
    }

    /// The design at the center of a group with the row `row`, without the constant, times `factor`.
    fn write_center(&self, row: usize, center: &Center, factor: f64, out: &mut [f64]) {
        for term in self.shared.iter().chain(&self.loose_terms) {
            for &slot in &term.slots {
                out[slot] = factor * self.design.shifted(slot, 0.0);
            }
            if let Some(slot) = term.slot_of(row) {
                out[slot] = factor * self.design.shifted(slot, term.value(row));
            }
        }
        for (slot, value) in center.columns() {
            out[slot] = factor * value;
        }
    }

    /// The differences of `rows` from the center of their group, times `factor` of the row, by
    /// column in the order of the center.
    fn write_differences(
        &self,
        rows: &[u32],
        center: &Center,
        factor: impl Fn(usize) -> f64,
        out: &mut [f64],
    ) {
        let columns = center.slots.iter().zip(&center.values);
        let mut columns = columns.zip(out.chunks_exact_mut(rows.len()));
        let mut write = |value: &dyn Fn(usize) -> f64| {
            let ((slot, center), out) = columns.next().expect("a column for every difference");
            let Some(slot) = *slot else {
                return out.fill(0.0);
            };
            for (o, &row) in out.iter_mut().zip(rows) {
                let row = row as usize;
                *o = factor(row) * (self.design.shifted(slot, value(row)) - center);
            }
        };
        for term in self.slopes() {
            write(&|row| term.value(row));
        }
        for &(slot, loose) in &self.loose {
            match loose {
                Loose::Stored => {
                    let col = self.design.cols[slot].whole();
                    write(&|row| col[row]);
                }
                Loose::Cell(term, cell) => {
                    let term = &self.loose_terms[term];
                    write(&|row| match term.cell_of_row[row] == cell {
                        true => term.value(row),
                        false => 0.0,
                    });
                }
            }
        }
    }

    /// Rows with the same sum of products as `m[i] z[i]` over all rows `z[i]` of the design, one
    /// after the other. `None` if these numbers or their squares are too large or too small for a
    /// number.
    pub(super) fn reduced_rows(
        &self,
        m: &[f64],
        threads: usize,
        cancel: &CancelToken,
    ) -> Result<Option<Vec<f64>>, SessionError> {
        let lead = 1 + self.slopes().count();
        let width = lead + self.loose.len();
        let row_len = self.design.width();
        let mut out = vec![0.0; self.n_groups() * lead * row_len];
        let ranges = self.tasks();
        let mut triangles = vec![Mat::<f64>::new(); ranges.len()];

        let mut tasks = Vec::with_capacity(ranges.len());
        let mut left = &mut out[..];
        for (groups, triangle) in ranges.into_iter().zip(&mut triangles) {
            let (these, rest) = left.split_at_mut(groups.len() * lead * row_len);
            left = rest;
            tasks.push((groups, these, triangle));
        }
        let out_of_range = AtomicBool::new(false);
        for_each_task(threads, tasks, |(groups, out, triangle)| {
            let mut pool = Pool::new(self.loose.len());
            let mut block = vec![0.0; BLOCK_ROWS * width];
            for (group, out) in groups.zip(out.chunks_exact_mut(lead * row_len)) {
                if cancel.is_cancelled() {
                    return;
                }
                let rows = self.group(group);
                let center = self.center(rows, |row| m[row] * m[row]);
                // What remains of the group: rows of `m` and the differences.
                let mut top = vec![0.0; lead * width];
                for rows in rows.chunks(BLOCK_ROWS) {
                    let block = &mut block[..rows.len() * width];
                    let (first, differences) = block.split_at_mut(rows.len());
                    for (f, &row) in first.iter_mut().zip(rows) {
                        *f = m[row as usize];
                    }
                    self.write_differences(rows, &center, |row| m[row], differences);
                    if !eliminate(&mut top, block, lead, width) {
                        return out_of_range.store(true, Ordering::Relaxed);
                    }
                    pool.add(&block[lead * rows.len()..], rows.len());
                }

                self.write_center(rows[0] as usize, &center, top[0], out);
                if self.design.shifts.is_some() {
                    out[row_len - 1] = top[0];
                }
                let tops = top.chunks_exact(width);
                for (out, top) in out.chunks_exact_mut(row_len).zip(tops) {
                    for (slot, difference) in center.slots.iter().zip(&top[1..]) {
                        if let Some(slot) = *slot {
                            out[slot] += difference;
                        }
                    }
                }
            }
            *triangle = pool.triangle();
        });
        if cancel.is_cancelled() {
            return Err(SessionError::interrupted());
        }
        if out_of_range.into_inner() {
            return Ok(None);
        }

        let mut pool = Pool::new(self.loose.len());
        for triangle in &triangles {
            for r in 0..triangle.nrows() {
                let row: Vec<f64> = triangle.row(r).iter().copied().collect();
                pool.add(&row, 1);
            }
        }
        let triangle = pool.triangle();
        let from_groups = out.len();
        out.resize(from_groups + triangle.nrows() * row_len, 0.0);
        for (r, out) in out[from_groups..].chunks_exact_mut(row_len).enumerate() {
            for (&(slot, _), &value) in self.loose.iter().zip(triangle.row(r).iter()) {
                out[slot] = value;
            }
        }
        Ok(out.iter().all(|value| value.is_finite()).then_some(out))
    }

    /// `z' B z` of every row `z` of the design without the constant, plus `constant`. `b` is `B`.
    /// `None` if one of them, or a number on the way, is too large for a number.
    pub(super) fn leverages(
        &self,
        b: &Mat<f64>,
        constant: f64,
        weights: Option<&[f64]>,
        threads: usize,
        cancel: &CancelToken,
    ) -> Result<Option<Vec<f64>>, SessionError> {
        let n_cols = self.design.cols.len();
        // In the order of `self.rows`.
        let mut ordered = vec![0.0; self.rows.len()];
        let mut tasks = Vec::new();
        let mut left = &mut ordered[..];
        for groups in self.tasks() {
            // The products of the centers with `B` are computed for a few groups at a time.
            for from in groups.clone().step_by(BLOCK_ROWS) {
                let groups = from..(from + BLOCK_ROWS).min(groups.end);
                let n_rows = self.starts[groups.end] - self.starts[groups.start];
                let (these, rest) = left.split_at_mut(n_rows);
                left = rest;
                tasks.push((groups, these));
            }
        }
        for_each_task(threads, tasks, |(groups, mut out)| {
            if cancel.is_cancelled() {
                return;
            }
            let weight = |row: usize| weights.map_or(1.0, |weights| weights[row]);
            let mut z = Mat::<f64>::zeros(n_cols, groups.len());
            let mut centers = Vec::with_capacity(groups.len());
            for (g, group) in groups.clone().enumerate() {
                let rows = self.group(group);
                let center = self.center(rows, weight);
                self.write_center(rows[0] as usize, &center, 1.0, z.col_as_slice_mut(g));
                centers.push(center);
            }
            let mut bz = Mat::<f64>::zeros(n_cols, groups.len());
            matmul(bz.as_mut(), Accum::Replace, b, &z, 1.0, Par::Seq);
            clear_upper_avx_state();

            for (g, (group, center)) in groups.zip(centers).enumerate() {
                let (z, bz) = (z.col_as_slice(g), bz.col_as_slice(g));
                let at_center = constant + dot(z, bz);
                let slots = &center.slots;
                let of_slots = Mat::from_fn(slots.len(), slots.len(), |r, c| {
                    match (slots[r], slots[c]) {
                        (Some(r), Some(c)) => b[(r, c)],
                        _ => 0.0,
                    }
                });
                for rows in self.group(group).chunks(BLOCK_ROWS) {
                    let (these, rest) = std::mem::take(&mut out).split_at_mut(rows.len());
                    out = rest;
                    these.fill(at_center);
                    let mut d = vec![0.0; rows.len() * slots.len()];
                    self.write_differences(rows, &center, |_| 1.0, &mut d);
                    let d = faer::MatRef::from_column_major_slice(&d, rows.len(), slots.len());
                    let mut db = Mat::<f64>::zeros(rows.len(), slots.len());
                    matmul(db.as_mut(), Accum::Replace, d, &of_slots, 1.0, Par::Seq);
                    clear_upper_avx_state();
                    for (c, slot) in slots.iter().enumerate() {
                        let Some(slot) = *slot else { continue };
                        for (r, h) in these.iter_mut().enumerate() {
                            *h += d[(r, c)] * (2.0 * bz[slot] + db[(r, c)]);
                        }
                    }
                }
            }
        });
        if cancel.is_cancelled() {
            return Err(SessionError::interrupted());
        }
        if !ordered.iter().all(|h| h.is_finite()) {
            return Ok(None);
        }
        let mut leverages = vec![0.0; ordered.len()];
        for (&row, h) in self.rows.iter().zip(ordered) {
            leverages[row as usize] = h;
        }
        Ok(Some(leverages))
    }
}

/// Products of a symmetric `B` with rows of [`RowGroups::reduced_rows`] that have few places of their
/// own, as those of a design with thousands of dummies.
///
/// Where a row has no value, it has what the means take off, times the row's multiplier `c`. So
/// `z = c s + d`, where `s` is the same for all rows and `d` has few places, and `B z` is `c (B s)` and
/// a few columns of `B`. The sums have twice the digits of a number, so that nothing is lost if their
/// terms cancel, unless those of `B s` are huge (see [`Self::find`]). Taking `c s` for its rounded
/// values in `z` moves the row closer to the exact one.
pub(super) struct FewPlaces<'b> {
    b: &'b Mat<f64>,
    shift: Vec<f64>,
    /// `B` times the shift, in two parts.
    of_shift: (Vec<f64>, Vec<f64>),
    zeros: Vec<f64>,
}

impl<'b> FewPlaces<'b> {
    /// `None` if the rows of the design have many places of their own, or if it has few dummies.
    ///
    /// A term `B_ij s_j` is at most `sqrt(B_ii)` times `sqrt(B_jj s_j^2)`, and the first is about what
    /// matters in place `i` of the products. A column where the second is large would take off most of
    /// `B s` again, so it stays out of `s`. That happens if nearly all weight is where it has a value,
    /// or where another column that is almost the same has none. The weights add up to `n_eff`, which
    /// `B` is divided by.
    pub(super) fn find(
        groups: &RowGroups<'_>,
        (b, n_eff): (&'b Mat<f64>, f64),
        rows: &[f64],
    ) -> Option<Self> {
        const MOST: f64 = 1e12;
        let design = groups.design;
        let mut shift = vec![0.0; design.cols.len()];
        let mut dummies = 0;
        for term in groups.shared.iter().chain(&groups.loose_terms) {
            dummies += term.slots.len();
            for &slot in &term.slots {
                let s = design.shifted(slot, 0.0);
                if n_eff * b[(slot, slot)] * s * s <= MOST {
                    shift[slot] = s;
                }
            }
        }
        (dummies >= MIN_LISTED).then(|| Self::with_shift(shift, design.width(), b, rows))?
    }

    fn with_shift(shift: Vec<f64>, width: usize, b: &'b Mat<f64>, rows: &[f64]) -> Option<Self> {
        // A column of `B` takes about as long here as 5 places of a product with the whole `B`.
        const GAIN: usize = 8;
        let n = shift.len();
        let places = |z: &[f64]| own_places(&shift, z).count();
        let places: usize = rows.chunks_exact(width).map(places).sum();
        if places * GAIN > rows.len() || !has_fused_instructions() {
            return None;
        }
        let zeros = vec![0.0; n];
        let mut of_shift = (zeros.clone(), zeros.clone());
        let column = |(j, &s): (usize, &f64)| (Double(s, 0.0), b.col_as_slice(j), &zeros[..]);
        let columns: Vec<_> = shift.iter().enumerate().map(column).collect();
        combine(&mut of_shift.0, &mut of_shift.1, &columns);
        Some(Self {
            b,
            shift,
            of_shift,
            zeros,
        })
    }

    /// `out = B z`, without the place of the constant.
    pub(super) fn product(&self, z: &[f64], out: &mut [f64]) {
        let times = Double(multiplier(&self.shift, z), 0.0);
        let mut terms = vec![(times, &self.of_shift.0[..], &self.of_shift.1[..])];
        terms.extend(own_places(&self.shift, z).map(|(j, z)| {
            let own = Double(z, 0.0).minus(times.times(Double(self.shift[j], 0.0)));
            (own, self.b.col_as_slice(j), &self.zeros[..])
        }));
        combine(out, &mut vec![0.0; out.len()], &terms);
    }
}

/// The place of the constant, which is last; its shift is zero.
fn multiplier(shift: &[f64], z: &[f64]) -> f64 {
    z.get(shift.len()).copied().unwrap_or(0.0)
}

/// Where a row is not its multiplier times the shift.
fn own_places<'z>(shift: &'z [f64], z: &'z [f64]) -> impl Iterator<Item = (usize, f64)> + 'z {
    let times = multiplier(shift, z);
    let places = shift.iter().zip(z).enumerate();
    places.filter_map(move |(j, (&s, &z))| (z != times * s).then_some((j, z)))
}

/// Householder reflections that make the first `lead` columns of `block` (by column) zero with the
/// `lead` rows of `top` (by row, a triangle in these columns). They are applied to all `width`
/// columns; what is left in the first `lead` ones stands for zeros. `false` if a square is too large
/// or too small for a number.
#[must_use]
fn eliminate(top: &mut [f64], block: &mut [f64], lead: usize, width: usize) -> bool {
    let n_rows = block.len() / width;
    for c in 0..lead {
        let (v, others) = block[c * n_rows..].split_at_mut(n_rows);
        let below = dot(v, v);
        if below == 0.0 && v.iter().all(|&v| v == 0.0) {
            continue;
        }
        let top = &mut top[c * width..(c + 1) * width];
        let alpha = top[c];
        let square = alpha * alpha + below;
        if below < 1e-280 || !square.is_finite() {
            return false;
        }
        let beta = -square.sqrt().copysign(alpha);
        let scale = 1.0 / (alpha - beta);
        v.iter_mut().for_each(|v| *v *= scale);
        let tau = (beta - alpha) / beta;
        top[c] = beta;
        let others = others.chunks_exact_mut(n_rows);
        for (top, other) in top[c + 1..].iter_mut().zip(others) {
            let taken = tau * (*top + dot(v, other));
            *top -= taken;
            for (o, v) in other.iter_mut().zip(&*v) {
                *o -= taken * v;
            }
        }
    }
    true
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    let (a, b) = (a.chunks_exact(4), b.chunks_exact(4));
    let rest = a.remainder().iter().zip(b.remainder());
    let rest: f64 = rest.map(|(a, b)| a * b).sum();
    let mut sums = [0.0; 4];
    for (a, b) in a.zip(b) {
        for lane in 0..4 {
            sums[lane] += a[lane] * b[lane];
        }
    }
    (sums[0] + sums[1]) + (sums[2] + sums[3]) + rest
}

/// Rows of which only the sum of products matters. A QR makes a triangle of them now and then.
struct Pool {
    rows: Mat<f64>,
    used: usize,
}

impl Pool {
    fn new(n_cols: usize) -> Self {
        Self {
            rows: Mat::zeros((4 * n_cols).max(8 * BLOCK_ROWS), n_cols),
            used: 0,
        }
    }

    /// Adds `n_rows` rows, by column. There are at most [`BLOCK_ROWS`] of them.
    fn add(&mut self, rows: &[f64], n_rows: usize) {
        if self.used + n_rows > self.rows.nrows() {
            let triangle = self.triangle();
            self.used = triangle.nrows();
            let top = self.rows.as_mut().subrows_mut(0, self.used);
            { top }.copy_from(&triangle);
        }
        for (c, column) in rows.chunks_exact(n_rows).enumerate() {
            self.rows.col_as_slice_mut(c)[self.used..][..n_rows].copy_from_slice(column);
        }
        self.used += n_rows;
    }

    /// No more rows than columns.
    fn triangle(&self) -> Mat<f64> {
        let rows = self.rows.as_ref().subrows(0, self.used);
        if rows.nrows() <= rows.ncols() {
            return rows.to_owned();
        }
        let triangle = rows.qr().thin_R().to_owned();
        clear_upper_avx_state();
        triangle
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::estimation::design_column::{CellColumn, CellRows};

    struct Draws(u64);

    impl Draws {
        fn unit(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
    }

    /// The cells from `first` on of a factor; cells with the value `of_row` in the rows.
    fn cells(of_row: &[u32], first: usize, value: Option<&[f64]>) -> Vec<CellColumn> {
        let n_cells = *of_row.iter().max().expect("rows") as usize + 1;
        let value_of = value.map(|value| move |row: usize| value[row]);
        let value_of = value_of.as_ref().map(|f| f as &dyn Fn(usize) -> f64);
        let term = Arc::new(CellRows::new(of_row, n_cells, value_of));
        let cells = first..n_cells;
        cells.map(|c| CellColumn::new(term.clone(), c)).collect()
    }

    /// The groups must give what the sums over all rows of the design give.
    #[test]
    fn groups_give_the_sums_over_all_rows() {
        const ROWS: usize = 1200;
        // As a session does.
        faer::set_global_parallelism(Par::Seq);
        let mut draws = Draws(88_172_645_463_325_252);
        let mut uneven = |cells: f64| -> Vec<u32> {
            let cell = |u: f64| (cells * u * u) as u32;
            (0..ROWS).map(|_| cell(draws.unit())).collect()
        };
        let (mut firm, year) = (uneven(40.0), uneven(12.0));
        // A firm with one row, and one whose rows all have the multiplier 0.
        firm[17] = 40;
        (0..ROWS).step_by(200).for_each(|row| firm[row] = 41);
        // A firm is in one region, but for a few rows.
        let region = |row: usize| (firm[row] + u32::from(row % 100 == 50)) % 5;
        let region: Vec<u32> = (0..ROWS).map(region).collect();
        let mut column = |scale: f64| -> Vec<f64> {
            let values = (0..ROWS).map(|row| f64::from(firm[row]) + scale * draws.unit());
            values.collect()
        };
        let (x, close, trend) = (column(30.0), column(1e-6), column(3.0));
        let mut m = column(5.0);
        for row in 0..ROWS {
            m[row] = match firm[row] {
                41 => 0.0,
                f => m[row] - f64::from(f) - 2.0,
            };
        }
        let weights: Vec<f64> = x.iter().map(|x| x.abs() % 3.0).collect();

        let of_firm = cells(&firm, 1, None);
        let of_year = cells(&year, 1, None);
        let of_region = cells(&region, 0, None);
        let trends = cells(&firm, 1, Some(&trend));
        let others = cells(&firm, 0, Some(&x));
        // The terms, the stored columns, and in how many columns the rows of a group then differ.
        type Case<'a> = (&'a [&'a [CellColumn]], &'a [&'a [f64]], usize);
        let cases: [Case<'_>; 6] = [
            (&[&of_firm], &[], 0),
            (&[&of_firm, &of_year], &[&x], 12),
            (&[&of_region, &of_firm], &[&x, &close], 2),
            (&[&of_firm, &trends], &[&x], 1),
            (&[&trends, &others, &of_year], &[&close], 12),
            (&[&trends, &of_region, &of_firm], &[], 0),
        ];
        let cancel = CancelToken::new();
        let mut few_places = 0;
        for (case, (terms, stored, n_loose)) in cases.into_iter().enumerate() {
            let mut cols: Vec<ColumnRef<'_>> = Vec::new();
            cols.extend(terms.iter().copied().flatten().map(ColumnRef::from));
            // Between the columns of a term as well.
            for (i, &values) in stored.iter().enumerate() {
                cols.insert(3 * i, values.into());
            }
            let k = cols.len();
            let pivots: Vec<f64> = cols.iter().map(|col| col.at(0)).collect();
            let means: Vec<f64> = (0..k).map(|j| 0.01 * (j % 7) as f64).collect();
            for shifts in [None, Some((&pivots[..], &means[..]))] {
                let label = format!("case {case}, shifts {}", shifts.is_some());
                let cols = &cols[..];
                let design = Design { cols, shifts };
                let groups = RowGroups::find_from(design, 0.0, 0.0).expect("terms");
                assert_eq!(groups.loose.len(), n_loose, "{label}");
                assert_eq!(RowGroups::find(design).map(|_| ()), None, "{label}");
                let row = |row: usize| -> Vec<f64> {
                    let shifted =
                        |(j, col): (usize, &ColumnRef<'_>)| design.shifted(j, col.at(row));
                    let constant = shifts.map(|_| 1.0);
                    cols.iter()
                        .enumerate()
                        .map(shifted)
                        .chain(constant)
                        .collect()
                };
                let rows: Vec<Vec<f64>> = (0..ROWS).map(row).collect();

                let width = design.width();
                let sums = |rows: &mut dyn Iterator<Item = (f64, &[f64])>| {
                    let mut sums = Mat::<f64>::zeros(width, width);
                    for (m, z) in rows {
                        for (r, &a) in z.iter().enumerate().filter(|(_, a)| **a != 0.0) {
                            for (sum, &b) in sums.col_as_slice_mut(r).iter_mut().zip(z) {
                                *sum += m * m * a * b;
                            }
                        }
                    }
                    sums
                };
                let reduce = |m: &[f64], threads| groups.reduced_rows(m, threads, &cancel);
                let reduced = reduce(&m, 1).expect("rows").expect("numbers in range");
                assert!(reduced.len() < ROWS * width / 2, "{label}");
                let all = rows.iter().zip(&m).map(|(z, &m)| (m, &z[..]));
                let want = sums(&mut { all });
                let got = sums(&mut reduced.chunks_exact(width).map(|z| (1.0, z)));
                for r in 0..width {
                    for c in 0..width {
                        let size = (want[(r, r)] * want[(c, c)]).sqrt();
                        let off = (got[(r, c)] - want[(r, c)]).abs();
                        assert!(off <= 1e-13 * size, "{label} {r} {c}: {off} of {size}");
                    }
                }

                // Any symmetric matrix will do.
                let b = Mat::from_fn(k, k, |r, c| {
                    f64::from(u8::from(r == c)) + 0.1 / (1.0 + (r + 2 * c).min(2 * r + c) as f64)
                });
                let shift = (0..k).map(|slot| design.shifted(slot, 0.0)).collect();
                if let Some(few) = FewPlaces::with_shift(shift, width, &b, &reduced) {
                    few_places += 1;
                    let mut product = vec![0.0; k];
                    for z in reduced.chunks_exact(width) {
                        few.product(z, &mut product);
                        for (r, got) in product.iter().enumerate() {
                            let terms = b.col_as_slice(r).iter().zip(z).map(|(b, z)| b * z);
                            let (want, size) = terms
                                .fold((0.0, 0.0), |(sum, size), t| (sum + t, size + f64::abs(t)));
                            let off = f64::abs(got - want);
                            assert!(off <= 1e-14 * size, "{label} {r}: {off} of {size}");
                        }
                    }
                }
                for weights in [None, Some(&weights[..])] {
                    let leverages = |threads| groups.leverages(&b, 0.25, weights, threads, &cancel);
                    let got = leverages(1).expect("leverages").expect("numbers in range");
                    for (z, &h) in rows.iter().zip(&got) {
                        let product = |r: usize| z[r] * dot(b.col_as_slice(r), &z[..k]);
                        let want: f64 = 0.25 + (0..k).map(product).sum::<f64>();
                        assert!(
                            (h - want).abs() <= 1e-12 * want.abs(),
                            "{label}: {h} {want}"
                        );
                    }
                    assert_eq!(leverages(3).expect("leverages"), Some(got), "{label}");
                }
                let again = reduce(&m, 3).expect("rows");
                assert_eq!(again.as_ref(), Some(&reduced), "{label}");
                for scale in [1e160, 1e-160] {
                    let m: Vec<f64> = m.iter().map(|m| m * scale).collect();
                    assert_eq!(reduce(&m, 1).expect("rows"), None, "{label}, {scale:e}");
                }
            }
        }
        if has_fused_instructions() {
            assert!(few_places >= 6, "{few_places}");
        }
    }

    /// Whole numbers, whose exact products cancel down to less than a hundred-millionth in one place.
    #[test]
    fn products_with_few_places_lose_no_digits() {
        if !has_fused_instructions() {
            return;
        }
        const K: usize = 70;
        let mut draws = Draws(12);
        let mut draw = |size: i64| (draws.unit() * (2 * size) as f64) as i64 - size;
        let mut b = vec![[0i64; K]; K];
        for (r, c) in (0..K).flat_map(|r| (0..=r).map(move |c| (r, c))) {
            b[r][c] = draw(1 << 40);
            b[c][r] = b[r][c];
        }
        // The means of the columns, and the values of a row in three of them.
        let means: Vec<i64> = (0..K).map(|_| draw(1 << 20)).collect();
        let (c, own) = (12_345_i64, [(3, draw(1 << 30)), (K - 1, draw(1 << 30))]);
        let product = |r: usize, last: i64| -> i128 {
            let own = own.iter().chain(&[(17, last)]).copied().collect::<Vec<_>>();
            let z = |j: usize| {
                let value = own.iter().find(|(place, _)| *place == j);
                i128::from(value.map_or(-c * means[j], |(_, value)| *value))
            };
            (0..K).map(|j| i128::from(b[r][j]) * z(j)).sum()
        };
        // This leaves less than one times `b[r][17]` in row 17.
        let last = -(product(17, 0) / i128::from(b[17][17])) as i64;
        assert!(product(17, last).abs() < 1 << 41 && product(17, 0).abs() > 1 << 70);

        let shift: Vec<f64> = means.iter().map(|&m| -m as f64).collect();
        let bread = Mat::from_fn(K, K, |r, c| b[r][c] as f64);
        let mut z: Vec<f64> = means.iter().map(|&m| (-c * m) as f64).collect();
        for (place, value) in own.into_iter().chain([(17, last)]) {
            z[place] = value as f64;
        }
        z.push(c as f64);
        let few = FewPlaces::with_shift(shift.clone(), K + 1, &bread, &z).expect("few places");
        let mut got = vec![0.0; K];
        few.product(&z, &mut got);
        for (r, got) in got.iter().enumerate() {
            assert_eq!(*got, product(r, last) as f64, "{r}");
        }
        // With a value of its own in every fourth place it is not worth it.
        z.iter_mut().step_by(4).for_each(|z| *z += 1.0);
        assert!(FewPlaces::with_shift(shift, K + 1, &bread, &z).is_none());
    }

    /// Groups by pairs of cells are the same whether all pairs fit in a table or not.
    #[test]
    fn groups_are_split_into_the_pairs_that_occur() {
        const ROWS: usize = 900;
        for n_cells in [3, 100] {
            let first = |row: usize| (row * 7 % n_cells) as u32;
            let second = |row: usize| ((row * 7 + row / 850) % n_cells) as u32;
            let groups = Grouping {
                group_of_row: (0..ROWS).map(first).collect(),
                n_groups: n_cells,
            };
            // The last cell stands for rows without one.
            let of_row = |row: usize| match second(row) {
                cell if cell as usize == n_cells - 1 => NO_CELL,
                cell => cell,
            };
            let then = groups.split(&Term {
                slots: (0..n_cells - 1).collect(),
                cell_of_row: (0..ROWS).map(of_row).collect(),
                value_of_row: Vec::new(),
            });
            let mut pairs = Vec::new();
            for (row, &group) in then.group_of_row.iter().enumerate() {
                let pair = (first(row), second(row));
                if !pairs.contains(&pair) {
                    pairs.push(pair);
                }
                assert_eq!(pairs[group as usize], pair, "{n_cells} cells, row {row}");
            }
            assert_eq!(then.n_groups, pairs.len());
            assert!(pairs.len() < 2 * n_cells + 1);
        }
    }

    /// A huge value with next to no weight, in any place of its group.
    #[test]
    fn huge_values_of_almost_no_weight_do_not_move_the_center() {
        const ROWS: usize = 90;
        let of_row: Vec<u32> = (0..ROWS as u32).map(|row| row % 3).collect();
        let firms = cells(&of_row, 0, None);
        let cancel = CancelToken::new();
        for (at, huge) in [(0, 1e35), (0, -1e35), (45, 1e35), (87, 1e35), (0, 1e200)] {
            let x = |row: usize| if row == at { huge } else { (row % 7) as f64 };
            let x: Vec<f64> = (0..ROWS).map(x).collect();
            let m: Vec<f64> = x.iter().map(|x| 1.0 / (1.0 + x.abs())).collect();
            let mut cols: Vec<ColumnRef<'_>> = firms.iter().map(ColumnRef::from).collect();
            cols.push(x[..].into());
            let shifts = None;
            let design = Design {
                cols: &cols,
                shifts,
            };
            let groups = RowGroups::find_from(design, 0.0, 0.0).expect("terms");
            let rows = groups.reduced_rows(&m, 1, &cancel).expect("rows");
            let rows = rows.expect("numbers in range");
            for (firm, slot) in [(0, 0), (1, 1), (2, 2), (3, 3)] {
                let product = |row: usize| {
                    let in_firm = firm == 3 || of_row[row] == firm;
                    let left = if firm == 3 { m[row] * x[row] } else { m[row] };
                    f64::from(u8::from(in_firm)) * left * m[row] * x[row]
                };
                let want: f64 = (0..ROWS).map(product).sum();
                let got: f64 = rows.chunks_exact(4).map(|row| row[slot] * row[3]).sum();
                assert!(
                    (got - want).abs() <= 1e-13 * want,
                    "{at} {huge:e}: {got} {want}"
                );
            }
            let b = Mat::from_fn(4, 4, |r, c| f64::from(u8::from(r == c)));
            let weights: Vec<f64> = m.iter().map(|m| m * m).collect();
            let h = groups.leverages(&b, 0.0, Some(&weights), 1, &cancel);
            match h.expect("leverages") {
                Some(h) => {
                    for (row, h) in h.iter().enumerate() {
                        let want = 1.0 + x[row] * x[row];
                        assert!(
                            (h - want).abs() <= 1e-13 * want,
                            "{at} {huge:e}: {h} {want}"
                        );
                    }
                }
                None => assert!(huge == 1e200, "{at} {huge:e}"),
            }
        }
    }

    #[test]
    fn a_triangle_has_the_sums_of_all_rows_that_were_added() {
        let mut draws = Draws(5);
        for (n_cols, n_rows) in [(0, 900), (3, 2), (3, 9000), (700, 4000)] {
            let mut pool = Pool::new(n_cols);
            let mut want = vec![0.0; n_cols];
            for _ in 0..n_rows / BLOCK_ROWS.min(n_rows) {
                let n = BLOCK_ROWS.min(n_rows);
                let rows: Vec<f64> = (0..n * n_cols).map(|_| draws.unit() - 0.3).collect();
                for (c, want) in want.iter_mut().enumerate() {
                    *want += dot(&rows[c * n..(c + 1) * n], &rows[..n]);
                }
                pool.add(&rows, n);
            }
            let triangle = pool.triangle();
            assert!(triangle.nrows() <= n_cols);
            for (c, want) in want.iter().enumerate() {
                let got = dot(triangle.col_as_slice(c), triangle.col_as_slice(0));
                assert!((got - want).abs() < 1e-11 * n_rows as f64, "{got} {want}");
            }
        }
    }
}
