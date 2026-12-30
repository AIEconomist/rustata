//! The cells of a delimited text file, and the columns `import delimited` makes of them.
//!
//! The text is cut into blocks of whole lines. Each block finds its own cells, and later each block
//! writes its own rows of every column, so all of that runs on several threads. Which block a line
//! is in makes no difference to any result: the type of a column is the widest type that one of its
//! cells needs, in whatever order they are read.

use std::ops::Range;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use super::delimited_cells::{BlockCells, CellRules};
use super::{BindQuotesMode, collapse_unquoted_delimiters, parse_delimited_cell};
use crate::dataset::{
    ColumnData, FixedStrColumn, MAX_STATA_BYTE, MAX_STATA_FLOAT, MAX_STATA_INT, MAX_STATA_LONG,
    MIN_STATA_BYTE, MIN_STATA_FLOAT, MIN_STATA_INT, MIN_STATA_LONG, PackedByte, PackedCol,
    PackedDouble, PackedFloat, PackedInt, PackedLong, PackedNum, StataNum, StataStorageType,
    StrLValue,
};
use crate::parallel::for_each_task;
use crate::session::{CancelToken, SessionError, StataMissing};

/// Text per block. With the places of its cells a block stays in the cache of a core while one
/// column after the other is read from it.
const BLOCK_BYTES: usize = 256 * 1024;

/// Cells that one thread reads column by column before it goes on to the next lines.
const PART_CELLS: usize = 32 * 1024;

/// Fewer cells than this are read by one thread.
const THREADED_CELLS: usize = 64 * 1024;

/// Strings up to this width have fixed places in their column, so that threads can fill it.
const MAX_INLINE_WIDTH: usize = 32;

/// The cells of a delimited file. Every cell is a piece of the file's own text, which is changed in
/// place where quotes are dropped, and nothing is allocated per cell: the whole table is about as
/// large as the file plus four bytes per cell.
pub(super) struct DelimitedTable {
    text: Vec<u8>,
    blocks: Vec<Block>,
    /// `colrange()` as 0-based first column and end.
    col_window: Range<usize>,
    threads: usize,
}

/// Some lines of the file.
struct Block {
    /// Where its text starts in the text of the table.
    text_start: usize,
    /// The number of lines before it.
    first_line: usize,
    cells: BlockCells,
}

/// Lines of one block. Their rows follow the rows of the part before.
#[derive(Debug, Clone)]
struct Part {
    block: usize,
    lines: Range<usize>,
    n_rows: usize,
}

/// Lines of the table that are not blank, in parts of a size that one thread reads at a time.
#[derive(Debug, Clone, Default)]
pub(super) struct Rows {
    parts: Vec<Part>,
    n_rows: usize,
}

impl Rows {
    pub(super) fn len(&self) -> usize {
        self.n_rows
    }

    pub(super) fn is_empty(&self) -> bool {
        self.n_rows == 0
    }

    pub(super) fn chain(mut self, other: Self) -> Self {
        self.parts.extend(other.parts);
        self.n_rows += other.n_rows;
        self
    }

    /// The parts in about `n` runs with about as many rows each.
    fn runs(&self, n: usize) -> Vec<&[Part]> {
        let rows_per_run = self.n_rows.div_ceil(n);
        let mut runs = Vec::with_capacity(n);
        let mut rest = &self.parts[..];
        while !rest.is_empty() {
            let mut n_rows = 0;
            let len = rest.iter().position(|part| {
                let full = n_rows >= rows_per_run;
                n_rows += part.n_rows;
                full
            });
            let (run, after) = rest.split_at(len.unwrap_or(rest.len()));
            runs.push(run);
            rest = after;
        }
        runs
    }
}

/// How a column is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ColumnPlan {
    /// As numbers of at least this type, or as strings if one of the cells is text.
    Numbers(StataStorageType),
    /// `numericcols()`: text becomes missing, and the column `double`.
    OnlyNumbers,
    Strings,
}

/// How a column of strings is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StringStorage {
    /// `str#` of this many bytes.
    Fixed(usize),
    Long,
}

impl DelimitedTable {
    pub(super) fn parse(
        text: Vec<u8>,
        rules: CellRules,
        resolved: &Path,
        threads: usize,
        cancel: &CancelToken,
    ) -> Result<Self, SessionError> {
        Self::parse_in_blocks(text, rules, resolved, threads, cancel, BLOCK_BYTES)
    }

    fn parse_in_blocks(
        mut text: Vec<u8>,
        rules: CellRules,
        resolved: &Path,
        threads: usize,
        cancel: &CancelToken,
        block_bytes: usize,
    ) -> Result<Self, SessionError> {
        struct Task<'a> {
            text: &'a mut [u8],
            cells: &'a mut Result<BlockCells, SessionError>,
        }
        if rules.bind_quotes == BindQuotesMode::Strict && rules.collapse_delim {
            let len = collapse_unquoted_delimiters(&mut text, rules.delim);
            text.truncate(len);
        }
        let ends = rules.block_ends(&text, block_bytes, threads);
        let mut parsed: Vec<_> = ends.iter().map(|_| Ok(BlockCells::default())).collect();
        let mut tasks = Vec::with_capacity(ends.len());
        let (mut rest, mut start) = (&mut text[..], 0);
        for (&end, cells) in ends.iter().zip(&mut parsed) {
            let (text, after) = std::mem::take(&mut rest).split_at_mut(end - start);
            tasks.push(Task { text, cells });
            (rest, start) = (after, end);
        }
        for_each_task(threads, tasks, |task| {
            *task.cells = rules.find_cells(task.text, resolved, cancel);
        });
        let mut blocks = Vec::with_capacity(parsed.len());
        let (mut text_start, mut first_line) = (0, 0);
        for (cells, end) in parsed.into_iter().zip(ends) {
            let cells = cells?;
            let n_lines = cells.n_lines();
            blocks.push(Block {
                text_start,
                first_line,
                cells,
            });
            text_start = end;
            first_line += n_lines;
        }
        Ok(Self {
            text,
            blocks,
            col_window: 0..usize::MAX,
            threads,
        })
    }

    pub(super) fn select_columns(
        mut self,
        col_range: Option<(Option<usize>, Option<usize>)>,
    ) -> Self {
        let (first, last) = col_range.unwrap_or((None, None));
        self.col_window = first.unwrap_or(1) - 1..last.unwrap_or(usize::MAX);
        self
    }

    pub(super) fn n_lines(&self) -> usize {
        (self.blocks.last()).map_or(0, |block| block.first_line + block.cells.n_lines())
    }

    /// The first block that ends behind `line`.
    fn block_index(&self, line: usize) -> usize {
        self.blocks
            .partition_point(|block| block.first_line + block.cells.n_lines() <= line)
    }

    /// The first line from `line` on that is not blank.
    pub(super) fn next_row(&self, line: usize) -> Option<usize> {
        self.blocks[self.block_index(line)..]
            .iter()
            .find_map(|block| {
                (line.saturating_sub(block.first_line)..block.cells.n_lines())
                    .find(|&line| !block.cells.places(line).is_empty())
                    .map(|line| block.first_line + line)
            })
    }

    /// The lines among `lines` that are not blank.
    pub(super) fn rows(&self, lines: Range<usize>) -> Rows {
        let mut rows = Rows::default();
        let first = self.block_index(lines.start);
        for (
            block,
            Block {
                first_line, cells, ..
            },
        ) in self.blocks.iter().enumerate().skip(first)
        {
            if *first_line >= lines.end {
                break;
            }
            let end = cells.n_lines().min(lines.end - first_line);
            let step = (PART_CELLS / cells.max_width().max(1)).max(1);
            for start in (lines.start.saturating_sub(*first_line)..end).step_by(step) {
                let lines = start..end.min(start + step);
                let n_rows = cells.n_rows(lines.clone());
                if n_rows > 0 {
                    rows.n_rows += n_rows;
                    rows.parts.push(Part {
                        block,
                        lines,
                        n_rows,
                    });
                }
            }
        }
        rows
    }

    /// The part of a line with `n` cells that is inside `colrange()`.
    fn width_inside(&self, n: usize) -> usize {
        n.min(self.col_window.end)
            .saturating_sub(self.col_window.start)
    }

    pub(super) fn width(&self, line: usize) -> usize {
        let block = &self.blocks[self.block_index(line)];
        self.width_inside(block.cells.width(line - block.first_line))
    }

    /// The width of the longest row.
    pub(super) fn max_width(&self, rows: &Rows) -> usize {
        let widths = rows.parts.iter().map(|part| {
            let cells = &self.blocks[part.block].cells;
            if part.lines.len() == cells.n_lines() {
                cells.max_width()
            } else {
                let widths = part.lines.clone().map(|line| cells.width(line));
                widths.max().unwrap_or(0)
            }
        });
        self.width_inside(widths.max().unwrap_or(0))
    }

    /// Cell `col` of a line, counted from the start of `colrange()`; `""` past the end of the line.
    pub(super) fn cell(&self, line: usize, col: usize) -> &str {
        let block = self.block_index(line);
        // The delimiter, the quotes and the line ends are ASCII, so no cell cuts a character.
        std::str::from_utf8(self.block_cell(block, line - self.blocks[block].first_line, col))
            .unwrap_or_default()
    }

    #[inline]
    fn block_cell(&self, block: usize, line: usize, col: usize) -> &[u8] {
        let block = &self.blocks[block];
        let inside = col < self.col_window.end.saturating_sub(self.col_window.start);
        let col = self.col_window.start.saturating_add(col);
        match block.cells.cell(block.cells.places(line), col) {
            Some(cell) if inside => &self.text[block.text_start + cell.start..][..cell.len()],
            _ => &[],
        }
    }

    /// Column `col` of a part.
    #[inline]
    fn part_column<'a>(
        &'a self,
        part: &'a Part,
        col: usize,
    ) -> impl Iterator<Item = &'a [u8]> + 'a {
        let block = &self.blocks[part.block];
        let text = &self.text[block.text_start..];
        let inside = col < self.col_window.end.saturating_sub(self.col_window.start);
        let col = self.col_window.start.saturating_add(col);
        part.lines.clone().filter_map(move |line| {
            let places = block.cells.places(line);
            if places.is_empty() {
                return None;
            }
            Some(match block.cells.cell(places, col) {
                Some(cell) if inside => &text[cell],
                _ => &[],
            })
        })
    }

    /// Column `col` of `rows`.
    pub(super) fn column<'a>(
        &'a self,
        rows: &'a Rows,
        col: usize,
    ) -> impl Iterator<Item = &'a [u8]> + 'a {
        let parts = rows.parts.iter();
        parts.flat_map(move |part| self.part_column(part, col))
    }

    /// The threads for reading `n_cols` columns of `rows`.
    fn threads_for(&self, rows: &Rows, n_cols: usize) -> usize {
        if rows.n_rows.saturating_mul(n_cols) < THREADED_CELLS {
            1
        } else {
            self.threads
        }
    }

    /// The narrowest type that holds column `col` of `rows`; `None` if one of the cells is text.
    pub(super) fn numeric_type(
        &self,
        rows: &Rows,
        col: usize,
        as_double: bool,
        cancel: &CancelToken,
    ) -> Result<Option<StataStorageType>, SessionError> {
        let is_text = AtomicBool::new(false);
        let scan = |parts: &[Part], widest: &mut Rank| {
            for part in parts {
                if cancel.is_cancelled() || is_text.load(Ordering::Relaxed) {
                    return;
                }
                for cell in self.part_column(part, col) {
                    match Cell::read(cell) {
                        Cell::Text => return is_text.store(true, Ordering::Relaxed),
                        cell => *widest = (*widest).max(cell.rank(as_double)),
                    }
                }
            }
        };
        let threads = self.threads_for(rows, 1);
        let runs = rows.runs(run_count(threads));
        let mut widest = vec![Rank::Byte; runs.len()];
        let mut tasks: Vec<_> = runs.into_iter().zip(&mut widest).collect();
        // Most columns of text show it in the first lines, before any thread is needed.
        if let Some((parts, widest)) = tasks.first_mut() {
            scan(&parts[..1], widest);
            *parts = &parts[1..];
        }
        for_each_task(threads, tasks, |(parts, widest)| scan(parts, widest));
        cancel.check()?;
        let widest = widest.into_iter().max().unwrap_or(Rank::Byte);
        Ok((!is_text.into_inner()).then(|| widest.storage_type()))
    }

    /// Reads `rows` into one column per plan. `storage` tells how a column of strings is stored, from
    /// its number and the length of its longest cell.
    pub(super) fn read_columns(
        &self,
        rows: &Rows,
        plans: &[ColumnPlan],
        as_double: bool,
        storage: impl Fn(usize, usize) -> StringStorage,
        cancel: &CancelToken,
    ) -> Result<Vec<ColumnData>, SessionError> {
        let mut columns = self.read_numbers(rows, plans, as_double, cancel)?;
        let strings: Vec<usize> = (0..plans.len()).filter(|&c| columns[c].is_none()).collect();
        let lengths = self.cell_lengths(rows, &strings, cancel)?;
        let mut fills = Vec::new();
        for (&col, &(longest, total)) in strings.iter().zip(&lengths) {
            let kind = match storage(col, longest) {
                StringStorage::Fixed(width) if width > MAX_INLINE_WIDTH => {
                    let column = self.read_wide_strings(rows, col, width, total, cancel)?;
                    columns[col] = Some(ColumnData::Str(column));
                    continue;
                }
                StringStorage::Fixed(width) => Kind::Inline(width.max(1)),
                StringStorage::Long => Kind::Long,
            };
            fills.push(Fill { col, kind });
        }
        for (fill, (cells, _)) in (fills.iter()).zip(self.fill(rows, &fills, as_double, cancel)?) {
            columns[fill.col] = Some(cells.into_column(false));
        }
        Ok(columns.into_iter().flatten().collect())
    }

    /// The columns that are numbers by `plans`; `None` for the others and for those with text.
    ///
    /// Each column is made with the type that a few of its cells need, and all threads write into it.
    /// A column that turns out to need a wider type is made once more.
    fn read_numbers(
        &self,
        rows: &Rows,
        plans: &[ColumnPlan],
        as_double: bool,
        cancel: &CancelToken,
    ) -> Result<Vec<Option<ColumnData>>, SessionError> {
        let mut columns: Vec<Option<ColumnData>> = plans.iter().map(|_| None).collect();
        let mut fills: Vec<Fill> = Vec::new();
        for (col, &plan) in plans.iter().enumerate() {
            let (least, forced) = match plan {
                ColumnPlan::Numbers(ty) => (Rank::of(ty), false),
                ColumnPlan::OnlyNumbers if as_double => (Rank::Double, true),
                ColumnPlan::OnlyNumbers => (Rank::Byte, true),
                ColumnPlan::Strings => continue,
            };
            if let Some(rank) = self.sample_rank(rows, col, forced, as_double) {
                let rank = rank.max(least);
                let kind = Kind::Number { rank, forced };
                fills.push(Fill { col, kind });
            }
        }
        while !fills.is_empty() {
            let filled = self.fill(rows, &fills, as_double, cancel)?;
            let mut again = Vec::new();
            for (mut fill, (cells, found)) in fills.into_iter().zip(filled) {
                match &mut fill.kind {
                    _ if found.is_text => {}
                    Kind::Number { rank, .. } if found.rank > *rank => {
                        *rank = found.rank;
                        again.push(fill);
                    }
                    _ => columns[fill.col] = Some(cells.into_column(found.has_missing)),
                }
            }
            fills = again;
        }
        Ok(columns)
    }

    /// The widest type that a few cells of a column from all over the file need; `None` if one of
    /// them is text.
    fn sample_rank(&self, rows: &Rows, col: usize, forced: bool, as_double: bool) -> Option<Rank> {
        const PARTS: usize = 64;
        const LINES: usize = 8;
        let mut rank = Rank::Byte;
        let mut take = |part: &Part, line: usize| -> Option<()> {
            if !self.blocks[part.block].cells.places(line).is_empty() {
                rank = rank.max(match Cell::read(self.block_cell(part.block, line, col)) {
                    Cell::Text if forced => Rank::Double,
                    Cell::Text => return None,
                    cell => cell.rank(as_double),
                });
            }
            Some(())
        };
        for part in (rows.parts.iter()).step_by(rows.parts.len().div_ceil(PARTS).max(1)) {
            for line in (part.lines.clone()).step_by(part.lines.len().div_ceil(LINES)) {
                take(part, line)?;
            }
        }
        if let Some(part) = rows.parts.last() {
            take(part, part.lines.end - 1)?;
        }
        Some(rank)
    }

    /// Makes the columns `fills` and tells what was found in them.
    fn fill(
        &self,
        rows: &Rows,
        fills: &[Fill],
        as_double: bool,
        cancel: &CancelToken,
    ) -> Result<Vec<(Cells, Found)>, SessionError> {
        struct Task<'a> {
            parts: &'a [Part],
            /// The rows of these parts in every column.
            columns: Vec<(CellsMut<'a>, Found)>,
        }
        let threads = self.threads_for(rows, fills.len());
        let mut columns: Vec<(Cells, Found)> = Vec::new();
        columns.resize_with(fills.len(), Default::default);
        // The memory of a new column is touched for the first time here.
        for_each_task(
            threads,
            columns.iter_mut().zip(fills).collect(),
            |((cells, _), fill)| *cells = Cells::empty(fill.kind, rows.n_rows),
        );
        let mut tasks: Vec<Task<'_>> = (rows.runs(run_count(threads)).into_iter())
            .map(|parts| Task {
                parts,
                columns: Vec::with_capacity(fills.len()),
            })
            .collect();
        for (cells, _) in &mut columns {
            let mut rest = cells.as_mut();
            for task in &mut tasks {
                let n_rows = task.parts.iter().map(|part| part.n_rows).sum();
                task.columns
                    .push((rest.take_rows(n_rows), Found::default()));
            }
        }
        let is_text: Vec<AtomicBool> = fills.iter().map(|_| AtomicBool::new(false)).collect();
        for_each_task(
            threads,
            tasks.iter_mut().collect(),
            |task: &mut Task<'_>| {
                for part in task.parts {
                    if cancel.is_cancelled() {
                        return;
                    }
                    for ((fill, is_text), (cells, found)) in
                        fills.iter().zip(&is_text).zip(&mut task.columns)
                    {
                        if is_text.load(Ordering::Relaxed) {
                            continue;
                        }
                        let mut out = cells.take_rows(part.n_rows);
                        let column = self.part_column(part, fill.col);
                        out.fill(column, fill.kind, as_double, found);
                        if found.is_text {
                            is_text.store(true, Ordering::Relaxed);
                        }
                    }
                }
            },
        );
        cancel.check()?;
        let mut all = vec![Found::default(); fills.len()];
        for task in tasks {
            for (all, (_, found)) in all.iter_mut().zip(task.columns) {
                all.rank = all.rank.max(found.rank);
                all.has_missing |= found.has_missing;
                all.is_text |= found.is_text;
            }
        }
        for ((_, found), all) in columns.iter_mut().zip(all) {
            *found = all;
        }
        Ok(columns)
    }

    /// For each column of `cols` the bytes of its longest cell in `rows`, and of all its cells.
    pub(super) fn cell_lengths(
        &self,
        rows: &Rows,
        cols: &[usize],
        cancel: &CancelToken,
    ) -> Result<Vec<(usize, usize)>, SessionError> {
        let threads = self.threads_for(rows, cols.len());
        let runs = rows.runs(run_count(threads));
        let mut lengths = vec![vec![(0, 0); cols.len()]; runs.len()];
        let tasks: Vec<_> = runs.into_iter().zip(&mut lengths).collect();
        for_each_task(threads, tasks, |(parts, lengths)| {
            for part in parts {
                if cancel.is_cancelled() {
                    return;
                }
                for (&col, (longest, total)) in cols.iter().zip(&mut *lengths) {
                    for cell in self.part_column(part, col) {
                        *longest = cell.len().max(*longest);
                        *total += cell.len();
                    }
                }
            }
        });
        cancel.check()?;
        let mut all = vec![(0, 0); cols.len()];
        for run in lengths {
            for (all, (longest, total)) in all.iter_mut().zip(run) {
                *all = (longest.max(all.0), total + all.1);
            }
        }
        Ok(all)
    }

    /// Column `col` as strings of up to `width` bytes, `total` bytes together. Such strings lie one
    /// behind the other, so a part can only be added when those before it are there.
    fn read_wide_strings(
        &self,
        rows: &Rows,
        col: usize,
        width: usize,
        total: usize,
        cancel: &CancelToken,
    ) -> Result<FixedStrColumn, SessionError> {
        let width = width as u16;
        let mut column = FixedStrColumn::with_capacity_and_bytes(width, rows.n_rows, total);
        let threads = self.threads_for(rows, 1);
        if threads == 1 {
            for part in &rows.parts {
                cancel.check()?;
                self.part_column(part, col)
                    .for_each(|cell| column.push_bytes(cell));
            }
            return Ok(column);
        }
        // A few parts at a time, so that little is in memory twice.
        for parts in rows.parts.chunks(threads * 2) {
            cancel.check()?;
            let mut pieces = vec![FixedStrColumn::with_capacity(width, 0); parts.len()];
            let tasks = parts.iter().zip(&mut pieces).collect();
            for_each_task(threads, tasks, |(part, piece): (&Part, &mut _)| {
                let mut strings = FixedStrColumn::with_capacity(width, part.n_rows);
                self.part_column(part, col)
                    .for_each(|cell| strings.push_bytes(cell));
                *piece = strings;
            });
            pieces
                .iter()
                .for_each(|piece| column.extend_from_column(piece));
        }
        Ok(column)
    }
}

/// Into how many tasks the rows go: enough that no thread waits long for the last one.
fn run_count(threads: usize) -> usize {
    if threads > 1 { threads * 8 } else { 1 }
}

/// A column to make.
struct Fill {
    col: usize,
    kind: Kind,
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    /// With `forced` text becomes missing.
    Number { rank: Rank, forced: bool },
    /// Strings of up to this many bytes, at most [`MAX_INLINE_WIDTH`].
    Inline(usize),
    /// `strL`
    Long,
}

/// What the cells of a column turned out to be.
#[derive(Debug, Clone, Copy, Default)]
struct Found {
    /// The widest type that a number needs.
    rank: Rank,
    has_missing: bool,
    is_text: bool,
}

/// The numeric types, from narrow to wide.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    #[default]
    Byte,
    Int,
    Long,
    Float,
    Double,
}

impl Rank {
    fn of(ty: StataStorageType) -> Self {
        match ty {
            StataStorageType::Byte => Self::Byte,
            StataStorageType::Int => Self::Int,
            StataStorageType::Long => Self::Long,
            StataStorageType::Float => Self::Float,
            _ => Self::Double,
        }
    }

    fn storage_type(self) -> StataStorageType {
        match self {
            Self::Byte => StataStorageType::Byte,
            Self::Int => StataStorageType::Int,
            Self::Long => StataStorageType::Long,
            Self::Float => StataStorageType::Float,
            Self::Double => StataStorageType::Double,
        }
    }
}

/// What a cell holds.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Cell {
    /// A whole number in the range of `long`.
    Whole(i32),
    Number(f64),
    Missing(StataMissing),
    Text,
}

impl Cell {
    #[inline]
    fn read(raw: &[u8]) -> Self {
        if let Some(cell) = Self::read_plain(raw) {
            return cell;
        }
        match std::str::from_utf8(raw).ok().and_then(parse_delimited_cell) {
            Some(StataNum::Finite(v)) => Self::of_number(v),
            Some(StataNum::Missing(tag)) => Self::Missing(tag),
            None => Self::Text,
        }
    }

    /// A cell of up to 18 digits, perhaps with a sign and a point, which is what most numbers are.
    /// Digits that make a whole number below 2^53 and a power of ten up to 10^22 are both exact as
    /// `double`, so that one division gives the nearest number, just as the library does.
    #[inline]
    fn read_plain(raw: &[u8]) -> Option<Self> {
        const POWERS: [f64; 19] = [
            1e0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15,
            1e16, 1e17, 1e18,
        ];
        let (negative, digits) = match raw {
            [b'-', digits @ ..] => (true, digits),
            [b'+', digits @ ..] => (false, digits),
            digits => (false, digits),
        };
        if digits.len() > POWERS.len() {
            return None;
        }
        let mut number = 0;
        let mut rest = take_digits(digits, &mut number);
        let mut decimals = 0;
        if let [b'.', fraction @ ..] = rest {
            decimals = fraction.len();
            rest = take_digits(fraction, &mut number);
            if digits.len() == 1 {
                return None;
            }
        }
        if !rest.is_empty() || digits.is_empty() || number >= 1 << 53 {
            return None;
        }
        if decimals == 0 && number <= MAX_STATA_LONG as u64 {
            let whole = number as i32;
            return Some(Self::Whole(if negative { -whole } else { whole }));
        }
        let v = number as f64 / POWERS[decimals];
        Some(Self::of_number(if negative { -v } else { v }))
    }

    /// `v` is finite and in the range of `double`.
    #[inline]
    fn of_number(v: f64) -> Self {
        // The cast cuts to the range of `i32`, and then the numbers differ.
        let whole = v as i32;
        if f64::from(whole) == v && (MIN_STATA_LONG..=MAX_STATA_LONG).contains(&whole) {
            Self::Whole(whole)
        } else {
            Self::Number(v)
        }
    }

    /// The narrowest type for this cell. Whole numbers that `long` cannot hold, fractions beyond the
    /// range of `float`, and with `asdouble` all fractions need `double`.
    #[inline]
    fn rank(self, as_double: bool) -> Rank {
        match self {
            Self::Whole(v) => {
                if (i32::from(MIN_STATA_BYTE)..=i32::from(MAX_STATA_BYTE)).contains(&v) {
                    Rank::Byte
                } else if (i32::from(MIN_STATA_INT)..=i32::from(MAX_STATA_INT)).contains(&v) {
                    Rank::Int
                } else {
                    Rank::Long
                }
            }
            Self::Number(v) => {
                let fits_float =
                    (f64::from(MIN_STATA_FLOAT)..=f64::from(MAX_STATA_FLOAT)).contains(&v);
                if as_double || !fits_float || is_whole(v) {
                    Rank::Double
                } else {
                    Rank::Float
                }
            }
            Self::Missing(_) | Self::Text => Rank::Byte,
        }
    }
}

/// Adds the digits at the start of `text`, at most 19, to those of `number`, and returns the rest.
#[inline]
fn take_digits<'a>(mut text: &'a [u8], number: &mut u64) -> &'a [u8] {
    while let Some((eight, rest)) = text.split_first_chunk::<8>()
        && let Some(digits) = eight_digits(*eight)
    {
        *number = *number * 100_000_000 + digits;
        text = rest;
    }
    while let [b @ b'0'..=b'9', rest @ ..] = text {
        *number = *number * 10 + u64::from(b - b'0');
        text = rest;
    }
    text
}

/// The number that eight digits stand for; `None` if one of them is something else.
#[inline]
const fn eight_digits(text: [u8; 8]) -> Option<u64> {
    const HIGH: u64 = u64::from_ne_bytes([0xF0; 8]);
    const ZEROS: u64 = u64::from_ne_bytes([b'0'; 8]);
    const SIXES: u64 = u64::from_ne_bytes([6; 8]);
    let word = u64::from_le_bytes(text);
    // `0` to `9` are 0x30 to 0x39, and still below 0x40 when 6 is added.
    if word & HIGH != ZEROS || word.wrapping_add(SIXES) & HIGH != ZEROS {
        return None;
    }
    // Neighbours are put together: digits to pairs, pairs to fours, and those to the number.
    let pairs = (word - ZEROS).wrapping_mul(10 << 8 | 1) >> 8 & 0x00FF_00FF_00FF_00FF;
    let fours = pairs.wrapping_mul(100 << 16 | 1) >> 16 & 0x0000_FFFF_0000_FFFF;
    Some(fours.wrapping_mul(10_000 << 32 | 1) >> 32)
}

/// `v.fract() == 0.0`, for which there is no instruction on every processor.
#[inline]
fn is_whole(v: f64) -> bool {
    // From 2^53 on there are no fractions.
    v.abs() >= 9_007_199_254_740_992.0 || v as i64 as f64 == v
}

/// A numeric type of a column.
trait Number: PackedNum {
    /// `v` in this type; missing if it does not fit, for then the column gets another type.
    fn whole(v: i32) -> Self;
}

impl Number for PackedByte {
    #[inline]
    fn whole(v: i32) -> Self {
        match i8::try_from(v) {
            Ok(v) if (MIN_STATA_BYTE..=MAX_STATA_BYTE).contains(&v) => Self::finite(v),
            _ => Self::MISSING_DOT,
        }
    }
}

impl Number for PackedInt {
    #[inline]
    fn whole(v: i32) -> Self {
        match i16::try_from(v) {
            Ok(v) if (MIN_STATA_INT..=MAX_STATA_INT).contains(&v) => Self::finite(v),
            _ => Self::MISSING_DOT,
        }
    }
}

impl Number for PackedLong {
    #[inline]
    fn whole(v: i32) -> Self {
        Self::finite(v)
    }
}

impl Number for PackedFloat {
    #[inline]
    fn whole(v: i32) -> Self {
        Self::from_stata_num(StataNum::Finite(f64::from(v)))
    }
}

impl Number for PackedDouble {
    #[inline]
    fn whole(v: i32) -> Self {
        Self::from_stata_num(StataNum::Finite(f64::from(v)))
    }
}

#[inline]
fn fill_numbers<'a, P: Number>(
    out: &mut [P],
    column: impl Iterator<Item = &'a [u8]>,
    forced: bool,
    as_double: bool,
    found: &mut Found,
) {
    let mut rank = found.rank;
    for (out, raw) in out.iter_mut().zip(column) {
        let cell = Cell::read(raw);
        rank = rank.max(cell.rank(as_double));
        *out = match cell {
            Cell::Whole(v) => P::whole(v),
            Cell::Number(v) => P::from_stata_num(StataNum::Finite(v)),
            Cell::Missing(tag) => {
                found.has_missing = true;
                P::missing(tag)
            }
            Cell::Text if forced => {
                found.has_missing = true;
                rank = Rank::Double;
                P::MISSING_DOT
            }
            Cell::Text => {
                found.is_text = true;
                return;
            }
        };
    }
    found.rank = rank;
}

/// The cells of a column that is being made.
enum Cells {
    Byte(Vec<PackedByte>),
    Int(Vec<PackedInt>),
    Long(Vec<PackedLong>),
    Float(Vec<PackedFloat>),
    Double(Vec<PackedDouble>),
    /// Strings in places of `width` bytes, and their lengths.
    Inline {
        width: usize,
        bytes: Vec<u8>,
        lens: Vec<u8>,
    },
    StrL(Vec<StrLValue>),
}

/// Some rows of [`Cells`].
enum CellsMut<'a> {
    Byte(&'a mut [PackedByte]),
    Int(&'a mut [PackedInt]),
    Long(&'a mut [PackedLong]),
    Float(&'a mut [PackedFloat]),
    Double(&'a mut [PackedDouble]),
    Inline {
        width: usize,
        bytes: &'a mut [u8],
        lens: &'a mut [u8],
    },
    StrL(&'a mut [StrLValue]),
}

impl Default for Cells {
    fn default() -> Self {
        Self::Byte(Vec::new())
    }
}

impl Cells {
    /// A column of `n` rows to be filled.
    fn empty(kind: Kind, n: usize) -> Self {
        match kind {
            Kind::Number { rank, .. } => match rank {
                Rank::Byte => Self::Byte(vec![PackedByte::MISSING_DOT; n]),
                Rank::Int => Self::Int(vec![PackedInt::MISSING_DOT; n]),
                Rank::Long => Self::Long(vec![PackedLong::MISSING_DOT; n]),
                Rank::Float => Self::Float(vec![PackedFloat::MISSING_DOT; n]),
                Rank::Double => Self::Double(vec![PackedDouble::MISSING_DOT; n]),
            },
            Kind::Inline(width) => Self::Inline {
                width,
                bytes: vec![0; n * width],
                lens: vec![0; n],
            },
            Kind::Long => Self::StrL(vec![StrLValue::Text(String::new()); n]),
        }
    }

    fn as_mut(&mut self) -> CellsMut<'_> {
        match self {
            Self::Byte(cells) => CellsMut::Byte(cells),
            Self::Int(cells) => CellsMut::Int(cells),
            Self::Long(cells) => CellsMut::Long(cells),
            Self::Float(cells) => CellsMut::Float(cells),
            Self::Double(cells) => CellsMut::Double(cells),
            Self::Inline { width, bytes, lens } => CellsMut::Inline {
                width: *width,
                bytes,
                lens,
            },
            Self::StrL(cells) => CellsMut::StrL(cells),
        }
    }

    fn into_column(self, has_missing: bool) -> ColumnData {
        let hint = Some(has_missing);
        match self {
            Self::Byte(cells) => ColumnData::Byte(PackedCol::from_vec_with_hint(cells, hint)),
            Self::Int(cells) => ColumnData::Int(PackedCol::from_vec_with_hint(cells, hint)),
            Self::Long(cells) => ColumnData::Long(PackedCol::from_vec_with_hint(cells, hint)),
            Self::Float(cells) => ColumnData::Float(PackedCol::from_vec_with_hint(cells, hint)),
            Self::Double(cells) => ColumnData::Double(PackedCol::from_vec_with_hint(cells, hint)),
            Self::Inline { width, bytes, lens } => ColumnData::Str(
                FixedStrColumn::from_fixed_raw_parts(width as u16, bytes, lens),
            ),
            Self::StrL(cells) => ColumnData::StrL(cells),
        }
    }
}

impl CellsMut<'_> {
    /// Takes the first `n` rows off.
    fn take_rows(&mut self, n: usize) -> Self {
        fn take<'a, T>(cells: &mut &'a mut [T], n: usize) -> &'a mut [T] {
            cells.split_off_mut(..n).expect("a run has its rows")
        }
        match self {
            Self::Byte(cells) => Self::Byte(take(cells, n)),
            Self::Int(cells) => Self::Int(take(cells, n)),
            Self::Long(cells) => Self::Long(take(cells, n)),
            Self::Float(cells) => Self::Float(take(cells, n)),
            Self::Double(cells) => Self::Double(take(cells, n)),
            Self::Inline { width, bytes, lens } => Self::Inline {
                width: *width,
                bytes: take(bytes, n * *width),
                lens: take(lens, n),
            },
            Self::StrL(cells) => Self::StrL(take(cells, n)),
        }
    }

    /// Writes the cells of `column` into these rows.
    fn fill<'c>(
        &mut self,
        column: impl Iterator<Item = &'c [u8]>,
        kind: Kind,
        as_double: bool,
        found: &mut Found,
    ) {
        let forced = matches!(kind, Kind::Number { forced: true, .. });
        match self {
            Self::Byte(out) => fill_numbers(out, column, forced, as_double, found),
            Self::Int(out) => fill_numbers(out, column, forced, as_double, found),
            Self::Long(out) => fill_numbers(out, column, forced, as_double, found),
            Self::Float(out) => fill_numbers(out, column, forced, as_double, found),
            Self::Double(out) => fill_numbers(out, column, forced, as_double, found),
            Self::Inline { width, bytes, lens } => {
                let places = bytes.chunks_exact_mut(*width).zip(lens.iter_mut());
                for ((bytes, len), cell) in places.zip(column) {
                    // A string ends at its first zero byte.
                    let end = cell.iter().position(|&b| b == 0).unwrap_or(cell.len());
                    bytes[..end].copy_from_slice(&cell[..end]);
                    *len = end as u8;
                }
            }
            Self::StrL(out) => {
                for (out, cell) in out.iter_mut().zip(column) {
                    *out = match std::str::from_utf8(cell) {
                        Ok(text) if !cell.contains(&0) => StrLValue::Text(text.to_string()),
                        _ => StrLValue::Binary(cell.to_vec()),
                    };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::StripQuotesMode;
    use super::*;

    /// Numbers from a fixed sequence.
    fn sequence(seed: u64) -> impl FnMut(usize) -> usize {
        let mut state = seed;
        move |n| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as usize % n
        }
    }

    fn parse(text: &str, rules: CellRules, threads: usize, block_bytes: usize) -> DelimitedTable {
        let (path, cancel) = (Path::new("t.csv"), CancelToken::new());
        let text = text.as_bytes().to_vec();
        DelimitedTable::parse_in_blocks(text, rules, path, threads, &cancel, block_bytes).unwrap()
    }

    fn cells(table: &DelimitedTable) -> Vec<Vec<String>> {
        let line = |line| (0..table.width(line)).map(move |col| table.cell(line, col).to_string());
        (0..table.n_lines()).map(|n| line(n).collect()).collect()
    }

    const RULES: CellRules = CellRules {
        delim: b',',
        collapse_delim: false,
        bind_quotes: BindQuotesMode::Loose,
        strip_quotes: StripQuotesMode::Default,
    };

    fn all_rules() -> Vec<CellRules> {
        let mut all = Vec::new();
        for bind_quotes in [
            BindQuotesMode::Loose,
            BindQuotesMode::NoBind,
            BindQuotesMode::Strict,
        ] {
            for strip_quotes in [
                StripQuotesMode::Default,
                StripQuotesMode::Yes,
                StripQuotesMode::No,
            ] {
                for (delim, collapse_delim) in [(b',', false), (b' ', true), (b'"', false)] {
                    all.push(CellRules {
                        delim,
                        collapse_delim,
                        bind_quotes,
                        strip_quotes,
                    });
                }
            }
        }
        all
    }

    /// Where the text is cut into blocks makes no difference, whatever is there.
    #[test]
    fn block_borders_do_not_matter() {
        const PIECES: [&str; 16] = [
            "a",
            "12",
            ",",
            ",",
            " ",
            "\"",
            "\"",
            "\"\"",
            "\n",
            "\n",
            "\r",
            "\r\n",
            "\n\n",
            "é",
            "\u{feff}",
            "\"b,\nc\",",
        ];
        let mut next = sequence(11);
        for case in 0..500 {
            let len = next(40) + 1;
            let text: String = (0..len).map(|_| PIECES[next(PIECES.len())]).collect();
            for rules in all_rules() {
                let whole = cells(&parse(&text, rules, 1, usize::MAX));
                let block_bytes = [1, 2, 3, 5, 9, 30][case % 6];
                let cut = cells(&parse(&text, rules, 1 + case % 3, block_bytes));
                assert_eq!(cut, whole, "{text:?} {rules:?} blocks of {block_bytes}");
            }
        }
    }

    /// `bindquotes(strict)` reads records as the `csv` crate does.
    #[test]
    fn strict_records_are_those_of_the_csv_reader() {
        const PIECES: [&str; 9] = ["a", "1", ",", ",", "\"", "\"", "\n", "\r\n", "\r"];
        let rules = CellRules {
            bind_quotes: BindQuotesMode::Strict,
            ..RULES
        };
        let mut next = sequence(5);
        for _ in 0..3_000 {
            let len = next(20) + 1;
            let text: String = (0..len).map(|_| PIECES[next(PIECES.len())]).collect();
            let mut reader = csv::ReaderBuilder::new()
                .has_headers(false)
                .flexible(true)
                .from_reader(text.as_bytes());
            let record = |record: csv::StringRecord| -> Vec<String> {
                let cells = record.iter();
                cells.map(|cell| cell.replace("\r\n", "\r")).collect()
            };
            let expected: Vec<_> = reader.records().map(|r| record(r.unwrap())).collect();
            assert_eq!(cells(&parse(&text, rules, 2, 4)), expected, "{text:?}");
        }
    }

    #[test]
    fn plain_numbers_are_read_as_by_the_full_parser() {
        let mut next = sequence(3);
        let mut plain = 0;
        for _ in 0..40_000 {
            let len = next(21) + 1;
            let mut text: Vec<u8> = (0..len).map(|_| b'0' + next(10) as u8).collect();
            if next(4) > 0 {
                text[next(len)] = b'.';
            }
            if next(3) == 0 {
                text.insert(0, b"+-"[next(2)]);
            }
            if next(20) == 0 {
                text[next(len)] = b".-+e, a"[next(7)];
            }
            let Some(cell) = Cell::read_plain(&text) else {
                continue;
            };
            plain += 1;
            let text = std::str::from_utf8(&text).unwrap();
            let Some(StataNum::Finite(v)) = parse_delimited_cell(text) else {
                panic!("{text} is not a number");
            };
            let read = match cell {
                Cell::Whole(v) => f64::from(v),
                Cell::Number(v) => v,
                other => panic!("{text} is {other:?}"),
            };
            assert_eq!(read.to_bits(), v.to_bits(), "{text}");
            assert_eq!(cell, Cell::of_number(v), "{text}");
        }
        assert!(plain > 20_000);
        for text in ["", ".", "+", "-.", "1.2.3", "9007199254740992", "1e5"] {
            assert_eq!(Cell::read_plain(text.as_bytes()), None, "{text}");
        }
    }

    /// A column that needs a wider type, or turns to text, only in one of its many rows.
    #[test]
    fn one_cell_decides_the_type() {
        const N: usize = 35_000;
        let cancel = CancelToken::new();
        for (cell, ty) in [
            ("7", StataStorageType::Byte),
            ("101", StataStorageType::Int),
            ("32741", StataStorageType::Long),
            ("1.5", StataStorageType::Float),
            ("2147483621", StataStorageType::Double),
            ("1e39", StataStorageType::Double),
            (".b", StataStorageType::Byte),
            ("x", StataStorageType::Str(2)),
        ] {
            for at in [0, 17_234, N - 1] {
                let line = |i| format!("{},{i}\n", if i == at { cell } else { "12" });
                let text: String = (0..N).map(line).collect();
                let table = parse(&text, RULES, 4, 5_000);
                let rows = table.rows(0..table.n_lines());
                let plans = [ColumnPlan::Numbers(StataStorageType::Byte); 2];
                let storage = |_, longest| StringStorage::Fixed(longest);
                let columns = table
                    .read_columns(&rows, &plans, false, storage, &cancel)
                    .unwrap();
                assert_eq!(columns[0].storage_type(), ty, "{cell} in row {at}");
                let shown = |row: usize| match &columns[0] {
                    ColumnData::Str(cells) => format!("{:?}", cells.bytes_at(row)),
                    numbers => format!("{:?}", numbers.get_num(row).unwrap()),
                };
                let expected = |text: &str| match columns[0] {
                    ColumnData::Str(_) => format!("{:?}", text.as_bytes()),
                    _ => format!("{:?}", parse_delimited_cell(text).unwrap()),
                };
                assert_eq!(shown(at), expected(cell));
                assert_eq!(shown((at + 1) % N), expected("12"));
                let last = StataNum::Finite((N - 1) as f64);
                assert_eq!(columns[1].get_num(N - 1), Some(last));
            }
        }
    }

    /// A break stops the reading, and the error is that of a break.
    #[test]
    fn a_break_stops_the_reading() {
        let cancel = CancelToken::new();
        cancel.cancel();
        for bind_quotes in [BindQuotesMode::Loose, BindQuotesMode::Strict] {
            let rules = CellRules {
                bind_quotes,
                ..RULES
            };
            let text = b"1,2\n".repeat(1_000);
            let table = DelimitedTable::parse(text, rules, Path::new("t.csv"), 2, &cancel);
            assert_eq!(table.err().map(|e| e.rc()), Some(1));
        }
    }
}
