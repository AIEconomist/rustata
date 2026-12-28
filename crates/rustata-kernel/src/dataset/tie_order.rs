//! The order that `sort` gives to rows with equal keys.
//!
//! Stata's `sort` is not stable. It shuffles the rows with random numbers of its own
//! (`set sortseed`) and runs a quicksort over them, one key after the other. Which of two equal
//! rows comes first follows from both, and so does every result that depends on it, such as
//! `bysort id: keep if _n == 1`.
//!
//! Black-box Stata 19.5: the random numbers, the shuffle and the steps of the quicksort were
//! found from the orders it gives, with up to 400,000 rows and several keys.

use rustata_mata::sort_order::SortStream;

use super::ColumnData;

/// Puts rows with equal keys in the order of Stata. `order` holds the rows
/// `first..first + order.len()` sorted by `keys`, equal ones as they were.
pub(crate) fn place_ties(
    order: &mut [usize],
    first: usize,
    keys: &[&ColumnData],
    stream: &mut SortStream,
    threads: usize,
) {
    let n = order.len();
    let Ok(rows) = u32::try_from(n) else {
        stream.skip_rows(n);
        return;
    };
    let Some(sorted) = Sorted::new(order, first, keys, threads) else {
        stream.skip_rows(n);
        return;
    };
    let mut shuffled: Vec<u64> = match keys.len() {
        1 => (0..rows)
            .map(|row| keyed(sorted.group[row as usize], row))
            .collect(),
        _ => {
            let starts = sorted.starts(0..n, 0);
            (0..rows)
                .map(|row| keyed(starts[sorted.group[row as usize] as usize], row))
                .collect()
        }
    };
    stream.shuffle(&mut shuffled);
    let parallel = threads > 1 && n >= PARALLEL_ROWS;
    #[cfg(not(target_arch = "wasm32"))]
    let done = parallel
        && crate::parallel::try_run_in_pool(threads, || sorted.sort(&mut shuffled, 0, 0, true))
            .is_some();
    #[cfg(target_arch = "wasm32")]
    let done = parallel && false;
    if !done {
        sorted.sort(&mut shuffled, 0, 0, false);
    }
    for (place, x) in order.iter_mut().zip(shuffled) {
        *place = first + row_of(x);
    }
}

/// Puts equal rows in the order in which they stand at the end of a `sortpreserve` program.
/// `order` holds all rows sorted by `keys`, which end with the place that each row had before.
/// Only rows that the program added are equal in all of them.
pub(crate) fn place_added_rows(order: &mut [usize], keys: &[&ColumnData], stream: &mut SortStream) {
    let n = order.len();
    if u32::try_from(n).is_err() {
        stream.skip_rows(n);
        return;
    }
    let mut group = vec![0; n];
    let mut last = 0;
    for pair in order.windows(2) {
        last += u32::from(
            keys.iter()
                .any(|key| key.cmp_rows(pair[0], pair[1]).is_ne()),
        );
        group[pair[1]] = last;
    }
    // Rows that never rise are turned around without random numbers.
    if group.is_sorted_by(|a, b| a >= b) {
        for (place, row) in order.iter_mut().rev().zip(0..) {
            *place = row;
        }
        return;
    }
    if last as usize + 1 == n {
        stream.skip_rows(n);
        return;
    }
    let mut rows: Vec<u64> = (0..)
        .zip(&group)
        .map(|(row, &key)| keyed(key, row))
        .collect();
    stream.shuffle(&mut rows);
    last_as_pivot(&mut rows);
    for (place, x) in order.iter_mut().zip(rows) {
        *place = row_of(x);
    }
}

/// The quicksort behind [`place_added_rows`]: the last row is the pivot. Where the two sides meet
/// at a row equal to it, the equal rows on both sides are done.
fn last_as_pivot(a: &mut [u64]) {
    if a.len() < 2 {
        return;
    }
    let last = a.len() - 1;
    let pivot = key_of(a[last]);
    let (mut left, mut right) = (0, last);
    loop {
        while key_of(a[left]) < pivot {
            left += 1;
        }
        while right > 0 && key_of(a[right - 1]) > pivot {
            right -= 1;
        }
        if left + 1 >= right {
            break;
        }
        a.swap(left, right - 1);
        left += 1;
        right -= 1;
    }
    let mut before = right;
    if left < last && key_of(a[left]) == pivot {
        while left < last && key_of(a[left]) == pivot {
            left += 1;
        }
        while before > 0 && key_of(a[before - 1]) == pivot {
            before -= 1;
        }
    }
    a.swap(left, last);
    let before = before.min(left);
    last_as_pivot(&mut a[..before]);
    last_as_pivot(&mut a[left + 1..]);
}

/// Parts with fewer rows are not worth a task of their own.
const PARALLEL_ROWS: usize = 16_384;

const fn keyed(key: u32, row: u32) -> u64 {
    (key as u64) << 32 | row as u64
}

const fn key_of(x: u64) -> u32 {
    (x >> 32) as u32
}

const fn row_of(x: u64) -> usize {
    x as u32 as usize
}

/// Rows sorted by all keys: which of them are equal, and where the sort has to end.
struct Sorted {
    /// The rows in a stable order, counted from the first one.
    order: Vec<u32>,
    /// By place: the first key that differs from the place before, or the number of keys.
    change: Vec<u16>,
    keys: u16,
    /// By place: how many places up to this one have a row equal to the one before.
    ties: Vec<u32>,
    /// By row: the first place of the rows that are equal to it.
    group: Vec<u32>,
}

impl Sorted {
    /// `None` when no two rows are equal.
    fn new(order: &[usize], first: usize, columns: &[&ColumnData], threads: usize) -> Option<Self> {
        let keys = u16::try_from(columns.len()).ok()?;
        if order.len() < 2 {
            return None;
        }
        let mut change = vec![keys; order.len()];
        change[0] = 0;
        let parts = change[1..].chunks_mut(PARALLEL_ROWS);
        let parts = (0..).step_by(PARALLEL_ROWS).zip(parts).collect();
        crate::parallel::for_each_task(threads, parts, |(start, part): (usize, &mut [u16])| {
            for (key, column) in (0..).zip(columns) {
                for (pair, change) in order[start..].windows(2).zip(&mut *part) {
                    if *change == keys && column.cmp_rows(pair[0], pair[1]).is_ne() {
                        *change = key;
                    }
                }
            }
        });
        if !change.contains(&keys) {
            return None;
        }
        let order: Vec<u32> = order.iter().map(|&row| (row - first) as u32).collect();
        let mut group = vec![0; order.len()];
        let (mut start, mut count) = (0, 0);
        let mut ties = Vec::with_capacity(order.len());
        for (place, (&row, &change)) in (0..).zip(order.iter().zip(&change)) {
            if change < keys {
                start = place;
            } else {
                count += 1;
            }
            ties.push(count);
            group[row as usize] = start;
        }
        Some(Self {
            order,
            change,
            keys,
            ties,
            group,
        })
    }

    /// For each of the `places` the first place that has the same values up to `key`.
    fn starts(&self, places: std::ops::Range<usize>, key: u16) -> Vec<u32> {
        let mut start = places.start as u32;
        (places.start as u32..)
            .zip(&self.change[places])
            .map(|(place, &change)| {
                if change <= key {
                    start = place;
                }
                start
            })
            .collect()
    }

    /// Sorts `part`, which ends up at the places from `at` on, by `key` and the keys behind it.
    /// Its rows are equal in the keys before that.
    fn sort(&self, part: &mut [u64], at: usize, key: u16, parallel: bool) {
        let n = part.len();
        if n < 2 {
            return;
        }
        // Without equal rows there is only one order.
        if self.ties[at] == self.ties[at + n - 1] {
            for (x, &row) in part.iter_mut().zip(&self.order[at..]) {
                *x = row.into();
            }
            return;
        }
        if n < 8 {
            // An insertion sort key by key is one by all keys.
            for x in &mut *part {
                *x = keyed(self.group[row_of(*x)], *x as u32);
            }
            part.sort_by_key(|&x| key_of(x));
            return;
        }
        let (left, right) = partition(part);
        let (part, last) = part.split_at_mut(n - right);
        let (before, equal) = part.split_at_mut(left);
        let equal_at = at + left;
        let sort_equal = |equal: &mut [u64]| {
            if key + 1 < self.keys && self.ties[equal_at] < self.ties[equal_at + equal.len() - 1] {
                let starts = self.starts(equal_at..equal_at + equal.len(), key + 1);
                for x in &mut *equal {
                    let place = self.group[row_of(*x)] as usize;
                    *x = keyed(starts[place - equal_at], *x as u32);
                }
                self.sort(equal, equal_at, key + 1, parallel);
            } else if key + 1 < self.keys {
                self.sort(equal, equal_at, key + 1, false);
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        if parallel && n >= PARALLEL_ROWS {
            rayon::join(
                || self.sort(before, at, key, true),
                || {
                    rayon::join(
                        || sort_equal(equal),
                        || self.sort(last, at + n - right, key, true),
                    )
                },
            );
            return;
        }
        self.sort(before, at, key, false);
        sort_equal(equal);
        self.sort(last, at + n - right, key, false);
    }
}

/// One step of the quicksort: puts the smaller values in front, the larger ones at the end, and
/// says how many there are of each. This is the partition of Bentley and McIlroy (1993) with the
/// median of three rows, which moves to the end.
fn partition(a: &mut [u64]) -> (usize, usize) {
    let last = a.len() - 1;
    let middle = last / 2;
    if key_of(a[0]) > key_of(a[middle]) {
        a.swap(0, middle);
    }
    if key_of(a[last]) < key_of(a[0]) {
        a.swap(0, last);
    } else if key_of(a[last]) > key_of(a[middle]) {
        a.swap(middle, last);
    }
    let pivot = key_of(a[last]);
    // Equal rows gather in `0..equal_left` and `equal_right..`; `left..right` is not looked at yet.
    let (mut left, mut right) = (0, last);
    while left < right && key_of(a[left]) == pivot {
        left += 1;
    }
    while left < right && key_of(a[right - 1]) == pivot {
        right -= 1;
    }
    let (mut equal_left, mut equal_right) = (left, right);
    loop {
        while left < right && key_of(a[left]) <= pivot {
            if key_of(a[left]) == pivot {
                a.swap(equal_left, left);
                equal_left += 1;
            }
            left += 1;
        }
        while left < right && key_of(a[right - 1]) >= pivot {
            if key_of(a[right - 1]) == pivot {
                equal_right -= 1;
                a.swap(equal_right, right - 1);
            }
            right -= 1;
        }
        if left == right {
            break;
        }
        a.swap(left, right - 1);
        left += 1;
        right -= 1;
    }
    let (smaller, larger) = (left - equal_left, equal_right - right);
    for i in 0..equal_left.min(smaller) {
        a.swap(i, left - 1 - i);
    }
    for i in 0..larger.min(a.len() - equal_right) {
        a.swap(left + i, last - i);
    }
    (smaller, larger)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataset::PackedLong;

    fn long(values: impl Iterator<Item = usize>) -> ColumnData {
        let cell = |v| PackedLong::try_finite(v as i32).expect("in range");
        ColumnData::Long(values.map(cell).collect::<Vec<_>>().into())
    }

    /// Sorts `n` rows by `keys` and gives their order and the state of the stream.
    fn sorted(n: usize, keys: &[ColumnData], seed: f64, threads: usize) -> (Vec<usize>, String) {
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&a, &b| {
            let by_key = keys.iter().map(|key| key.cmp_rows(a, b));
            by_key.fold(std::cmp::Ordering::Equal, std::cmp::Ordering::then)
        });
        let mut stream = SortStream::from_seed(seed).expect("valid seed");
        let keys: Vec<&ColumnData> = keys.iter().collect();
        place_ties(&mut order, 0, &keys, &mut stream, threads);
        (order, stream.code())
    }

    /// Black-box Stata 19.5: `set sortseed 777`, `sort a`, for `a = mod(_n, 3)` with 20 rows and
    /// `a = mod(7 * _n, 5)` with 40 rows.
    #[test]
    fn equal_rows_come_in_the_order_of_stata() {
        let (order, state) = sorted(20, &[long((1..=20).map(|i| i % 3))], 777.0, 1);
        let expected = [
            3, 18, 6, 12, 9, 15, 1, 7, 13, 10, 4, 19, 16, 11, 17, 14, 2, 20, 8, 5,
        ];
        assert_eq!(order, expected.map(|row| row - 1));
        assert!(state.starts_with("1952661577XZA"), "{state}");
        let (order, state) = sorted(40, &[long((1..=40).map(|i| 7 * i % 5))], 777.0, 1);
        let expected = [
            10, 40, 35, 25, 5, 15, 20, 30, 8, 18, 13, 28, 23, 33, 3, 38, 11, 16, 36, 1, 6, 26, 21,
            31, 24, 29, 39, 9, 19, 14, 34, 4, 17, 27, 32, 22, 12, 2, 7, 37,
        ];
        assert_eq!(order, expected.map(|row| row - 1));
        assert!(state.starts_with("298159497XZA"), "{state}");
    }

    /// Black-box Stata 19.5: the rows of `sortpreserve` programs that add rows and end with
    /// `set sortseed 701`. The keys stand in the order that the sort at the end sees; 99 is missing.
    #[test]
    fn added_rows_come_in_the_order_of_stata() {
        let check = |keys: &[&[usize]], expected: &[usize]| {
            let mut order: Vec<usize> = (0..expected.len()).collect();
            order.sort_by_key(|&row| keys.iter().map(|key| key[row]).collect::<Vec<_>>());
            let keys: Vec<_> = keys.iter().map(|key| long(key.iter().copied())).collect();
            let mut stream = SortStream::from_seed(701.0).expect("valid seed");
            place_added_rows(&mut order, &keys.iter().collect::<Vec<_>>(), &mut stream);
            let rows: Vec<usize> = order.iter().map(|row| row + 1).collect();
            assert_eq!(rows, expected);
        };
        check(
            &[&[3, 2, 3, 4, 1, 2, 1, 4, 4, 3, 2, 1]],
            &[5, 7, 12, 2, 11, 6, 3, 10, 1, 8, 9, 4],
        );
        check(
            &[&[4, 2, 3, 4, 1, 2, 5, 5, 6, 3, 1, 6]],
            &[11, 5, 2, 6, 10, 3, 4, 1, 8, 7, 9, 12],
        );
        check(
            &[
                &[2, 1, 0, 1, 1, 1, 0, 3, 2, 2, 1, 0, 2, 1, 3, 2],
                &[99, 99, 2, 3, 99, 4, 1, 8, 5, 99, 99, 99, 99, 99, 7, 6],
            ],
            &[7, 3, 12, 4, 6, 5, 11, 2, 14, 9, 16, 13, 1, 10, 15, 8],
        );
        check(&[&[3, 3, 2, 1]], &[4, 3, 2, 1]);
    }

    /// The numbers come from a model of the sort that gives Stata's order for up to 400,000 rows.
    #[test]
    fn several_keys_and_threads() {
        for (n, threads, sum) in [(3000, 1, 314_179), (50_000, 1, 91_293), (50_000, 4, 91_293)] {
            let first = long((0..n).map(|i| (i * i + 7 * i) % 11));
            let second = long((0..n).map(|i| i * 31 % 17));
            let (order, _) = sorted(n, &[first, second], 20131.0, threads);
            let places = (1..).zip(&order).map(|(place, row)| place * row);
            assert_eq!(
                places.sum::<usize>() % 1_000_003,
                sum,
                "{n} rows, {threads} threads"
            );
        }
    }

    #[test]
    fn rows_without_ties_move_the_stream_too() {
        for (rows, threads) in [(1, 1), (100, 1), (40_000, 4)] {
            let (order, state) = sorted(rows, &[long((0..rows).rev())], 5.0, threads);
            assert!(order.is_sorted_by(|a, b| a > b));
            let mut stream = SortStream::from_seed(5.0).expect("valid seed");
            stream.shuffle(&mut vec![0; rows]);
            assert_eq!(state, stream.code());
        }
    }

    #[test]
    fn seeds_and_state_codes() {
        let default = SortStream::default();
        assert_eq!(SortStream::from_seed(0.0), Some(default));
        assert_eq!(SortStream::from_seed(1.5), SortStream::from_seed(1.0));
        assert!(SortStream::from_seed(2_147_483_647.0).is_some());
        for refused in [-1.0, 2_147_483_648.0, f64::NAN] {
            assert_eq!(SortStream::from_seed(refused), None);
        }
        assert_eq!(SortStream::from_code(&default.code()), Some(default));
        for refused in ["", "12", "12XZA", "XZA12", "12XZAzz", "aXZA12"] {
            assert_eq!(SortStream::from_code(refused), None, "{refused}");
        }
    }
}
