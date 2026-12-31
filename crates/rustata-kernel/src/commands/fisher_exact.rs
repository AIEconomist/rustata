//! Fisher's exact test of a two-way table with any number of rows and columns.
//!
//! The p-value is the probability, given the margins, of all tables that are at most as likely as
//! the observed one. Listing the tables is hopeless beyond the smallest: a 5 x 5 table of 60
//! observations has more than 10^10. As in the network algorithm of Mehta and Patel (1983), the
//! table is filled column by column. What the later columns can add depends only on what is left
//! of the row totals, whatever their order, so partial tables that leave the same totals and are
//! equally likely are counted once, with their number. A partial table is done as soon as no way
//! to complete it is likelier than the observed table, or every way is. The last two columns
//! have sums that are known without listing them.

use std::cell::Cell;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, HashMap};

use crate::dataset::FxBuildHasher;

/// Steps for each partial table of the limit. A table that needs more takes minutes.
const STEPS: usize = 256;
/// Tables count as equally likely up to this difference of the logarithms.
const TIE: f64 = 1e-7;
/// Most tables in one sum. Beyond it the numbers would soon be too large for an `f64`.
const MOST: f64 = 1e200;
/// Rounding makes the sums of equally likely partial tables differ by less than this.
const SAME: f64 = 1e-9;

#[derive(Debug, PartialEq)]
pub(crate) enum ExactError {
    /// More different partial tables than the limit, too many steps, or numbers above [`MOST`].
    TooLarge,
    Interrupted,
}

/// Partial tables that leave the same row totals.
struct Paths {
    /// The sum of `ln x!` over the cells and the number of tables with that sum, by the sum.
    sums: Vec<(f64, f64)>,
    /// `ln_tail[i]`: `ln` of the sum of `number * exp(-sum)` from `i` on. That sum can be too small
    /// for an `f64` where the probability made of it is not.
    ln_tail: Vec<f64>,
}

impl Paths {
    fn new(mut sums: Vec<(f64, f64)>) -> Self {
        sums.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        sums.dedup_by(|next, kept| {
            let same = next.0 - kept.0 < SAME;
            if same {
                kept.1 += next.1;
            }
            same
        });
        // `total` is the sum so far times `exp(scale)`. The scale stays near the paths being added.
        let (mut total, mut scale) = (0.0f64, sums.last().map_or(0.0, |path| path.0));
        let mut ln_tail = vec![0.0; sums.len()];
        for (i, (sum, number)) in sums.iter().enumerate().rev() {
            if scale - sum > 100.0 {
                total *= (sum - scale).exp();
                scale = *sum;
            }
            total += number * (scale - sum).exp();
            ln_tail[i] = total.ln() - scale;
        }
        Self { sums, ln_tail }
    }

    /// The probability of all tables that begin like the paths whose sum is at least `from`, where
    /// `ln_scale` is the logarithm of the probability for a path with the sum 0.
    fn all_from(&self, from: usize, ln_scale: f64) -> f64 {
        let ln_tail = self.ln_tail.get(from);
        ln_tail.map_or(0.0, |ln_tail| (ln_scale + ln_tail).exp())
    }
}

/// The partial tables by the row totals they leave, in ascending order and without zeros.
type Level = BTreeMap<Vec<usize>, Paths>;

/// Row totals that are left, while the paths to them are collected.
struct Node {
    /// Bounds of what the columns to come add to the sum of `ln x!`.
    least: f64,
    most: f64,
    /// `ln` of the sum of `1 / (x! ...)` over all ways to fill the columns to come.
    all: f64,
    /// Sum and number by the rounded sum.
    paths: HashMap<i64, (f64, f64), FxBuildHasher>,
}

struct Test<'a> {
    /// `ln x!`
    lf: Vec<f64>,
    /// A table counts if its sum of `ln x!` is at least this.
    enough: f64,
    /// `ln` of the probability of a table plus its sum of `ln x!`.
    base: f64,
    /// Most partial tables, and row totals, that are kept at a time.
    limit: usize,
    /// Steps that may still be taken.
    steps: Cell<usize>,
    interrupted: &'a dyn Fn() -> bool,
}

/// The probability of all tables with the margins of `counts` that are at most as likely as
/// `counts`. No more than about `limit` different partial tables are kept at a time, and no more
/// than `STEPS * limit` steps are taken.
pub(crate) fn exact_p(
    counts: &[Vec<u64>],
    limit: usize,
    interrupted: &dyn Fn() -> bool,
) -> Result<f64, ExactError> {
    let row_total = |row: &Vec<u64>| row.iter().sum::<u64>() as usize;
    let mut rows: Vec<usize> = counts.iter().map(row_total).collect();
    let column_total = |j: usize| counts.iter().map(|row| row[j]).sum::<u64>() as usize;
    let mut columns: Vec<usize> = (0..counts.first().map_or(0, Vec::len))
        .map(column_total)
        .collect();
    rows.retain(|&total| total > 0);
    columns.retain(|&total| total > 0);
    // The fewer row totals, the fewer different ones are left.
    if rows.len() > columns.len() {
        std::mem::swap(&mut rows, &mut columns);
    }
    if rows.len() < 2 {
        return Ok(1.0);
    }
    // Small columns leave few different totals, so they come first.
    rows.sort_unstable();
    columns.sort_unstable();
    let n: usize = rows.iter().sum();
    let lf = ln_factorials(n + rows.len() + columns.len() + 2);
    let sum = |values: &[usize]| values.iter().map(|&x| lf[x]).sum::<f64>();
    let observed: f64 = counts.iter().flatten().map(|&x| lf[x as usize]).sum();
    let test = Test {
        enough: observed - TIE,
        base: sum(&rows) + sum(&columns) - lf[n],
        lf,
        limit,
        steps: Cell::new(limit.saturating_mul(STEPS)),
        interrupted,
    };
    let mut p = 0.0;
    let mut level = Level::from([(rows, Paths::new(vec![(0.0, 1.0)]))]);
    let mut rest = columns.as_slice();
    while let [column, after @ ..] = rest
        && after.len() >= 2
    {
        level = test.fill(level, *column, after, &mut p)?;
        rest = after;
    }
    for (left, paths) in &level {
        p += test.finish(left, paths, rest[0])?;
    }
    Ok(p.min(1.0))
}

/// The probability of the 2 x 2 tables with the margins of `counts` whose first cell is as far from
/// its expected value as the one of `counts`, or farther on the same side.
pub(crate) fn one_sided_p(counts: &[Vec<u64>]) -> Option<f64> {
    let [first, second] = counts else {
        return None;
    };
    let (&[a, b], &[c, d]) = (first.as_slice(), second.as_slice()) else {
        return None;
    };
    let [a, b, c, d] = [a, b, c, d].map(|count| count as usize);
    let n = a + b + c + d;
    let lf = ln_factorials(n);
    let base = lf[a + b] + lf[c + d] + lf[a + c] + lf[b + d] - lf[n];
    let pair = Pair {
        lf: &lf,
        u: a + b,
        v: c + d,
        t: a + c,
    };
    let more = a as f64 >= (a + b) as f64 * (a + c) as f64 / n as f64;
    let tables = if more {
        a..=(a + b).min(a + c)
    } else {
        (a + c).saturating_sub(c + d)..=a
    };
    let p: f64 = tables.map(|x| (base - pair.sum(x)).exp()).sum();
    Some(p.min(1.0))
}

/// `ln x!` for `x <= n`, without the rounding errors that a plain sum collects.
fn ln_factorials(n: usize) -> Vec<f64> {
    let (mut sum, mut lost) = (0.0f64, 0.0f64);
    let mut all = vec![0.0; n + 1];
    for (x, value) in all.iter_mut().enumerate().skip(1) {
        let term = (x as f64).ln();
        let next = sum + term;
        let (large, small) = (sum.max(term), sum.min(term));
        lost += (large - next) + small;
        sum = next;
        *value = sum + lost;
    }
    all
}

/// Calls `visit(x, sum of ln x!)` for every way to spread `amount` over cells with at most
/// `left[i]` in cell `i`, until it returns false. Returns whether it came to the end.
fn for_each_filling(
    left: &[usize],
    amount: usize,
    lf: &[f64],
    visit: &mut dyn FnMut(&[usize], f64) -> bool,
) -> bool {
    /// Fills the cells from `i` on, which have room for `room[i]`.
    fn walk(
        (left, room, lf): (&[usize], &[usize], &[f64]),
        (i, amount, sum): (usize, usize, f64),
        x: &mut [usize],
        visit: &mut dyn FnMut(&[usize], f64) -> bool,
    ) -> bool {
        if i + 1 >= left.len() {
            if let Some(last) = x.last_mut() {
                *last = amount;
            }
            return visit(x, sum + lf[amount]);
        }
        (amount.saturating_sub(room[i + 1])..=left[i].min(amount)).all(|value| {
            x[i] = value;
            let next = (i + 1, amount - value, sum + lf[value]);
            walk((left, room, lf), next, x, visit)
        })
    }
    let mut room = vec![0; left.len() + 1];
    for (i, &most) in left.iter().enumerate().rev() {
        room[i] = room[i + 1] + most;
    }
    let mut x = vec![0; left.len()];
    amount > room[0] || walk((left, &room, lf), (0, amount, 0.0), &mut x, visit)
}

impl Test<'_> {
    /// Takes `steps` steps. False if there are not enough left, or after a Cancel.
    fn take(&self, steps: usize) -> bool {
        let before = self.steps.get();
        let after = before.saturating_sub(steps);
        self.steps.set(after);
        // The question whether to stop is a small part of 65,536 steps.
        after > 0 && (before >> 16 == after >> 16 || !(self.interrupted)())
    }

    fn error(&self) -> ExactError {
        if (self.interrupted)() {
            ExactError::Interrupted
        } else {
            ExactError::TooLarge
        }
    }

    /// Fills a column of `amount` observations in all partial tables, where `rest` are the columns
    /// after it, at least two. Adds the probability of the tables that are done to `p`.
    fn fill(
        &self,
        level: Level,
        amount: usize,
        rest: &[usize],
        p: &mut f64,
    ) -> Result<Level, ExactError> {
        let mut next: HashMap<Vec<usize>, Node, FxBuildHasher> = HashMap::default();
        let (mut kept, mut countable) = (0, true);
        for (left, paths) in level {
            let all = for_each_filling(&left, amount, &self.lf, &mut |x, added| {
                let still = left.iter().zip(x).map(|(left, x)| left - x);
                let mut still: Vec<usize> = still.filter(|&left| left > 0).collect();
                still.sort_unstable();
                let node = match next.entry(still) {
                    Entry::Occupied(node) => node.into_mut(),
                    Entry::Vacant(place) => {
                        kept += 1;
                        self.take(place.key().len() * rest.len());
                        let node = self.node(place.key(), rest);
                        place.insert(node)
                    }
                };
                let sums = &paths.sums;
                let none = sums.partition_point(|path| path.0 + added + node.most < self.enough);
                let some = sums.partition_point(|path| path.0 + added + node.least < self.enough);
                *p += paths.all_from(some, self.base - added + node.all);
                for (sum, number) in sums.get(none..some).unwrap_or_default() {
                    let sum = sum + added;
                    let equal = node.paths.entry((sum / SAME).round() as i64);
                    let equal = equal.or_insert_with(|| {
                        kept += 1;
                        (sum, 0.0)
                    });
                    equal.1 += number;
                    countable &= equal.1 < MOST;
                }
                countable && kept <= self.limit && self.take(8 + some.saturating_sub(none))
            });
            if !all {
                return Err(self.error());
            }
        }
        let open = next.into_iter().filter(|(_, node)| !node.paths.is_empty());
        let paths = |node: Node| Paths::new(node.paths.into_values().collect());
        Ok(open.map(|(left, node)| (left, paths(node))).collect())
    }

    /// What the columns `rest` can add where the row totals `left` are to be filled.
    fn node(&self, left: &[usize], rest: &[usize]) -> Node {
        let lf = &self.lf;
        let n: usize = left.iter().sum();

        // The sum of `ln x!` is convex. For any numbers a[i] and b[j], it is at least the sum of
        // all a[i] left[i], b[j] rest[j] and minima of `ln x! - (a[i] + b[j]) x`. Where the
        // exponential of a[i] + b[j] is about x + 1/2, this is close.
        let (r, c) = (left.len() as f64, rest.len() as f64);
        let scale = n as f64 + r * c / 2.0;
        let mut least = 0.0;
        let mut open_columns: Vec<f64> = rest.iter().map(|&total| total as f64).collect();
        for &total in left {
            let share = (total as f64 + c / 2.0) / scale;
            let mut open_row = total as f64;
            for (open, &column) in open_columns.iter_mut().zip(rest) {
                let x = (share * (column as f64 + r / 2.0)) as usize;
                least += lf[x];
                open_row -= x as f64;
                *open -= x as f64;
            }
            least += share.ln() * open_row;
        }
        for (open, &column) in open_columns.iter().zip(rest) {
            least += (column as f64 + r / 2.0).ln() * open;
        }

        // It is largest where the observations are in few cells, and at most what it would be if
        // each column, or each row, had the other margin to itself.
        let together = |totals: &[usize], cells: &[usize]| {
            let one = |&total: &usize| {
                let (mut amount, mut sum) = (total, 0.0);
                for &room in cells.iter().rev() {
                    let x = room.min(amount);
                    sum += lf[x];
                    amount -= x;
                }
                sum
            };
            totals.iter().map(one).sum::<f64>()
        };
        let sum = |values: &[usize]| values.iter().map(|&x| lf[x]).sum::<f64>();
        Node {
            least,
            most: together(rest, left).min(together(left, rest)),
            all: lf[n] - sum(left) - sum(rest),
            paths: HashMap::default(),
        }
    }

    /// The probability of the tables that count among those that `paths` become with the last two
    /// columns, the first of which has `amount` observations.
    fn finish(&self, left: &[usize], paths: &Paths, amount: usize) -> Result<f64, ExactError> {
        let lf = &self.lf;
        let &[ref others @ .., u, v] = left else {
            // One row, and one way to fill it
            let added = lf[amount] + lf[left.iter().sum::<usize>() - amount];
            let counts = |path: &(f64, f64)| path.0 + added >= self.enough;
            let from = paths.sums.partition_point(|path| !counts(path));
            return Ok(paths.all_from(from, self.base - added));
        };
        if paths.sums.len() > 8 + u.min(amount) / 4 {
            return self.finish_many(left, paths, amount);
        }
        // The first of the two columns has `t` observations in the last two rows.
        let of_others: usize = others.iter().sum();
        let with_ln = |&(sum, number): &(f64, f64)| (sum, number.ln());
        let sums: Vec<(f64, f64)> = paths.sums.iter().map(with_ln).collect();
        let mut p = 0.0;
        for t in amount.saturating_sub(of_others)..=amount.min(u + v) {
            let pair = Pair { lf, u, v, t };
            let all = for_each_filling(others, amount - t, lf, &mut |x, sum_x| {
                let second = others.iter().zip(x).map(|(left, x)| lf[left - x]);
                let added = second.fold(sum_x, |sum, value| sum + value);
                for (sum, ln_number) in &sums {
                    let sum = sum + added;
                    p += pair.at_least(self.enough - sum, self.base - sum + ln_number);
                }
                self.take(8 * sums.len())
            });
            if !all {
                return Err(self.error());
            }
        }
        Ok(p)
    }

    /// [`Self::finish`] for many paths: lists the ways to fill the two columns once.
    fn finish_many(&self, left: &[usize], paths: &Paths, amount: usize) -> Result<f64, ExactError> {
        let mut ways: Vec<(f64, f64)> = Vec::new();
        let all = for_each_filling(left, amount, &self.lf, &mut |x, sum_x| {
            let second = left.iter().zip(x).map(|(left, x)| self.lf[left - x]);
            ways.push((second.fold(sum_x, |sum, value| sum + value), 1.0));
            ways.len() <= self.limit && self.take(8)
        });
        if !all || !self.take(4 * paths.sums.len()) {
            return Err(self.error());
        }
        let ways = Paths::new(ways);
        let mut p = 0.0;
        for (sum, number) in &paths.sums {
            let from = ways.sums.partition_point(|way| sum + way.0 < self.enough);
            p += ways.all_from(from, self.base - sum + number.ln());
        }
        Ok(p)
    }
}

/// The 2 x 2 table that two rows leave in the last two columns: `u` and `v` observations in the
/// rows, `t` in the first column.
struct Pair<'a> {
    lf: &'a [f64],
    u: usize,
    v: usize,
    t: usize,
}

impl Pair<'_> {
    /// The sum of `ln x!` with `x` observations in the first cell.
    fn sum(&self, x: usize) -> f64 {
        let Self { lf, u, v, t } = *self;
        lf[x] + lf[u - x] + lf[t - x] + lf[v + x - t]
    }

    /// `exp(ln_scale)` times the sum of `1 / (x! ...)` over the tables whose sum of `ln x!` is at
    /// least `enough`.
    fn at_least(&self, enough: f64, ln_scale: f64) -> f64 {
        let Self { lf, u, v, t } = *self;
        let (low, high) = (t.saturating_sub(v), u.min(t));
        // The sum falls up to the likeliest table and rises behind it.
        let top =
            (((t + 1) as u64 * (u + 1) as u64 / (u + v + 2) as u64) as usize).clamp(low, high);
        if self.sum(top) >= enough {
            let all = lf[u + v] - lf[u] - lf[v] - lf[t] - lf[u + v - t];
            return (ln_scale + all).exp();
        }
        // From the last table on this side that counts to the end. `ratio(x)` is the probability of
        // the table after `x` divided by the one of `x`.
        let side = |end: usize, ratio: &dyn Fn(usize) -> f64| {
            if self.sum(end) < enough {
                return 0.0;
            }
            let (mut counts, mut not) = (end, top);
            while counts.abs_diff(not) > 1 {
                let middle = usize::midpoint(counts, not);
                if self.sum(middle) >= enough {
                    counts = middle;
                } else {
                    not = middle;
                }
            }
            let mut term = (ln_scale - self.sum(counts)).exp();
            let mut sum = term;
            while counts != end && term > sum * 1e-18 {
                term *= ratio(counts);
                counts = if end < counts { counts - 1 } else { counts + 1 };
                sum += term;
            }
            sum
        };
        let times = |x: usize, y: usize| x as f64 * y as f64;
        let down = |x: usize| times(x, v + x - t) / times(u - x + 1, t - x + 1);
        let up = |x: usize| times(u - x, t - x) / times(x + 1, v + x + 1 - t);
        side(low, &down) + side(high, &up)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The p-value from a list of all tables with the margins of `counts`.
    fn p_of_list(counts: &[Vec<u64>]) -> f64 {
        let row = |row: &Vec<u64>| row.iter().sum::<u64>() as usize;
        let rows: Vec<usize> = counts.iter().map(row).collect();
        let columns = counts[0].len();
        let column = |j: usize| counts.iter().map(|row| row[j]).sum::<u64>() as usize;
        let lf = ln_factorials(rows.iter().sum());
        // Row totals that are left and the sum of `ln x!`, for every way to fill the columns so far
        let mut tables = vec![(rows, 0.0)];
        for j in 0..columns {
            let mut longer = Vec::new();
            for (left, sum) in &tables {
                for_each_filling(left, column(j), &lf, &mut |x, added| {
                    let still = left.iter().zip(x).map(|(left, x)| left - x);
                    longer.push((still.collect::<Vec<usize>>(), sum + added));
                    true
                });
            }
            tables = longer;
        }
        let observed: f64 = counts.iter().flatten().map(|&x| lf[x as usize]).sum();
        let weight = |sum: f64| (observed - sum).exp();
        let all: f64 = tables.iter().map(|(_, sum)| weight(*sum)).sum();
        let counted = tables.iter().filter(|(_, sum)| *sum >= observed - TIE);
        counted.map(|(_, sum)| weight(*sum)).sum::<f64>() / all
    }

    #[test]
    fn agrees_with_a_list_of_all_tables() {
        let mut state = 7u64;
        let mut draw = |below: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as usize % below
        };
        for case in 0..180 {
            let r = [2, 2, 3, 3, 4, 3, 4, 5, 1][case % 9];
            let c = [2, 5, 2, 3, 2, 4, 4, 3, 3][case % 9];
            let mut counts = vec![vec![0u64; c]; r];
            for _ in 0..1 + draw(if r * c > 9 { 16 } else { 40 }) {
                let i = draw(r).min(draw(r));
                let j = if draw(3) == 0 { i % c } else { draw(c) };
                counts[i][j] += 1;
            }
            let p = exact_p(&counts, 1 << 20, &|| false).expect("a small table");
            let listed = p_of_list(&counts);
            assert!((p / listed - 1.0).abs() < 1e-11, "{counts:?}: {p} {listed}");
            let turned: Vec<Vec<u64>> = (0..c)
                .map(|j| counts.iter().map(|row| row[j]).collect())
                .collect();
            let turned = exact_p(&turned, 1 << 20, &|| false).expect("a small table");
            assert!((p / turned - 1.0).abs() < 1e-11, "{counts:?}: {p} {turned}");
        }
    }

    /// Black-box Stata 19.5, `tabi` with `exact`: the rows of the table and `r(p_exact)`.
    #[test]
    fn agrees_with_stata_on_tables_too_large_to_list() {
        for (table, stata) in [
            ("31 30/21 32/24 14/34 22/29 23/22 18", 0.223522118219),
            ("133 76/110 66/101 66/98 60/84 61/80 65", 0.636183563768),
            (
                "29 21/17 10/22 17/11 17/19 12/15 9/17 13/14 12/14 10/10 11",
                0.820922004329,
            ),
            ("46 33 35/35 35 24/44 30 18", 0.304216067013),
            ("168 103 113/150 87 81/131 106 61", 0.028570668091),
            ("37 24 23/41 26 15/32 29 19/21 19 14", 0.704633506928),
            (
                "7 2 3 2 3/3 4 0 1 1/1 3 3 1 1/6 3 1 0 5/4 1 2 1 2",
                0.581190141852,
            ),
            ("11 7 7/9 6 5/5 7 10/9 4 3/11 7 6/4 6 3", 0.701296144088),
            ("21 9 8 11/4 2 4 4/13 9 8 4/8 5 6 4", 0.844678133713),
        ] {
            let row = |row: &str| row.split(' ').map(|cell| cell.parse().unwrap()).collect();
            let counts: Vec<Vec<u64>> = table.split('/').map(row).collect();
            let p = exact_p(&counts, 1 << 20, &|| false).expect("a table of moderate size");
            assert!((p - stata).abs() < 1e-9, "{table}: {p}");
        }
    }

    /// Pairs as in a matched experiment: few partial tables, each of which stands for very many.
    #[test]
    fn stops_when_the_tables_cannot_be_counted() {
        let pairs = |n: usize| -> Vec<Vec<u64>> {
            let kinds = [[2, 0], [0, 2], [1, 1], [1, 1]];
            (0..n).map(|i| kinds[i * 5 / n % 4].to_vec()).collect()
        };
        assert!(exact_p(&pairs(200), 1 << 20, &|| false).is_ok_and(|p| p < 1.0));
        let many = exact_p(&pairs(1500), 1 << 20, &|| false);
        assert_eq!(many, Err(ExactError::TooLarge));
    }

    /// Very many tables, each with a probability below any `f64`. The p-values are from exact
    /// integers: C(550, 275) / C(1100, 550), a sum over the numbers of mixed pairs, and a quotient
    /// of multinomial coefficients.
    #[test]
    fn keeps_the_digits_of_tiny_probabilities() {
        let pairs = |same: usize, mixed: usize| -> Vec<Vec<u64>> {
            let kinds = [([2, 0], same), ([0, 2], same), ([1, 1], mixed)];
            let rows = kinds.iter().flat_map(|(row, n)| vec![row.to_vec(); *n]);
            rows.collect()
        };
        let block = |i: usize| (0..4).map(|j| if i / 20 == j { 7 } else { 0 }).collect();
        for (counts, exact) in [
            (pairs(275, 0), 3.836354039980165e-166),
            (pairs(274, 12), 6.681748813036092e-145),
            ((0..80).map(block).collect(), 1.875147249898475e-288),
        ] {
            let p = exact_p(&counts, 1 << 22, &|| false).expect("few partial tables");
            assert!((p / exact - 1.0).abs() < 1e-9, "{p} {exact}");
        }
    }

    #[test]
    fn stops_at_the_limit_and_when_interrupted() {
        let counts: Vec<Vec<u64>> = (0..8)
            .map(|i| (0..5).map(|j| 9 + (i * j) % 7).collect())
            .collect();
        assert_eq!(
            exact_p(&counts, 1_000, &|| false),
            Err(ExactError::TooLarge)
        );
        assert_eq!(
            exact_p(&counts, 1 << 20, &|| true),
            Err(ExactError::Interrupted)
        );
    }
}
