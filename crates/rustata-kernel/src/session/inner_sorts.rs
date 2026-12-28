//! The sorts inside Stata's commands.
//!
//! Many commands of Stata sort the data, go through them group by group and put them back. Each
//! of these sorts takes numbers from the stream behind `sort`, and with that decides how a later
//! `sort` orders equal rows. The commands here find their groups without sorting; they say with
//! these functions what Stata sorts, and only the stream moves.
//!
//! Black-box Stata 19.5: `c(sortseed)` before and after each command on some hundred small data
//! sets shows how many numbers it took. A sort of rows that are in order takes none, any other
//! sort two for each row.

use std::cmp::Ordering;

use super::StataSession;
use crate::dataset::{ColumnData, StataDataset, StataNum, StataVariable};

impl StataSession {
    /// A sort of all rows by the variables `keys`.
    pub(crate) fn inner_sort(&self, keys: &[usize]) {
        self.inner_sort_of(self.dataset(), keys);
    }

    /// [`Self::inner_sort`] of other data than those in memory.
    pub(crate) fn inner_sort_of(&self, data: &StataDataset, keys: &[usize]) {
        if !data.rows_in_order(keys, self.processors()) {
            self.skip_sort(data.n_obs());
        }
    }

    /// [`Self::inner_sort`] by variables that exist.
    pub(crate) fn inner_sort_by_names(&self, names: &[String]) {
        self.inner_sort(&self.indices_of(names));
    }

    fn indices_of(&self, names: &[String]) -> Vec<usize> {
        let indices = names.iter().map(|name| self.dataset().variable_index(name));
        indices.flatten().collect()
    }

    /// A sort by the variables `names` of data that were sorted by the variables `before`.
    pub(crate) fn inner_sort_after(&self, before: &[String], names: &[String]) {
        if !self.in_order_after(&self.indices_of(before), &self.indices_of(names)) {
            self.skip_sort(self.dataset().n_obs());
        }
    }

    /// Whether the rows are in ascending order by `keys` once they are sorted by `before`.
    pub(crate) fn in_order_after(&self, before: &[usize], keys: &[usize]) -> bool {
        let data = self.dataset();
        let threads = self.processors();
        if before.is_empty() || data.rows_in_order(before, threads) {
            return data.rows_in_order(keys, threads);
        }
        let rows = data.group_all_rows_sorted_with_threads(before, threads);
        let columns: Vec<&ColumnData> = keys.iter().map(|&k| data.variables()[k].data()).collect();
        rows.row_order().windows(2).all(|pair| {
            let by_key = columns.iter().map(|key| key.cmp_rows(pair[0], pair[1]));
            by_key.fold(Ordering::Equal, Ordering::then).is_le()
        })
    }

    /// A sort of all rows by a computed variable, missing in the rows out of the sample.
    pub(crate) fn inner_sort_by_values(&self, value: impl Fn(usize) -> StataNum) {
        let rows = self.dataset().n_obs();
        self.inner_sort_by(rows, |a, b| cmp_numbers(value(a), value(b)));
    }

    /// A sort of all rows by the variables `names`, missing in the rows that are not `kept`. Texts
    /// that are missing come last, too, as in the numbers of `egen group()`.
    pub(crate) fn inner_sort_of_kept(&self, kept: &[bool], names: &[String]) {
        let data = self.dataset();
        let keys = self.indices_of(names);
        let columns: Vec<&ColumnData> = keys.iter().map(|&k| data.variables()[k].data()).collect();
        self.inner_sort_by(kept.len(), |a, b| match (kept[a], kept[b]) {
            (true, true) => {
                let by_key = columns.iter().map(|column| column.cmp_rows(a, b));
                by_key.fold(Ordering::Equal, Ordering::then)
            }
            (a, b) => b.cmp(&a),
        });
    }

    /// A sort of `rows` rows by something that is no variable: `compare` says how two rows compare.
    pub(crate) fn inner_sort_by(&self, rows: usize, compare: impl Fn(usize, usize) -> Ordering) {
        if !(1..rows).all(|row| compare(row - 1, row).is_le()) {
            self.skip_sort(rows);
        }
    }

    /// A sort of all rows that puts those out of the sample first and the others behind them,
    /// ordered by the variables `keys`.
    pub(crate) fn inner_sort_of_sample(&self, sample: &[bool], keys: &[usize]) {
        let data = self.dataset();
        if sample.iter().all(|&on| on) {
            return self.inner_sort(keys);
        }
        let columns: Vec<&ColumnData> = keys.iter().map(|&k| data.variables()[k].data()).collect();
        self.inner_sort_by(data.n_obs(), |a, b| {
            let by_key = columns.iter().map(|column| column.cmp_rows(a, b));
            by_key.fold(sample[a].cmp(&sample[b]), Ordering::then)
        });
    }

    /// The sort that `summarize, detail`, `encode` and others do for the values of their sample. It
    /// takes half as many numbers, and none for values that never fall or never rise.
    pub(crate) fn inner_value_sort<T: PartialOrd>(&self, values: impl IntoIterator<Item = T>) {
        let run = Run::of(values);
        if !run.rises && !run.falls {
            self.skip_sort(run.count / 2);
        }
    }

    /// `lpoly` sorts the rows by x and then the values of x in the sample.
    pub(crate) fn count_lpoly_sorts(&self, kept: &[bool], x: &str) {
        self.inner_sort_of_kept(kept, &[x.to_string()]);
        if let Some(x) = self.dataset().variable(x) {
            let rows = (0..kept.len()).filter(|&row| kept[row]);
            let values = rows.filter_map(|row| x.data().get_num(row).and_then(StataNum::finite));
            self.inner_value_sort(values);
        }
    }

    /// Runs `work`, which sorts where Stata does not, without a move of the numbers behind `sort`.
    pub(crate) fn without_sort_numbers<T>(&mut self, work: impl FnOnce(&mut Self) -> T) -> T {
        let stream = self.sort_stream();
        let result = work(self);
        self.set_sort_stream(stream);
        result
    }

    /// Sorts of `data` after each other, each by the variables of one element of `sorts`. What one
    /// of them leaves to chance decides whether the next one has work.
    pub(crate) fn inner_sorts_in_turn(&self, mut data: StataDataset, sorts: &[&[usize]]) {
        let rows = data.n_obs();
        let in_order = |keys: &&&[usize]| data.rows_in_order(keys, self.processors());
        let sorts = &sorts[sorts.iter().take_while(in_order).count()..];
        let Some((last, others)) = sorts.split_last() else {
            return;
        };
        if sorts
            .windows(2)
            .all(|two| surely_moves(&data, two[0], two[1]))
        {
            return self.skip_sort(sorts.len() * rows);
        }
        for keys in others {
            if let Some(order) = self.sort_order_of(&data, keys, 0, rows, false) {
                data.permute_rows_unchecked_with_threads(&order, self.processors());
            }
        }
        self.inner_sort_of(&data, last);
    }
}

/// The course of a list of values.
pub(crate) struct Run {
    pub(crate) count: usize,
    /// No value is below the one before.
    pub(crate) rises: bool,
    /// No value is above the one before.
    pub(crate) falls: bool,
}

impl Run {
    pub(crate) fn of<T: PartialOrd>(values: impl IntoIterator<Item = T>) -> Self {
        // Missing values are not among them.
        Self::by(values, |a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal))
    }

    /// The course of values that `compare` puts in order.
    pub(crate) fn by<T>(
        values: impl IntoIterator<Item = T>,
        compare: impl Fn(&T, &T) -> Ordering,
    ) -> Self {
        let mut run = Self {
            count: 0,
            rises: true,
            falls: true,
        };
        let mut before = None;
        for value in values {
            if let Some(before) = &before {
                let order = compare(before, &value);
                run.rises &= order.is_le();
                run.falls &= order.is_ge();
            }
            before = Some(value);
            run.count += 1;
        }
        run
    }
}

/// Numbers in the order of `sort`.
fn cmp_numbers(a: StataNum, b: StataNum) -> Ordering {
    match (a, b) {
        (StataNum::Finite(a), StataNum::Finite(b)) => a.partial_cmp(&b).unwrap_or(Ordering::Equal),
        (StataNum::Finite(_), _) => Ordering::Less,
        (_, StataNum::Finite(_)) => Ordering::Greater,
        (a, b) => a.to_packed_double().cmp_stata(b.to_packed_double()),
    }
}

/// Whether a sort by `next` surely has work after one by `keys` that moved rows: the order of
/// `keys` contradicts it, or so many equal rows differ in `next` that chance does not put them all
/// in order (less than one time in 10^12). Looks at some of the rows only.
fn surely_moves(data: &StataDataset, keys: &[usize], next: &[usize]) -> bool {
    const ENOUGH: usize = 40;
    let compare = |keys: &[usize], a: usize, b: usize| {
        let by_key = keys.iter().map(|&k| data.variables()[k].data());
        by_key.fold(Ordering::Equal, |order, key| {
            order.then_with(|| key.cmp_rows(a, b))
        })
    };
    let mut rows: Vec<usize> = (0..data.n_obs().min(4096)).collect();
    rows.sort_by(|&a, &b| compare(keys, a, b));
    let (mut last, mut ties) = (None, 0);
    for equal in rows.chunk_by(|&a, &b| compare(keys, a, b).is_eq()) {
        let mut largest = equal[0];
        for &row in equal {
            if last.is_some_and(|last| compare(next, last, row).is_gt()) {
                return true;
            }
            if compare(next, largest, row).is_lt() {
                largest = row;
            }
        }
        // Without a contradiction no row of the groups before is above these.
        last = Some(largest);
        let pairs = equal.chunks_exact(2);
        ties += pairs
            .filter(|pair| compare(next, pair[0], pair[1]).is_ne())
            .count();
        if ties >= ENOUGH {
            return true;
        }
    }
    false
}

/// Data of `keys` alone, for sorts by something that is no variable.
pub(crate) fn sort_keys(
    rows: usize,
    keys: impl IntoIterator<Item = StataVariable>,
) -> StataDataset {
    let mut data = StataDataset::with_obs(rows);
    for (k, mut key) in keys.into_iter().enumerate() {
        key.name = format!("key{k}");
        let added = data.add_variable(key);
        debug_assert!(added.is_ok(), "a key has another number of rows");
    }
    data
}
