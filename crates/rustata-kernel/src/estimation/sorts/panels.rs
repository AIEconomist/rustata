//! The commands for panel data, and `clogit`.

use super::{After, has_option};
use crate::commands::wrangle::cell_is_missing_at;
use crate::commands::{eval_row_mask, extract_if_in, split_options};
use crate::estimation::bootstrap::may_change;

/// The rows of the data as a model with panels sees them.
struct Panels {
    /// Whether each row is in the sample.
    kept: Vec<bool>,
    /// The number of the panel of each row.
    number: Vec<usize>,
    /// How many rows of the sample each panel has that has some.
    sizes: Vec<usize>,
    /// The rows in the order of their panels.
    by_panel: Vec<usize>,
}

impl Panels {
    /// Whether the rows are in order by `key`, as they stand or sorted by their panels.
    fn rises<K: PartialOrd>(&self, sorted: bool, key: impl Fn(usize) -> K) -> bool {
        if sorted {
            self.by_panel.iter().map(|&row| key(row)).is_sorted()
        } else {
            (0..self.kept.len()).map(key).is_sorted()
        }
    }

    fn are_balanced(&self) -> bool {
        let size = self.sizes.first().copied().unwrap_or(0);
        self.sizes.len() > 1 && size > 1 && self.sizes.iter().all(|&other| other == size)
    }

    /// Whether a sort by the panels finds work after one that put the rows that are left out in
    /// front.
    fn mixed_by_sample(&self) -> bool {
        let number = |kept: bool| {
            let rows = (0..self.kept.len()).filter(move |&row| self.kept[row] == kept);
            rows.map(|row| self.number[row])
        };
        number(false).max() > number(true).min()
    }
}

impl After<'_> {
    /// `time`: what orders the rows of a panel, if they do not stand in that order.
    fn panels(&self, panel: usize, time: Option<usize>) -> Panels {
        let rows = self.rows();
        let mut kept = vec![false; rows];
        self.sample().into_iter().for_each(|row| kept[row] = true);
        let threads = self.session.processors();
        let groups = (self.data()).group_all_rows_sorted_with_threads(&[panel], threads);
        let time = time.map(|at| self.data().variables()[at].data());
        let mut number = vec![0; rows];
        let mut sizes = Vec::new();
        let mut by_panel = Vec::with_capacity(rows);
        for (at, group) in groups.iter().enumerate() {
            let first = by_panel.len();
            by_panel.extend_from_slice(group);
            if let Some(time) = time {
                by_panel[first..].sort_by(|&a, &b| time.cmp_rows(a, b));
            }
            group.iter().for_each(|&row| number[row] = at);
            sizes.push(group.iter().filter(|&&row| kept[row]).count());
        }
        sizes.retain(|&size| size > 0);
        Panels {
            kept,
            number,
            sizes,
            by_panel,
        }
    }

    /// The commands for panel data. Most of them sort by the panels and put the rows that are left
    /// out in front, of all or of their panel.
    pub(super) fn panel_model(&self, command: &str, rest: &str) {
        let Some(panel) = self.column("ivar") else {
            return;
        };
        let declared: Vec<usize> = [Some(panel), self.time()].into_iter().flatten().collect();
        let has_time = declared.len() > 1;
        let rows = self.rows();
        let sample = self.sample_size();
        let model = self.text("model").unwrap_or_default();
        let stands_sorted = (self.data()).rows_in_order(&declared, self.session.processors());
        let asked = has_option(rest, "i");
        if asked {
            // The panels are declared for the time of the command.
            let twice = matches!(model, "be" | "pa") && command != "xtivreg";
            if has_time {
                self.declare_again();
                if twice && self.panels_are_balanced(panel) {
                    self.skip(rows);
                }
            } else {
                (0..if twice { 2 } else { 1 }).for_each(|_| self.session.inner_sort(&declared));
            }
        }
        // With a time they are in order after that.
        let random_effects = matches!(command, "xtlogit" | "xtprobit") && model == "re";
        let sorted = stands_sorted || asked && has_time && !random_effects;
        let by_panel = || self.skip_if(!sorted, rows);
        let panels = self.panels(panel, self.time().filter(|_| !stands_sorted));
        let (kept, number) = (&panels.kept, &panels.number);
        let kept_rise = panels.rises(sorted, |row| (kept[row], number[row]));
        let sample_last = || self.skip_if(!kept_rise || !sorted && has_time, rows);
        let sorts_within = |sorted| !panels.rises(sorted, |row| (number[row], kept[row]));
        let has_effects = (self.number("sigma_u")).is_none_or(|sigma| sigma > 0.0);
        match (command, model) {
            ("xtreg", "re") => {
                if has_time {
                    by_panel();
                }
                self.skip_if(sorts_within(sorted || has_time), rows);
                self.skip(sample + panels.sizes.len());
                if has_effects {
                    self.session.inner_value_sort(panels.sizes.iter().copied());
                }
            }
            ("xtreg", "be") => {
                let within = sorts_within(sorted);
                self.skip_if(!sorted || within && !has_time, rows);
                self.skip_if(!sorted && has_time || within, rows);
            }
            ("xtreg", "ml") => {
                if has_time {
                    by_panel();
                }
                let rise = panels.rises(sorted || has_time, |row| (kept[row], number[row]));
                self.skip_if(!rise, rows);
                self.skip(rows);
                self.session.skip_search();
            }
            ("xtlogit", "fe") => {
                let sorted = sorted || number.is_sorted();
                self.skip_if(!sorted, rows);
                let last = self.conditional_logit(&panels, asked && has_time, rest);
                self.session.inner_value_sort(panels.sizes.iter().copied());
                self.skip_if(last && sorted, rows);
            }
            ("xtpoisson" | "xtnbreg", "fe") => {
                let sorts = self.sorts_with_dropped(&panels, sorted, true, rest);
                let [known, alone, constant, by_panel] = sorts.0;
                for sort in [known, alone, constant, by_panel && self.is_robust()] {
                    self.skip_if(sort, rows);
                }
            }
            ("xtlogit" | "xtprobit" | "xtpoisson" | "xtnbreg", "re") => {
                sample_last();
                self.session.skip_search();
            }
            ("xttobit" | "xtintreg", _) => {
                // By the sample, the panels and the kind of row, and by the panels alone.
                let kinds = self.number("N_unc").is_some_and(|n| n < sample as f64);
                let rise = panels.rises(stands_sorted, |row| (kept[row], number[row]));
                let moved = kinds || !stands_sorted && has_time || !rise;
                self.skip_if(moved, rows);
                self.skip_if(panels.mixed_by_sample(), rows);
                if has_time {
                    self.skip_if(moved, rows);
                    self.skip_if(self.panels_are_balanced(panel), rows);
                }
                self.skip(rows);
                self.session.skip_search();
            }
            ("xtgls", _) => self.skip(if sorted { 1 } else { 3 } * sample),
            ("xtpcse", _) => {
                by_panel();
                self.skip(3 * rows);
            }
            ("xtabond" | "xtdpdsys", _) => {
                self.declare_again();
                self.skip(2 * rows);
            }
            ("xtivreg", "fe") => {
                by_panel();
                if !sorted {
                    self.skip(if has_time { 4 } else { 7 } * sample);
                }
                if has_time && panels.are_balanced() {
                    self.skip(3 * sample);
                }
            }
            ("xtivreg", "fd") => by_panel(),
            ("xtivreg", _) => {
                by_panel();
                self.skip_if(!sorted, sample);
                let random = model != "be" && has_effects;
                self.skip_if(random && !panels.are_balanced(), sample / 2);
            }
            (_, "pa") => sample_last(),
            ("xtreg", "fe") => by_panel(),
            _ => {}
        }
    }

    fn is_robust(&self) -> bool {
        self.cluster().is_some() || self.text("vcetype") == Some("Robust")
    }

    fn skip_if(&self, sorts: bool, rows: usize) {
        self.skip(if sorts { rows } else { 0 });
    }

    pub(super) fn clogit(&self, rest: &str) {
        if let Some(group) = self.column("group") {
            self.conditional_logit(&self.panels(group, None), false, rest);
        }
    }

    /// The rows that the condition of the command picks, unless it may pick others now.
    fn picked(&self, rest: &str) -> Option<Vec<bool>> {
        let (_, condition, range) = extract_if_in(split_options(rest).0).ok()?;
        let condition = condition.as_deref();
        if condition.is_some_and(|text| may_change(text, false)) {
            return None;
        }
        eval_row_mask(self.session, condition, range.as_ref()).ok()
    }

    /// `clogit`, also inside `xtlogit, fe`. Whether the rows are not in the order of their panels
    /// then.
    fn conditional_logit(&self, panels: &Panels, sorted: bool, rest: &str) -> bool {
        let rows = self.rows();
        let (sorts, parts) = self.sorts_with_dropped(panels, sorted, false, rest);
        sorts.iter().for_each(|&sort| self.skip_if(sort, rows));
        // One of the other three is by the panels and the outcome. It finds no work if the rows stand
        // so and those that are left out are one part of one panel.
        let outcome = self.column("depvar");
        let outcome = outcome.map(|at| self.data().variables()[at].data());
        let value = |row| outcome.and_then(|y| y.get_num(row)?.finite());
        let place = |row: usize| {
            let kept = panels.kept[row];
            (kept, if kept { panels.number[row] } else { 0 }, value(row))
        };
        let stands = parts < 2 && !sorts.contains(&true) && panels.rises(sorted, place);
        self.skip(if stands { 2 } else { 3 } * rows);
        self.skip_if(self.is_robust(), self.sample_size());
        sorts[3]
    }

    /// Models with fixed effects sort by their panels when they know the rows without missing
    /// values, again when they have dropped the panels with one row (only with `singles` is that a
    /// step of its own) and those without variation, and once more by the panels alone. The rows
    /// that are left out go in front. Whether each of these sorts finds work, and how many parts of
    /// panels are left out in the end.
    fn sorts_with_dropped(
        &self,
        panels: &Panels,
        sorted: bool,
        singles: bool,
        rest: &str,
    ) -> ([bool; 4], usize) {
        let outcome = self.column("depvar");
        let outcome = outcome.map(|at| self.data().variables()[at].data());
        let picked = self.picked(rest);
        let known = |row: usize| {
            outcome.is_none_or(|y| !cell_is_missing_at(y, row))
                && picked.as_ref().is_none_or(|picked| picked[row])
        };
        // Of each panel: whether it is in the sample, and how many rows have an outcome.
        let count = panels.number.iter().max().map_or(0, |last| last + 1);
        let mut used = vec![false; count];
        let mut outcomes = vec![0; count];
        for (row, &number) in panels.number.iter().enumerate() {
            used[number] |= panels.kept[row];
            outcomes[number] += usize::from(known(row));
        }
        let stays = |row: usize| {
            let number = panels.number[row];
            if used[number] {
                panels.kept[row]
            } else {
                known(row)
            }
        };
        let place = |row: usize| (stays(row), panels.number[row]);
        let first = !panels.rises(sorted, place);
        // The parts of the panels after the first step.
        let mut parts: Vec<(bool, usize)> = Vec::new();
        for part in [false, true] {
            let mut has = vec![false; count];
            for row in (0..panels.kept.len()).filter(|&row| stays(row) == part) {
                has[panels.number[row]] = true;
            }
            parts.extend((0..count).filter(|&at| has[at]).map(|at| (part, at)));
        }
        let alone = |number: usize| singles && !used[number] && outcomes[number] < 2;
        let by_size = |&(stays, number): &(bool, usize)| (stays && !alone(number), number);
        let second = !parts.is_sorted_by_key(by_size);
        parts.sort_by_key(by_size);
        let by_sample = |&(stays, number): &(bool, usize)| (stays && used[number], number);
        let third = !parts.is_sorted_by_key(by_sample);
        parts.sort_by_key(by_sample);
        let fourth = !parts.is_sorted_by_key(|&(_, number)| number);
        let left_out = parts.iter().filter(|part| !by_sample(part).0).count();
        ([first, second, third, fourth], left_out)
    }
}
