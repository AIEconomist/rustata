//! `gmm` with `xtinstruments()` and `winitial(xt)`: instruments of each period of a panel.
//!
//! Black-box Stata 19.5: a variable gives one instrument for each period and each of the lags that
//! the data can have then, from the earliest one on. It is zero in the other periods, and where the
//! lag is missing. Lags come from the whole data, also from rows outside of the sample. These
//! instruments go before those of `instruments()`, and the moments are means over panels.

use std::collections::{BTreeMap, HashMap};

use super::{Model, VceSpec, error};
use crate::commands::split_options;
use crate::dataset::ts_ops::{canonical_term, ts_delta};
use crate::estimation::factor::{expand_plain_wildcards, resolve_term_abbrevs};
use crate::estimation::ml_common::{abbrev, cluster_groups, sym_invsym_pivoted};
use crate::estimation::sample::SampleIndexMap;
use crate::estimation::timeseries::{numbers, tsset_names};
use crate::runtime::ado_loader::{OptionToken, expand_numlist, split_option_tokens};
use crate::session::{SessionError, StataSession};

/// More instruments than this, or more cells in them, would need gigabytes.
const MOST_INSTRUMENTS: usize = 11_000;
const MOST_CELLS: usize = 250_000_000;

/// `xtinstruments([equation:] varlist, lags(numlist))`.
pub(super) struct PanelList {
    equations: Option<Vec<usize>>,
    pub(super) list: String,
    lags: Vec<usize>,
    /// Whether all longer lags count, too: `lags(2/.)`.
    open: bool,
}

impl PanelList {
    /// Read the option. `position` finds an equation by its name.
    pub(super) fn read(
        raw: &str,
        position: impl Fn(&str) -> Option<usize>,
    ) -> Result<Self, SessionError> {
        let (list, options) = split_options(raw);
        let (equations, list) = match list.split_once(':') {
            Some((own, list)) => {
                let own: Option<Vec<usize>> = own.split_whitespace().map(position).collect();
                let own = own.ok_or_else(|| error(198, "no such equation"))?;
                (Some(own), list)
            }
            None => (None, list),
        };
        let wrong = || error(198, format!("xtinstruments({raw}) invalid"));
        let given = match &split_option_tokens(options)[..] {
            [
                OptionToken {
                    name,
                    arg: Some(arg),
                    ..
                },
            ] if abbrev(name, "lags", 1) => arg.trim().to_string(),
            _ => return Err(wrong()),
        };
        if list.trim().is_empty() {
            return Err(wrong());
        }
        let (closed, open) = match given.strip_suffix("/.") {
            Some(closed) => (closed, true),
            None => (&given[..], false),
        };
        let mut lags = Vec::new();
        for lag in expand_numlist(closed)? {
            if lag < 0.0 || lag.fract() != 0.0 || lag.is_nan() {
                return Err(wrong());
            }
            lags.push(lag as usize);
        }
        lags.sort_unstable();
        lags.dedup();
        Ok(Self {
            equations,
            list: list.trim().to_string(),
            lags,
            open,
        })
    }

    pub(super) fn is_of(&self, equation: usize) -> bool {
        let own = self.equations.as_ref();
        own.is_none_or(|own| own.contains(&equation))
    }

    /// Black-box: `lags(1 3)` has the lag 2, too.
    fn has(&self, lag: usize) -> bool {
        let (first, last) = (self.lags.first(), self.lags.last());
        first.is_some_and(|first| lag >= *first)
            && (self.open || last.is_some_and(|last| lag <= *last))
    }

    /// The text of `e(xtlags1_1)`.
    pub(super) fn lags_text(&self) -> String {
        let mut words: Vec<String> = self.lags.iter().map(usize::to_string).collect();
        words.extend(self.open.then(|| ".".to_string()));
        words.join(" ")
    }

    /// The variables, whose time series have to be in the data already.
    pub(super) fn names(&self, session: &StataSession) -> Result<Vec<String>, SessionError> {
        let data = session.dataset();
        let list = expand_plain_wildcards(data, &self.list)?;
        let name = |word: &str| {
            let name = canonical_term(&resolve_term_abbrevs(data, word));
            let found = data
                .variable(&name)
                .is_some_and(|own| own.data().is_numeric());
            found.then_some(name)
        };
        let names: Option<Vec<String>> = list.split_whitespace().map(name).collect();
        names.ok_or_else(|| error(198, format!("xtinstruments({}) invalid", self.list)))
    }
}

/// The panels of the sample.
pub(super) struct Panels {
    /// The name of the panel variable.
    pub(super) name: String,
    /// The panel of each row, and how many there are.
    ids: Vec<usize>,
    pub(super) count: usize,
    /// The panel and the time of each row, and the place of each of these in the whole data.
    places: Vec<(u64, i64)>,
    data: HashMap<(u64, i64), usize>,
    /// Whether the errors are first differences, `winitial(xt D)`.
    differenced: bool,
}

impl Panels {
    pub(super) fn new(
        session: &StataSession,
        sample: &SampleIndexMap,
        differenced: bool,
    ) -> Result<Self, SessionError> {
        let [time, panel] = tsset_names(session);
        if time.is_empty() || panel.is_empty() {
            return Err(error(459, "gmm, xtinstruments() needs panel data: xtset"));
        }
        if ts_delta(session.dataset()) != 1.0 {
            let text = "gmm, xtinstruments() with delta() of xtset";
            return Err(SessionError::not_implemented(text));
        }
        let (ids, times) = (numbers(session, &panel)?, numbers(session, &time)?);
        let place = |row: usize| (ids[row].to_bits(), times[row] as i64);
        let known = |row: &usize| !ids[*row].is_nan() && !times[*row].is_nan();
        let data = (0..ids.len()).filter(known).map(|row| (place(row), row));
        let data = data.collect();
        let kept = sample.kept_rows();
        if !kept.iter().all(known) {
            return Err(error(459, "gmm, xtinstruments(): missing panels or times"));
        }
        let all: Vec<usize> = (0..kept.len()).collect();
        let (groups, count) = cluster_groups(session, &panel, sample, &all)?;
        Ok(Self {
            name: panel,
            ids: groups,
            count,
            places: kept.iter().map(|&row| place(row)).collect(),
            data,
            differenced,
        })
    }

    /// The instruments of a list, for an equation with these rows of the sample.
    pub(super) fn columns(
        &self,
        session: &StataSession,
        list: &PanelList,
        rows: &[usize],
    ) -> Result<Vec<Vec<f64>>, SessionError> {
        let periods = || self.data.keys().map(|(_, time)| *time);
        let (first, last) = (periods().min().unwrap_or(0), periods().max().unwrap_or(0));
        // Black-box: the periods before the rows have no instruments, those after them have.
        let mut by_period: BTreeMap<i64, Vec<usize>> = BTreeMap::new();
        for &i in rows {
            by_period.entry(self.places[i].1).or_default().push(i);
        }
        let start = by_period.keys().next().copied().unwrap_or(first);
        let n = self.places.len();
        let mut columns = Vec::new();
        for name in list.names(session)? {
            let values = numbers(session, &name)?;
            for period in start..=last {
                let longest = usize::try_from(period - first).unwrap_or(0);
                for lag in (0..=longest).rev().filter(|lag| list.has(*lag)) {
                    if columns.len() >= MOST_INSTRUMENTS || (columns.len() + 1) * n > MOST_CELLS {
                        return Err(error(498, "xtinstruments(): too many instruments"));
                    }
                    let mut column = vec![0.0; n];
                    for &i in by_period.get(&period).into_iter().flatten() {
                        let at = (self.places[i].0, period - lag as i64);
                        let value = self.data.get(&at).map_or(0.0, |&row| values[row]);
                        column[i] = if value.is_nan() { 0.0 } else { value };
                    }
                    columns.push(column);
                }
            }
        }
        Ok(columns)
    }

    /// The panels as clusters. Those of `vce(cluster)` may not divide a panel.
    pub(super) fn clusters(
        &self,
        given: Option<(Vec<usize>, usize)>,
    ) -> Result<(Vec<usize>, usize), SessionError> {
        let Some((ids, count)) = given else {
            return Ok((self.ids.clone(), self.count));
        };
        let mut own = vec![None; self.count];
        for (panel, cluster) in self.ids.iter().zip(&ids) {
            if *own[*panel].get_or_insert(*cluster) != *cluster {
                return Err(error(498, "panels are not nested within clusters"));
            }
        }
        Ok((ids, count))
    }

    /// The matrix of the first step: the inverse of half of the sum of `Z'HZ` over panels. `H` is the
    /// identity, or has 2 on the diagonal and -1 next to it for first differences.
    pub(super) fn weight(&self, model: &Model) -> Vec<f64> {
        let used: Vec<&Vec<f64>> = model.used().map(|(_, z)| z).collect();
        let (n, q) = (self.ids.len(), used.len());
        // Most instruments of a row are zero.
        let row = |i: usize| -> Vec<(usize, f64)> {
            let all = used.iter().enumerate().map(|(a, z)| (a, z[i]));
            all.filter(|(_, z)| *z != 0.0).collect()
        };
        let rows: Vec<Vec<(usize, f64)>> = (0..n).map(row).collect();
        let places = self.places.iter().enumerate();
        let places: HashMap<(u64, i64), usize> = places.map(|(i, place)| (*place, i)).collect();
        let mut sum = vec![0.0; q * q];
        let mut add = |left: usize, right: usize, share: f64| {
            for (a, x) in &rows[left] {
                for (b, z) in &rows[right] {
                    sum[a * q + b] += share * x * z;
                }
            }
        };
        for i in 0..n {
            add(i, i, if self.differenced { 1.0 } else { 0.5 });
            let (panel, time) = self.places[i];
            let before = places.get(&(panel, time - 1));
            if let Some(&before) = before.filter(|_| self.differenced) {
                add(i, before, -0.5);
                add(before, i, -0.5);
            }
        }
        sym_invsym_pivoted(&sum, q).0
    }

    /// The matrix that `e(J)` of one step has: `weight` over the variance of the residuals.
    pub(super) fn reported(&self, weight: &[f64], u: &[f64], parameters: usize) -> Vec<f64> {
        let squares: f64 = u.iter().map(|u| u * u).sum();
        let scale = self.count as f64 * (u.len() as f64 - parameters as f64) / squares;
        weight.iter().map(|cell| cell * scale).collect()
    }
}

/// Whether a matrix of this kind is clustered by panel.
pub(super) fn is_by_panel(kind: &VceSpec) -> bool {
    matches!(kind, VceSpec::Robust | VceSpec::Cluster(_))
}
