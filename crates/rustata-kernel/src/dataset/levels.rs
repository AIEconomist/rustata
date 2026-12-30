//! Numbers the distinct values ("levels") of one column without sorting its rows.
//!
//! Commands that list or count the levels of a column need each row's level and the ascending
//! order of the levels. A column usually has few levels, so only these are sorted, not the rows.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::hash::Hash;
use std::ops::Range;

use super::{ColumnData, FxBuildHasher, PackedCol, PackedNum, StataDataset};

/// Beyond this many levels a hash table is slower than grouping the rows by sorting.
const MAX_HASHED_LEVELS: usize = 1 << 16;

/// The distinct values of a column among the selected rows, in ascending Stata order.
pub(crate) struct ColumnLevels {
    /// Level of each row, counted from 0; [`Self::NONE`] for a row that is not selected.
    pub(crate) codes: Vec<u32>,
    /// The first selected row of each level.
    pub(crate) first_rows: Vec<usize>,
}

impl ColumnLevels {
    pub(crate) const NONE: u32 = u32::MAX;
}

/// The levels of a column when only their values matter.
pub(crate) struct LevelRows {
    /// The first selected row of each level, in the ascending order of the levels.
    pub(crate) first_rows: Vec<usize>,
}

/// The rows from the first to the last selected one, so that a command on `in 501/550` reads the cells
/// of these rows only.
fn selected_span(selected: &[bool]) -> Range<usize> {
    const BLOCK: usize = 256;
    // Without a branch per row, so that the compiler checks many rows at once.
    let any = |rows: &[bool]| rows.iter().fold(false, |any, &on| any | on);
    let Some(before) = selected.chunks(BLOCK).position(any) else {
        return 0..0;
    };
    let mut rows = before * BLOCK..selected.len();
    let behind = selected.rchunks(BLOCK).take_while(|&rows| !any(rows));
    rows.end -= behind.count() * BLOCK;
    while !selected[rows.start] {
        rows.start += 1;
    }
    while !selected[rows.end - 1] {
        rows.end -= 1;
    }
    rows
}

impl StataDataset {
    /// The levels of variable number `column` among the rows with `selected[row]`.
    pub(crate) fn column_levels(
        &self,
        column: usize,
        selected: &[bool],
        threads: usize,
    ) -> ColumnLevels {
        let mut codes = Vec::new();
        let few = self.variables[column]
            .data()
            .first_rows(selected, Some(&mut codes));
        let first_rows = few.unwrap_or_else(|| {
            let rows: Vec<usize> = selected_span(selected).filter(|&r| selected[r]).collect();
            let groups = self.group_rows_sorted_with_threads(&[column], &rows, threads);
            codes.clear();
            codes.resize(selected.len(), ColumnLevels::NONE);
            for (level, group) in (0..).zip(&groups) {
                for &row in group {
                    codes[row] = level;
                }
            }
            groups.iter().map(|group| group[0]).collect()
        });
        ColumnLevels { codes, first_rows }
    }
}

impl ColumnData {
    /// How many rows are missing (`""` for a string).
    pub(crate) fn count_missing(&self) -> usize {
        fn numeric<P: PackedNum>(cells: &PackedCol<P>) -> usize {
            let missing = cells.as_slice().iter().filter(|cell| cell.is_missing());
            missing.count()
        }
        match self {
            Self::Byte(cells) => numeric(cells),
            Self::Int(cells) => numeric(cells),
            Self::Long(cells) => numeric(cells),
            Self::Float(cells) => numeric(cells),
            Self::Double(cells) => numeric(cells),
            Self::Str(cells) => (0..self.len())
                .filter(|&row| cells.is_row_empty(row))
                .count(),
            Self::StrL(cells) => {
                let missing = cells.iter().filter(|cell| cell.as_bytes().is_empty());
                missing.count()
            }
        }
    }
}

impl ColumnData {
    /// The levels among the selected rows, or `None` when there are so many that sorting the rows
    /// is as fast.
    pub(crate) fn few_levels(&self, selected: &[bool]) -> Option<LevelRows> {
        let first_rows = self.first_rows(selected, None)?;
        Some(LevelRows { first_rows })
    }

    /// The first row of each level, and in `codes`, which is empty, the level of each row.
    fn first_rows(
        &self,
        selected: &[bool],
        mut codes: Option<&mut Vec<u32>>,
    ) -> Option<Vec<usize>> {
        let span = selected_span(selected);
        let n_rows = selected.len();
        let selected = &selected[span.clone()];
        if let Some(codes) = &mut codes {
            codes.reserve_exact(n_rows);
            codes.resize(span.start, ColumnLevels::NONE);
        }
        let given = codes.as_deref_mut();
        let start = span.start;
        let mut first_rows = match self {
            Self::Byte(cells) => numeric_levels(&cells[span], selected, n_rows, given),
            Self::Int(cells) => numeric_levels(&cells[span], selected, n_rows, given),
            Self::Long(cells) => numeric_levels(&cells[span], selected, n_rows, given),
            Self::Float(cells) => numeric_levels(&cells[span], selected, n_rows, given),
            Self::Double(cells) => numeric_levels(&cells[span], selected, n_rows, given),
            Self::Str(cells) => hashed_levels(selected, |row| cells.bytes_at(start + row), given),
            Self::StrL(cells) => {
                hashed_levels(selected, |row| cells[start + row].as_bytes(), given)
            }
        }?;
        for row in &mut first_rows {
            *row += start;
        }
        if let Some(codes) = codes {
            codes.resize(n_rows, ColumnLevels::NONE);
        }
        Some(first_rows)
    }

    /// Unselect the rows whose value is missing (`""` for a string).
    pub(crate) fn unselect_missing(&self, selected: &mut [bool]) {
        fn numeric<P: PackedNum>(cells: &[P], selected: &mut [bool]) {
            for (on, cell) in selected.iter_mut().zip(cells) {
                *on &= !cell.is_missing();
            }
        }
        let span = selected_span(selected);
        let start = span.start;
        let selected = &mut selected[span.clone()];
        match self {
            Self::Byte(cells) => numeric(&cells[span], selected),
            Self::Int(cells) => numeric(&cells[span], selected),
            Self::Long(cells) => numeric(&cells[span], selected),
            Self::Float(cells) => numeric(&cells[span], selected),
            Self::Double(cells) => numeric(&cells[span], selected),
            Self::Str(cells) => {
                for (row, on) in (start..).zip(selected) {
                    *on = *on && !cells.is_row_empty(row);
                }
            }
            Self::StrL(cells) => {
                for (on, cell) in selected.iter_mut().zip(&cells[span]) {
                    *on = *on && !cell.as_bytes().is_empty();
                }
            }
        }
    }
}

impl ColumnData {
    /// The values of a numeric column; NaN where they are missing or the row is not selected.
    pub(crate) fn values_or_nan(&self, selected: &[bool]) -> Vec<f64> {
        fn numeric<P: PackedNum>(cells: &PackedCol<P>, selected: &[bool]) -> Vec<f64> {
            let value = |(cell, &on): (&P, &bool)| match cell.finite_f64() {
                // Adding 0 makes 0 of a stored -0, like `to_stata_num`.
                Some(v) if on => v + 0.0,
                _ => f64::NAN,
            };
            cells.as_slice().iter().zip(selected).map(value).collect()
        }
        match self {
            Self::Byte(cells) => numeric(cells, selected),
            Self::Int(cells) => numeric(cells, selected),
            Self::Long(cells) => numeric(cells, selected),
            Self::Float(cells) => numeric(cells, selected),
            Self::Double(cells) => numeric(cells, selected),
            Self::Str(_) | Self::StrL(_) => vec![f64::NAN; selected.len()],
        }
    }
}

/// The first row of each level of numeric `cells`, some neighbouring rows of the `n_rows` of a column,
/// and the levels behind `codes`: by position when the values lie close together (`byte`, `int` and
/// `long` codes, years), else by hashing.
fn numeric_levels<P: PackedNum>(
    cells: &[P],
    selected: &[bool],
    n_rows: usize,
    codes: Option<&mut Vec<u32>>,
) -> Option<Vec<usize>> {
    let chosen = || cells.iter().zip(selected).filter(|(_, on)| **on);
    let (low, high) = chosen().fold((u64::MAX, 0), |(low, high), (cell, _)| {
        let key = cell.sort_key();
        (low.min(key), high.max(key))
    });
    // A table much longer than the rows read would take most of the time.
    let longest_table = n_rows.min(16 * cells.len()).max(256);
    if high.saturating_sub(low) >= longest_table as u64 {
        return hashed_levels(selected, |row| cells[row].sort_key(), codes);
    }
    let place = |cell: &P| (cell.sort_key() - low) as usize;
    // The first row of each value, then its level.
    let mut table = vec![usize::MAX; high.saturating_sub(low) as usize + 1];
    for (row, (cell, _)) in cells
        .iter()
        .zip(selected)
        .enumerate()
        .filter(|(_, (_, on))| **on)
    {
        let first = &mut table[place(cell)];
        *first = row.min(*first);
    }
    let mut first_rows = Vec::new();
    for entry in table.iter_mut().filter(|first| **first != usize::MAX) {
        first_rows.push(std::mem::replace(entry, first_rows.len()));
    }
    if let Some(codes) = codes {
        codes.extend(cells.iter().zip(selected).map(|(cell, &on)| {
            if on {
                table[place(cell)] as u32
            } else {
                ColumnLevels::NONE
            }
        }));
    }
    Some(first_rows)
}

/// The first row of each level, by the key of each row, and the levels behind `codes`; `None` when
/// there are too many levels.
fn hashed_levels<K: Copy + Hash + Ord>(
    selected: &[bool],
    key_at: impl Fn(usize) -> K,
    codes: Option<&mut Vec<u32>>,
) -> Option<Vec<usize>> {
    let mut codes = codes.map(|codes| {
        let start = codes.len();
        codes.resize(start + selected.len(), ColumnLevels::NONE);
        &mut codes[start..]
    });
    let mut numbers: HashMap<K, u32, FxBuildHasher> = HashMap::default();
    // Key and first row of each level, in the order of their first rows.
    let mut found: Vec<(K, usize)> = Vec::new();
    for (row, _) in selected.iter().enumerate().filter(|(_, on)| **on) {
        let key = key_at(row);
        let number = match numbers.entry(key) {
            Entry::Occupied(number) => *number.get(),
            Entry::Vacant(_) if found.len() == MAX_HASHED_LEVELS => return None,
            Entry::Vacant(slot) => {
                found.push((key, row));
                *slot.insert(found.len() as u32 - 1)
            }
        };
        if let Some(codes) = &mut codes {
            codes[row] = number;
        }
    }
    let mut order: Vec<usize> = (0..found.len()).collect();
    order.sort_unstable_by_key(|&number| found[number].0);
    if let Some(codes) = codes {
        let mut levels = vec![0; found.len()];
        for (level, &number) in (0..).zip(&order) {
            levels[number] = level;
        }
        for code in codes.iter_mut().filter(|code| **code != ColumnLevels::NONE) {
            *code = levels[*code as usize];
        }
    }
    Some(order.iter().map(|&number| found[number].1).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::{
        PackedDouble, StataNum, StataStorageType, StataValue, StataVariable, StrLValue,
    };
    use crate::session::StataMissing;

    /// The levels by sorting all rows, as a check.
    fn by_sorting(data: &ColumnData, selected: &[bool]) -> (Vec<u32>, Vec<usize>) {
        let mut rows: Vec<usize> = (0..selected.len()).filter(|&row| selected[row]).collect();
        rows.sort_by(|&a, &b| data.cmp_rows(a, b).then(a.cmp(&b)));
        let mut codes = vec![ColumnLevels::NONE; selected.len()];
        let mut first_rows: Vec<usize> = Vec::new();
        for row in rows {
            if first_rows
                .last()
                .is_none_or(|&first| data.cmp_rows(first, row).is_ne())
            {
                first_rows.push(row);
            }
            codes[row] = first_rows.len() as u32 - 1;
        }
        (codes, first_rows)
    }

    fn check(name: &str, values: Vec<StataValue>, storage: StataStorageType) {
        let mut data = ColumnData::empty_of_type(storage, values.len());
        for (row, value) in values.into_iter().enumerate() {
            data.set_value(row, value).unwrap();
        }
        check_column(name, data);
    }

    fn check_column(name: &str, data: ColumnData) {
        let n = data.len();
        let mut dataset = StataDataset::with_obs(n);
        dataset.add_variable(StataVariable::new("x", data)).unwrap();
        let data = dataset.variables()[0].data();
        let mut present = vec![true; n];
        data.unselect_missing(&mut present);
        for (row, &on) in present.iter().enumerate() {
            let missing = crate::commands::vars_egen::value_is_missing(&data.get(row).unwrap());
            assert_eq!(on, !missing, "{name}: missing in row {row}");
        }
        let some: Vec<bool> = (0..n).map(|row| row % 3 != 0).collect();
        for (row, value) in data.values_or_nan(&some).into_iter().enumerate() {
            let expected = match data.get_num(row) {
                Some(StataNum::Finite(v)) if some[row] => v,
                _ => f64::NAN,
            };
            assert_eq!(value.to_bits(), expected.to_bits(), "{name}: row {row}");
        }
        let within = |from: usize, to: usize| -> Vec<bool> {
            (0..n)
                .map(|row| (from..to).contains(&row) && row % 4 != 1)
                .collect()
        };
        let narrow = [
            within(n / 3, n / 2),
            within(n / 3, n / 3 + 9),
            within(n.saturating_sub(2), n),
        ];
        let wide = [present.clone(), vec![true; n], some, vec![false; n]];
        for selected in wide.into_iter().chain(narrow) {
            let mut used = selected.clone();
            data.unselect_missing(&mut used);
            let both = selected.iter().zip(&present).map(|(&a, &b)| a && b);
            assert!(used.iter().copied().eq(both), "{name}: missing values");
            let expected = by_sorting(data, &selected);
            if let Some(few) = data.few_levels(&selected) {
                assert!(few.first_rows == expected.1, "{name}: rows without codes");
            }
            for threads in [1, 4] {
                let levels = dataset.column_levels(0, &selected, threads);
                assert!(levels.codes == expected.0, "{name}: codes");
                assert!(levels.first_rows == expected.1, "{name}: first rows");
            }
        }
    }

    #[test]
    fn the_span_goes_from_the_first_to_the_last_selected_row() {
        for n in [0, 1, 255, 256, 257, 700, 1_024] {
            let mut selected = vec![false; n];
            assert_eq!(selected_span(&selected), 0..0);
            for (first, last) in [
                (0, 0),
                (0, n),
                (n / 2, n / 2),
                (3, n),
                (255, 256),
                (300, 600),
            ] {
                let (first, last) = (
                    first.min(n.saturating_sub(1)),
                    last.min(n.saturating_sub(1)),
                );
                if n > 0 && first <= last {
                    selected.fill(false);
                    selected[first] = true;
                    selected[last] = true;
                    assert_eq!(selected_span(&selected), first..last + 1);
                }
            }
        }
    }

    /// More rows with different values than are hashed.
    const MANY: usize = 75_000;

    #[test]
    fn number_levels_equal_those_of_a_sort() {
        use StataStorageType::{Byte, Double, Float, Int, Long};
        let numbers = |n: usize, value: fn(usize) -> f64| -> Vec<StataValue> {
            let cell = |row: usize| match row % 11 {
                7 => StataNum::Missing(StataMissing::ALL[row % 27]),
                _ => StataNum::Finite(value(row)),
            };
            (0..n).map(|row| StataValue::Numeric(cell(row))).collect()
        };
        for storage in [Byte, Int, Long, Float, Double] {
            for n in [0, 1, 2, 300] {
                let values = numbers(n, |row| (row * 7 % 5) as f64 - 2.0);
                check("few levels", values, storage);
            }
        }
        let zeros = (0..50).map(|row| PackedDouble::from_raw([-0.0, 0.0, 1.5][row % 3]));
        let zeros = PackedCol::from_vec_with_hint(zeros.collect(), None);
        check_column("signed zeros", ColumnData::Double(zeros));
        let far_apart = numbers(900, |row| (row % 40) as f64 * 5e7);
        check("far apart", far_apart, Long);
        let dense = numbers(3_000, |row| (row * 7 % 2_003) as f64);
        check("a dense range", dense, Long);
        let many = numbers(MANY, |row| (row * 977 % 90_001) as f64 * 20.0);
        check("many levels", many, Double);
    }

    #[test]
    fn text_levels_equal_those_of_a_sort() {
        use StataStorageType::{Str, StrL};
        let texts = |n: usize, levels: usize| -> Vec<Vec<u8>> {
            let text = |row: usize| match row * 31 % levels {
                0 => Vec::new(),
                1 => vec![0xff, b'a'],
                2 => "é".into(),
                k => format!("{k:width$}", width = k % 13).into_bytes(),
            };
            (0..n).map(text).collect()
        };
        for (n, levels) in [(0, 9), (1, 9), (400, 40), (MANY, 90_001)] {
            let long = |text| StataValue::StrL(StrLValue::Binary(text));
            check(
                "strL",
                texts(n, levels).into_iter().map(long).collect(),
                StrL,
            );
            for width in [5, 40] {
                if n < MANY || width == 40 {
                    let values = texts(n, levels)
                        .into_iter()
                        .map(StataValue::StrBytes)
                        .collect();
                    check("fixed strings", values, Str(width));
                }
            }
        }
    }

    #[test]
    fn missing_cells_of_all_types_are_counted() {
        use StataStorageType::{Byte, Double, Float, Int, Long, Str, StrL};
        for storage in [Byte, Int, Long, Float, Double, Str(5), Str(40), StrL] {
            let mut data = ColumnData::empty_of_type(storage, 100);
            for row in (0..100).step_by(3) {
                let value = match (storage.is_string(), row % 2) {
                    (true, 0) => StataValue::StrBytes(b"a".to_vec()),
                    (true, _) => StataValue::StrBytes(Vec::new()),
                    (false, 0) => StataValue::Numeric(StataNum::Finite(0.0)),
                    (false, _) => StataValue::Numeric(StataNum::Missing(StataMissing::B)),
                };
                data.set_value(row, value).unwrap();
            }
            assert_eq!(data.count_missing(), 100 - 17, "{storage:?}");
        }
    }
}
