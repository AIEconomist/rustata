//! The sorts inside Stata's `egen` and `duplicates`. They only move the numbers behind `sort`, see
//! [`crate::session::inner_sorts`].
//!
//! Black-box Stata 19.5: each function here takes as many numbers as Stata on all of 200 to 260
//! small data sets, many of which are in order by some of the keys.

use super::*;
use crate::commands::wrangle::cell_is_missing_at;
use crate::session::inner_sorts::{Run as Course, sort_keys};

/// What `egen` sorts to compute its new variable, which exists already.
pub(super) fn count_egen_sorts(session: &StataSession, call: &EgenCall) {
    let data = session.dataset();
    let by = indices(data, &call.by_vars);
    let sampled = call.if_expr.is_some() || call.has_in;
    match call.func.as_str() {
        "total" | "sum" | "mean" | "sd" | "min" | "max" | "count" | "std" | "pc" => {
            session.inner_sort(&by);
        }
        "group" => {
            let Ok(vars) = resolve_varlist_repeats(data, &call.args) else {
                return;
            };
            let keys = indices(data, &vars);
            let mut sample = call.mask.clone();
            if !call.flag("missing", 1) {
                let missing = rows_with_missing(data, &keys);
                sample
                    .iter_mut()
                    .zip(missing)
                    .for_each(|(on, gone)| *on &= !gone);
            }
            if sample.contains(&true) {
                session.inner_sort_of_sample(&sample, &keys);
            }
        }
        "tag" => {
            let Ok(vars) = resolve_varlist_repeats(data, &call.args) else {
                return;
            };
            let keys = indices(data, &vars);
            let missing = match call.flag("missing", 1) {
                true => vec![false; data.n_obs()],
                false => rows_with_missing(data, &keys),
            };
            // Rows with a missing value come last, also those out of the sample.
            let columns: Vec<&ColumnData> =
                keys.iter().map(|&k| data.variables()[k].data()).collect();
            let place = |row: usize| (missing[row], call.mask[row]);
            session.inner_sort_by(data.n_obs(), |a, b| {
                let by_place = match (missing[a], missing[b]) {
                    (true, true) => Ordering::Equal,
                    _ => place(a).cmp(&place(b)),
                };
                let by_key = columns.iter().map(|column| column.cmp_rows(a, b));
                by_key.fold(by_place, Ordering::then)
            });
        }
        "seq" if sampled && !by.is_empty() => {
            // First by the groups, then by the sample and the groups.
            let sample = StataVariable::new("sample", byte_column(&call.mask));
            let mut keys = keys_with(data, &by, sample);
            let (groups, sample) = (all_of(&keys), by.len());
            let threads = session.processors();
            let rows = keys.n_obs();
            if let Some(order) = session.sort_order_of(&keys, &groups[..sample], 0, rows, false) {
                keys.permute_rows_unchecked_with_threads(&order, threads);
            }
            let sample_first: Vec<usize> = std::iter::once(sample).chain(0..sample).collect();
            session.inner_sort_of(&keys, &sample_first);
        }
        "seq" if sampled => session.inner_sort_of_sample(&call.mask, &[]),
        "seq" => session.inner_sort(&by),
        "mode" if sampled => count_mode_sorts_in_sample(session, call, &by),
        "mode" => count_mode_sorts(session, call, &by),
        "median" | "pctile" if by.is_empty() => count_value_sort(session, call),
        "cut" if call.arg("group", 5).is_some() => count_value_sort(session, call),
        "rank" | "median" | "pctile" => {
            if !sampled && !by.is_empty() && !data.rows_in_order(&by, session.processors()) {
                return session.skip_sort(data.n_obs());
            }
            let negative = call.flag("field", 1);
            if by.is_empty()
                && let Some((rows, values)) = argument_in_few_rows(session, call, negative)
            {
                if !few_rows_in_order(data.n_obs(), rows, &values) {
                    session.skip_sort(data.n_obs());
                }
                return;
            }
            let Some(value) = argument(session, call, &call.mask, negative) else {
                return;
            };
            let keys = keys_with(data, &by, value);
            if call.if_expr.is_some() {
                let all = all_of(&keys);
                session.inner_sorts_in_turn(keys, &[&all[..by.len()], &all]);
            } else {
                session.inner_sort_of(&keys, &all_of(&keys));
            }
        }
        _ => {}
    }
}

fn indices(data: &StataDataset, names: &[String]) -> Vec<usize> {
    let found = names.iter().map(|name| data.variable_index(name));
    found.flatten().collect()
}

fn all_of(data: &StataDataset) -> Vec<usize> {
    (0..data.variables().len()).collect()
}

fn byte_column(flags: &[bool]) -> ColumnData {
    let cells = flags.iter().map(|&on| PackedByte::finite(on.into()));
    ColumnData::Byte(cells.collect::<Vec<_>>().into())
}

/// The variables `by` and one more key.
fn keys_with(data: &StataDataset, by: &[usize], last: StataVariable) -> StataDataset {
    let by = by.iter().map(|&k| data.variables()[k].clone());
    sort_keys(data.n_obs(), by.chain([last]))
}

/// Whether a row has a missing value in one of the variables `keys`.
fn rows_with_missing(data: &StataDataset, keys: &[usize]) -> Vec<bool> {
    let mut missing = vec![false; data.n_obs()];
    for key in keys.iter().map(|&k| data.variables()[k].data()) {
        if key.has_any_missing() {
            for (row, gone) in missing.iter_mut().enumerate() {
                *gone |= cell_is_missing_at(key, row);
            }
        }
    }
    missing
}

/// The argument of the function, missing outside `sample`, and with the other sign if `negative`.
/// `None` for texts that are computed.
fn argument(
    session: &StataSession,
    call: &EgenCall,
    sample: &[bool],
    negative: bool,
) -> Option<StataVariable> {
    let name = call.args.trim();
    let variable = session.dataset().variable(name);
    if let Some(variable) = variable.filter(|_| !negative && !sample.contains(&false)) {
        return Some(variable.clone());
    }
    if let Some(text) = variable.filter(|v| v.storage_type().is_string()) {
        let mut column = text.data().clone();
        for row in (0..sample.len()).filter(|&row| !sample[row]) {
            column.set_value(row, StataValue::Str(String::new())).ok()?;
        }
        return Some(StataVariable::new(name, column));
    }
    // The argument has been computed before; its random numbers must not be drawn again.
    let state = session.rng_state();
    let values = eval_numeric_exp(session, name, sample);
    session.set_rng_state(state);
    let mut values = values.ok()?;
    for (value, &on) in values.iter_mut().zip(sample) {
        *value = match *value {
            _ if !on => MISSING,
            StataNum::Finite(x) if negative => StataNum::Finite(-x),
            value => value,
        };
    }
    let column = numeric_column(StataStorageType::Double, &values).ok()?;
    Some(StataVariable::new("value", column))
}

/// [`argument`] in the rows of the sample alone, if they are few and that is possible.
fn argument_in_few_rows<'a>(
    session: &StataSession,
    call: &'a EgenCall,
    negative: bool,
) -> Option<(&'a [usize], Vec<StataNum>)> {
    let rows = call.few_rows.as_deref()?;
    let mut values = numeric_exp_in_rows(session, call.args.trim(), rows)?;
    if negative {
        for value in &mut values {
            if let StataNum::Finite(x) = value {
                *x = -*x;
            }
        }
    }
    Some((rows, values))
}

/// Whether a column of `n_obs` rows is in order that has `values` in `rows` and `.` in all others.
fn few_rows_in_order(n_obs: usize, rows: &[usize], values: &[StataNum]) -> bool {
    let missing = PackedDouble::MISSING_DOT;
    // The row and the cell before.
    let mut last: Option<(usize, PackedDouble)> = None;
    for (&row, value) in rows.iter().zip(values) {
        let cell = value.to_packed_double();
        let (next, before) = last.map_or((0, cell), |(row, cell)| (row + 1, cell));
        let in_order = if row == next {
            before.cmp_stata(cell).is_le()
        } else {
            // Rows out of the sample stand between them, or before the first one.
            (last.is_none() || before.cmp_stata(missing).is_le()) && missing.cmp_stata(cell).is_le()
        };
        if !in_order {
            return false;
        }
        last = Some((row, cell));
    }
    last.is_none_or(|(row, cell)| row + 1 == n_obs || cell.cmp_stata(missing).is_le())
}

/// Percentiles sort the values of the sample.
fn count_value_sort(session: &StataSession, call: &EgenCall) {
    if let Some((_, values)) = argument_in_few_rows(session, call, false) {
        return session.inner_value_sort(values.into_iter().filter_map(StataNum::finite));
    }
    let Some(value) = argument(session, call, &call.mask, false) else {
        return;
    };
    let values = (0..call.mask.len())
        .filter(|&row| call.mask[row])
        .filter_map(|row| match value.data().get_num(row) {
            Some(StataNum::Finite(x)) => Some(x),
            _ => None,
        });
    session.inner_value_sort(values);
}

/// Rows with the same value in the same group of `mode()`, in the order after the first sort.
struct Run {
    row: usize,
    /// How often the value occurs, 0 for one that does not count.
    count: usize,
    missing: bool,
}

/// `mode()` sorts by the groups and the value, then by the groups, the count of the value and the
/// value. With `minmode` and `nummode()` it ranks the values before that and sorts by the falling
/// rank at the end; a larger number than 1 costs a sort where a group has more modes than that.
fn count_mode_sorts(session: &StataSession, call: &EgenCall, by: &[usize]) {
    let data = session.dataset();
    let rows = data.n_obs();
    let Some(value) = argument(session, call, &call.mask, false) else {
        return;
    };
    let keys = keys_with(data, by, value);
    session.inner_sort_of(&keys, &all_of(&keys));
    let with_missing = call.flag("missing", 4);
    let columns: Vec<&ColumnData> = keys.variables().iter().map(StataVariable::data).collect();
    let (value, groups) = columns.split_last().expect("the value is a key");
    let same_group = |a: usize, b: usize| groups.iter().all(|c| c.cmp_rows(a, b).is_eq());
    let by_group = |a: usize, b: usize| {
        let by_key = groups.iter().map(|column| column.cmp_rows(a, b));
        by_key.fold(Ordering::Equal, Ordering::then)
    };
    let mut runs: Vec<Run> = Vec::new();
    for row in keys
        .group_all_rows_sorted_with_threads(&all_of(&keys), session.processors())
        .iter()
    {
        let missing = cell_is_missing_at(value, row[0]);
        runs.push(Run {
            row: row[0],
            count: if missing && !with_missing {
                0
            } else {
                row.len()
            },
            missing,
        });
    }
    let sorts = |runs: &[Run], compare: &dyn Fn(&Run, &Run) -> Ordering| {
        let in_order = runs.is_sorted_by(|a, b| compare(a, b).is_le());
        if !in_order {
            session.skip_sort(rows);
        }
        !in_order
    };
    let which = call
        .arg("nummode", 1)
        .and_then(|n| n.trim().parse::<usize>().ok());
    if which != Some(1) && !call.flag("minmode", 3) {
        sorts(&runs, &|a, b| {
            by_group(a.row, b.row)
                .then(a.count.cmp(&b.count))
                .then_with(|| value.cmp_rows(a.row, b.row))
        });
        let modes = |group: &[Run]| {
            let most = group.iter().map(|run| run.count).max();
            let modes = group
                .iter()
                .filter(|run| run.count > 0 && Some(run.count) == most);
            modes.count()
        };
        let mut groups = runs.chunk_by(|a, b| same_group(a.row, b.row));
        if which.is_some_and(|which| groups.any(|group| modes(group) > which)) {
            session.skip_sort(rows);
        }
        return;
    }
    let by_value = |a: &Run, b: &Run| {
        let order = value.cmp_rows(a.row, b.row);
        order.then_with(|| by_group(a.row, b.row))
    };
    if sorts(&runs, &by_value) {
        runs.sort_by(by_value);
    }
    let falling = |a: &Run, b: &Run| match (a.missing, b.missing) {
        (false, false) => value.cmp_rows(b.row, a.row),
        (a, b) => a.cmp(&b),
    };
    sorts(&runs, &|a, b| {
        if !same_group(a.row, b.row) {
            return by_group(a.row, b.row);
        }
        let nonmissing = if with_missing {
            b.missing.cmp(&a.missing)
        } else {
            Ordering::Equal
        };
        a.count
            .cmp(&b.count)
            .then(nonmissing)
            .then_with(|| falling(a, b))
    });
}

/// The sorts of `mode()` with `if` or `in`: by the groups; by the sample, the groups and the value;
/// with `minmode` by the value; and by the count of the value in the sample.
///
/// Black-box Stata 19.5: 8 of 980 small data sets take one sort more, all with a row of the sample
/// whose value also stands outside of it.
fn count_mode_sorts_in_sample(session: &StataSession, call: &EgenCall, by: &[usize]) {
    let data = session.dataset();
    let rows = data.n_obs();
    let Some(value) = argument(session, call, &vec![true; rows], false) else {
        return;
    };
    let with_missing = call.flag("missing", 4);
    let threads = session.processors();
    let base = keys_with(data, by, value);
    let groups = by.len();
    let all: Vec<usize> = all_of(&base);
    let value = base.variables()[groups].data();
    let counts = |row: usize| call.mask[row] && (with_missing || !cell_is_missing_at(value, row));
    let mut count = vec![PackedLong::finite(0); rows];
    for members in base
        .group_all_rows_sorted_with_threads(&all, threads)
        .iter()
    {
        let number = members.iter().filter(|&&row| counts(row)).count() as i32;
        for &row in members.iter().filter(|&&row| counts(row)) {
            count[row] = PackedLong::finite(number);
        }
    }
    let mut falling = vec![PackedLong::MISSING_DOT; rows];
    let values = base.group_all_rows_sorted_with_threads(&all[groups..], threads);
    for (number, members) in values.iter().enumerate() {
        for &row in members {
            if call.mask[row] && !cell_is_missing_at(value, row) {
                falling[row] = PackedLong::finite(-(number as i32));
            }
        }
    }
    let is_empty = !(0..rows).any(counts);
    let added = [
        StataVariable::new("sample", byte_column(&call.mask)),
        StataVariable::new("count", ColumnData::Long(count.into())),
        StataVariable::new("falling", ColumnData::Long(falling.into())),
    ];
    let keys = sort_keys(rows, base.variables().iter().cloned().chain(added));
    let (value, sample, count, falling) = (groups, groups + 1, groups + 2, groups + 3);
    let by = 0..groups;
    let list = |first: &[usize], last: &[usize]| -> Vec<usize> {
        first
            .iter()
            .copied()
            .chain(by.clone())
            .chain(last.iter().copied())
            .collect()
    };
    let mut sorts = vec![list(&[], &[]), list(&[sample], &[value])];
    if !is_empty {
        if call.flag("minmode", 3) || call.arg("nummode", 1).is_some() {
            sorts.push(list(&[value, sample], &[]));
            sorts.push(list(&[sample], &[count, falling]));
        } else {
            sorts.push(list(&[sample], &[count, value]));
        }
    }
    let sorts: Vec<&[usize]> = sorts
        .iter()
        .map(Vec::as_slice)
        .filter(|s| !s.is_empty())
        .collect();
    session.inner_sorts_in_turn(keys, &sorts);
}

/// The rows of `duplicates` in the order in which its first sort leaves them: those out of the
/// sample, then the groups of equal rows.
struct SortedCopies<'a> {
    session: &'a StataSession,
    keys: Vec<usize>,
    /// The rows out of the sample, in rising order.
    others: Vec<usize>,
    groups: &'a RowGroups,
}

/// What `duplicates` sorts before it drops rows. `sampled` says whether there is an `if` or `in`.
pub(super) fn count_duplicates_sorts(
    session: &StataSession,
    command: &str,
    vars: &[String],
    mask: &[bool],
    groups: &RowGroups,
) {
    let data = session.dataset();
    if groups.is_empty() {
        return;
    }
    let rows = SortedCopies {
        session,
        keys: indices(data, vars),
        others: (0..mask.len()).filter(|&row| !mask[row]).collect(),
        groups,
    };
    match command.as_bytes().first() {
        Some(b't') => session.inner_sort_of_sample(mask, &rows.keys),
        Some(b'r') => {
            rows.count_report_sorts(mask);
        }
        _ if groups.len() == groups.total_rows() => {
            // Without copies the data are sorted and put back.
            let (keys, by_row) = rows.keys_and_row(mask);
            let (by_keys, row) = by_row.split_at(by_row.len() - 1);
            session.inner_sorts_in_turn(keys, &[by_keys, &by_row, row]);
        }
        Some(b'd') => {
            rows.count_sorts_of_copies(mask);
            rows.count_return_of_kept_rows();
        }
        _ => rows.count_sorts_of_copies(mask),
    }
}

impl SortedCopies<'_> {
    /// `duplicates report` sorts by the variables, by the number of copies, and by the variables and
    /// the number of the row. The rows out of the sample come first, and also have copies.
    fn count_report_sorts(&self, mask: &[bool]) {
        let session = self.session;
        let data = session.dataset();
        let n = data.n_obs();
        let threads = session.processors();
        let mut copies = vec![PackedLong::finite(0); n];
        let others = data.group_rows_sorted_with_threads(&self.keys, &self.others, threads);
        for group in self.groups.iter().chain(others.iter()) {
            for &row in group {
                copies[row] = PackedLong::finite(group.len() as i32);
            }
        }
        let (keys, by_row) = self.keys_and_row(mask);
        let copies = StataVariable::new("copies", ColumnData::Long(copies.into()));
        let keys = sort_keys(n, keys.variables().iter().cloned().chain([copies]));
        let by_keys = &by_row[..by_row.len() - 1];
        session.inner_sorts_in_turn(keys, &[by_keys, &[0, by_row.len()], &by_row]);
    }

    /// The sample, the variables and the number of the row, and the numbers of these keys.
    fn keys_and_row(&self, mask: &[bool]) -> (StataDataset, Vec<usize>) {
        let data = self.session.dataset();
        let row_numbers = (0..mask.len()).map(|row| PackedLong::finite(row as i32));
        let numbers = ColumnData::Long(row_numbers.collect::<Vec<_>>().into());
        let keys = self.keys.iter().map(|&k| data.variables()[k].clone());
        let keys = [StataVariable::new("sample", byte_column(mask))]
            .into_iter()
            .chain(keys)
            .chain([StataVariable::new("row", numbers)]);
        let keys = sort_keys(mask.len(), keys);
        let by_row = all_of(&keys);
        (keys, by_row)
    }

    /// The sorts of `duplicates drop` and `list` when there are copies: by the variables, by them
    /// and the number of the row, and then all rows without a copy come first, as they were.
    fn count_sorts_of_copies(&self, mask: &[bool]) {
        let session = self.session;
        let data = session.dataset();
        let n = data.n_obs();
        let (keys, _) = self.keys_and_row(mask);
        let by_row = all_of(&keys);
        session.inner_sorts_in_turn(keys, &[&by_row[..self.keys.len() + 1], &by_row]);

        let mut single = Vec::new();
        let mut found_copies = false;
        let mut in_order = true;
        if !self.others.is_empty() {
            let threads = session.processors();
            let others = data.group_rows_sorted_with_threads(&self.keys, &self.others, threads);
            single.extend_from_slice(others.row_order());
        }
        for group in self.groups {
            match group {
                [row] => {
                    in_order &= !found_copies;
                    single.push(*row);
                }
                _ => found_copies = true,
            }
        }
        if !(in_order && single.is_sorted()) {
            session.skip_sort(n);
        }
    }

    /// How the rows that `duplicates drop` keeps go back to their places: by swaps, until a row has
    /// no place any more. If they do not rise or fall then, they are sorted.
    fn count_return_of_kept_rows(&self) {
        let mut rows = self.others.clone();
        rows.extend(self.groups.iter().filter(|g| g.len() == 1).map(|g| g[0]));
        rows.sort_unstable();
        rows.extend(self.groups.iter().filter(|g| g.len() > 1).map(|g| g[0]));
        let mut place = 0;
        while place < rows.len() {
            let row = rows[place];
            if row == place {
                place += 1;
            } else if row >= rows.len() {
                break;
            } else {
                rows.swap(place, row);
            }
        }
        let run = Course::of(&rows);
        if !run.rises && !run.falls {
            self.session.skip_sort(run.count);
        }
    }
}

/// `ipolate` sorts by the groups and x, by the groups and falling x, and back.
pub(super) fn count_ipolate_sorts(
    session: &StataSession,
    mask: &[bool],
    by: &[String],
    x: &str,
    epolate: bool,
) {
    let data = session.dataset();
    let names: Vec<String> = by.iter().cloned().chain([x.to_string()]).collect();
    let has_x = |row: usize| {
        data.variable(x)
            .is_some_and(|x| !cell_is_missing_at(x.data(), row))
    };
    let kept: Vec<bool> = (0..mask.len()).map(|row| mask[row] && has_x(row)).collect();
    session.inner_sort_of_kept(&kept, &names);
    let by = indices(data, by);
    let mut keys = by.clone();
    keys.extend(data.variable_index(x));
    let sorted = data.group_all_rows_sorted_with_threads(&keys, session.processors());
    let same_group = |a: usize, b: usize| {
        let mut columns = by.iter().map(|&k| data.variables()[k].data());
        columns.all(|column| column.cmp_rows(a, b).is_eq())
    };
    // The groups differ from each other, so two of the same `by` group differ in x.
    let x_varies =
        (1..sorted.len()).any(|k| same_group(sorted.first_row(k - 1), sorted.first_row(k)));
    if x_varies {
        session.skip_sort(if epolate { 3 } else { 2 } * data.n_obs());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn few_rows_are_in_order_when_the_whole_column_is() {
        use StataNum::{Finite, Missing};
        let cells = [
            Finite(1.0),
            Finite(2.0),
            Missing(StataMissing::Dot),
            Missing(StataMissing::B),
        ];
        const ROWS: usize = 4;
        // Every choice of rows, and of a value for each.
        for case in 0..5_usize.pow(ROWS as u32) {
            let choices = (0..ROWS).map(|row| case / 5_usize.pow(row as u32) % 5);
            let (rows, values): (Vec<usize>, Vec<StataNum>) = (choices.enumerate())
                .filter_map(|(row, choice)| Some((row, *cells.get(choice)?)))
                .unzip();
            let column = numeric_column_in_rows(StataStorageType::Double, ROWS, &rows, &values);
            let mut data = StataDataset::with_obs(ROWS);
            data.add_variable(StataVariable::new("x", column.unwrap()))
                .unwrap();
            let expected = data.rows_in_order(&[0], 1);
            let found = few_rows_in_order(ROWS, &rows, &values);
            assert_eq!(found, expected, "{values:?} in {rows:?}");
        }
    }
}
