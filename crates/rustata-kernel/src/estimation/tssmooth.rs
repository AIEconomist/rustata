//! `tssmooth ma | exponential | dexponential | hwinters | shwinters`: smoothers of `tsset` data.
//!
//! The formulas are in \[TS\] tssmooth. The starting values, the search for the parameter of the
//! exponential smoothers, and what happens at missing values and gaps are black-box Stata 19.5.
//! Not here: `nl`, and `hwinters` / `shwinters` without `parms()`, whose maximizer is not known.

use super::rolling::f64_to_column;
use super::timeseries::{
    is_lost_panel, kept_panels, numbers, panel_numbers, read_call, time_not_set, tsset_names,
};
use crate::commands::data::required_numeric_type_for_int_promotion;
use crate::commands::{eval_row_mask, extract_if_in};
use crate::dataset::ts_ops::ts_delta;
use crate::dataset::{StataNum, StataStorageType, StataValue, StataVariable};
use crate::runtime::ado_loader::expand_numlist;
use crate::session::{SessionError, StataScalar, StataSession, format_macro_number};
use std::collections::BTreeMap;

type Run<'a> = dyn FnMut(&mut StataSession, &str) -> Result<(), SessionError> + 'a;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Ma,
    Exponential,
    Double,
    Holt,
    Seasonal,
}

fn fail(rc: i32, text: &str) -> SessionError {
    SessionError::runtime(rc, text)
}

/// What the recursive smoothers are asked for.
struct Smoother {
    kind: Kind,
    parms: Vec<f64>,
    start: Vec<f64>,
    /// `samp0()`: values, or seasons, that give the starting values.
    before: Option<usize>,
    forecast: usize,
    from_changes: bool,
    additive: bool,
    period: usize,
    /// `period()` is typed: the sample must have two of them.
    checked: bool,
    float: bool,
    /// `set type double`.
    double: bool,
    /// Whether the sample has several panels, and its rows.
    several: bool,
    sample: usize,
}

/// One panel, by period from its first one. `y` is NaN where it is missing or not in the sample.
/// The rows of a panel without a time are a series of their own behind it.
struct Series {
    panel: f64,
    origin: f64,
    y: Vec<f64>,
    rows: Vec<Option<usize>>,
    inside: Vec<bool>,
    /// The rows have no time, and so many rows with one precede them in the panel.
    timeless: Option<usize>,
}

/// A value, whether its row is in the sample, and the change to it from the row before.
type Value = (f64, bool, f64);

impl Series {
    fn used(&self) -> usize {
        self.inside.iter().filter(|on| **on).count()
    }

    fn is_of(&self, panel: f64) -> bool {
        self.panel.total_cmp(&panel).is_eq()
    }

    /// The value `by` periods from the place `i`. Stata looks for the row of a missing time as
    /// for any other: that many rows further, or else half of the way back, and so on. So rows
    /// without a time find one another.
    fn at(&self, i: usize, by: i64) -> f64 {
        let mut place = i as i64 + by;
        if let Some(before) = self.timeless.map(|n| n as i64) {
            place = place.clamp(-before, self.y.len() as i64 - 1);
            while place < 0 && place + 1 < i as i64 {
                place = (place + i as i64).div_euclid(2);
            }
        }
        let y = usize::try_from(place).ok().and_then(|i| self.y.get(i));
        y.copied().unwrap_or(f64::NAN)
    }

    /// The rows that the data have.
    fn values(&self) -> impl Iterator<Item = Value> {
        let there = (0..self.y.len()).filter(|i| self.rows[*i].is_some());
        there.map(|i| (self.y[i], self.inside[i], self.y[i] - self.at(i, -1)))
    }
}

/// The place of the first value, the smoothed values from it on, the parameters, and `r()`.
type Smoothed = (usize, Vec<f64>, Vec<f64>, Vec<(&'static str, f64)>);

fn mean(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, n) = values.fold((0.0, 0.0), |(sum, n), v| (sum + v, n + 1.0));
    sum / n
}

/// Least squares on time with an intercept for each of `period` seasons: the slope and those.
fn trend(points: &[(f64, f64)], period: usize) -> (f64, Vec<f64>) {
    let season = |s: usize| {
        let own = move |p: &&(f64, f64)| (p.0 as usize - 1) % period == s;
        points.iter().filter(own)
    };
    let centers: Vec<(f64, f64)> = (0..period)
        .map(|s| (mean(season(s).map(|p| p.0)), mean(season(s).map(|p| p.1))))
        .collect();
    let (mut sxy, mut sxx) = (0.0, 0.0);
    for (s, (t, y)) in centers.iter().enumerate() {
        for p in season(s) {
            sxy += (p.0 - t) * (p.1 - y);
            sxx += (p.0 - t).powi(2);
        }
    }
    let slope = sxy / sxx;
    (slope, centers.iter().map(|(t, y)| y - slope * t).collect())
}

/// The sum of squared errors; Stata holds each square in a variable of the default type.
fn squares(y: &[f64], smoothed: &[f64], double: bool) -> f64 {
    let errors = y.iter().zip(smoothed).map(|(y, s)| y - s);
    let square = |e: f64| {
        if double {
            e * e
        } else {
            f64::from((e * e) as f32)
        }
    };
    errors.filter(|e| !e.is_nan()).map(square).sum()
}

/// Halve the interval around the best parameter so far, on its right and then on its left. The
/// best sum of squares has the 16 digits of a macro, which decides between equal ones.
fn least(sse: impl Fn(f64) -> f64) -> f64 {
    let text = |v: f64| format!("{v:.15e}").parse().unwrap_or(v);
    let (mut low, mut best, mut high) = (0.0001, 0.5, 0.9999);
    let mut least: f64 = text(sse(best));
    while high - low > 1e-4 {
        for right in [true, false] {
            let x = (best + if right { high } else { low }) / 2.0;
            let new = sse(x);
            if new <= least {
                *(if right { &mut low } else { &mut high }) = best;
                (best, least) = (x, text(new));
            } else {
                *(if right { &mut high } else { &mut low }) = x;
            }
        }
    }
    best
}

impl Smoother {
    /// The smoothed values with these parameters, and the level and the trend after `last`.
    /// `dexponential` has one-step forecasts if `ahead`, else the series smoothed twice.
    fn run(
        &self,
        y: &[f64],
        last: usize,
        parms: &[f64],
        start: &[f64],
        ahead: bool,
    ) -> (Vec<f64>, [f64; 2]) {
        let a = parms[0];
        // `exponential, parms()` goes on from the values that it has stored.
        let float = self.float && !ahead && self.kind == Kind::Exponential;
        let stored = |v: f64| if float { f64::from(v as f32) } else { v };
        let (mut one, mut two) = (stored(start[0]), start.get(1).copied().unwrap_or(0.0));
        let mut seasons = start.get(2..).unwrap_or_default().to_vec();
        let mut end = [f64::NAN; 2];
        let mut values = Vec::with_capacity(y.len());
        for (i, &y) in y.iter().enumerate() {
            let slope = a / (1.0 - a) * (one - two);
            let mut value = match self.kind {
                Kind::Double => 2.0 * one - two + slope,
                Kind::Exponential => one,
                _ => one + two,
            };
            let level = value;
            let season = (i % self.period.max(1), self.kind == Kind::Seasonal);
            match season {
                (s, true) if self.additive => value += seasons[s],
                (s, true) => value *= seasons[s],
                _ => {}
            }
            let y = if y.is_nan() { value } else { y };
            let before = one;
            one = match season {
                (s, true) if self.additive => a * (y - seasons[s]) + (1.0 - a) * level,
                (s, true) => a * y / seasons[s] + (1.0 - a) * level,
                (_, _) if self.kind == Kind::Double => a * y + (1.0 - a) * one,
                _ => stored(a * y + (1.0 - a) * level),
            };
            match self.kind {
                Kind::Double => two = a * one + (1.0 - a) * two,
                Kind::Exponential | Kind::Ma => {}
                _ => two = parms[1] * (one - before) + (1.0 - parms[1]) * two,
            }
            if let (s, true) = season {
                let new = if self.additive { y - one } else { y / one };
                seasons[s] = parms[2] * new + (1.0 - parms[2]) * seasons[s];
            }
            values.push(match self.kind {
                Kind::Double if !ahead => two,
                _ => value,
            });
            if i == last {
                end = match self.kind {
                    Kind::Double => [2.0 * one - two, a / (1.0 - a) * (one - two)],
                    _ => [one, two],
                };
            }
        }
        (values, end)
    }

    /// The starting values and the number of values, or seasons, behind them. The `rows` start
    /// with the first value; `own` of them are the panel's, the others follow in the data.
    fn starts(&self, rows: &[Value], own: usize) -> Result<(Vec<f64>, usize), SessionError> {
        let given = !self.parms.is_empty();
        // Alone in the sample, a panel takes all rows behind it as its own.
        let mine = if self.several { &rows[..own] } else { rows };
        let counted = if self.kind == Kind::Double {
            &rows[..own]
        } else {
            mine
        };
        let length = 1 + counted.iter().rposition(|v| !v.0.is_nan()).unwrap_or(0);
        if self.kind == Kind::Seasonal {
            let rows = &rows[..length];
            if rows.iter().any(|v| !v.1) {
                let what = "tssmooth shwinters of a sample with holes";
                return Err(SessionError::not_implemented(what));
            }
            let found = self.seasonal_starts(&rows.iter().map(|v| v.0).collect::<Vec<_>>())?;
            if length > own && found.1 * self.period > own {
                let what = "tssmooth shwinters with starting seasons beyond its panel";
                return Err(SessionError::not_implemented(what));
            }
            return Ok(found);
        }
        let limit = if given { self.sample } else { length };
        if self.before.is_some_and(|n| n > limit) {
            return Err(fail(125, "samp0() is out of range"));
        }
        let n = self.before.unwrap_or(length / 2);
        if self.start.is_empty() && self.before.is_none() && !self.from_changes {
            match length {
                1 => return Err(fail(2000, "no observations")),
                2 | 3 => return Err(fail(2001, "insufficient observations")),
                _ => {}
            }
        }
        // `exponential, parms()` takes all values to the end of the data if its panel has no
        // more than it needs.
        let few = mine.iter().filter(|v| !v.0.is_nan()).count() <= n;
        if few && given && self.kind == Kind::Exponential && self.start.is_empty() {
            let known: Vec<f64> = rows.iter().map(|v| v.0).filter(|y| !y.is_nan()).collect();
            if known.len() < 2 {
                return Err(fail(2001, "insufficient observations"));
            }
            return Ok((vec![mean(known.into_iter())], n));
        }
        let rows = mine;
        let some = |points: Vec<(f64, f64)>| -> Vec<(f64, f64)> {
            let known = points.into_iter().filter(|p| !p.1.is_nan());
            known.take(n).collect()
        };
        // The regression counts the periods of the sample alone.
        let sample = rows.iter().filter(|v| v.1).map(|v| v.0);
        let points = some((1..).map(f64::from).zip(sample).collect());
        let start = if !self.start.is_empty() {
            self.start.clone()
        } else if self.kind == Kind::Exponential {
            vec![mean(points.iter().map(|p| p.1))]
        } else if self.from_changes {
            let changes = some(rows[1..].iter().map(|v| (0.0, v.2)).collect());
            let change = mean(changes.iter().map(|p| p.1));
            vec![rows[0].0 - change, change]
        } else if points.len() < 2 {
            return Err(fail(2001, "insufficient observations"));
        } else {
            let (slope, level) = trend(&points, 1);
            vec![level[0], slope]
        };
        Ok((start, n))
    }

    fn seasonal_starts(&self, y: &[f64]) -> Result<(Vec<f64>, usize), SessionError> {
        let period = self.period;
        // Half of the seasons, a half rounded down.
        let whole = (y.len() + period - 1) / (2 * period);
        let seasons = self.before.unwrap_or(whole.max(2));
        if y.len() <= (seasons - 1) * period {
            let few = !self.additive && y.len() <= period;
            let rc = if few { 498 } else { 198 };
            return Err(fail(rc, "no starting values"));
        }
        let y = &y[..y.len().min(seasons * period)];
        let point = |(i, y): (usize, &f64)| ((i + 1) as f64, *y);
        let points: Vec<(f64, f64)> = y.iter().enumerate().map(point).collect();
        let known = |points: &[(f64, f64)]| -> Vec<(f64, f64)> {
            points.iter().filter(|p| !p.1.is_nan()).copied().collect()
        };
        let mut start = self.start.clone();
        let effects = if self.additive {
            let (slope, levels) = trend(&known(&points), period);
            if start.is_empty() {
                start = vec![levels[0], slope];
            }
            levels.iter().map(|level| level - levels[0]).collect()
        } else {
            let means: Vec<f64> = points
                .chunks(period)
                .map(|season| mean(known(season).iter().map(|p| p.1)))
                .collect();
            if y[..period].iter().any(|v| v.is_nan()) {
                return Err(fail(498, "the first season has missing values"));
            }
            if start.is_empty() {
                let slope = (means[seasons - 1] - means[0]) / ((seasons - 1) * period) as f64;
                start = vec![means[0] - period as f64 / 2.0 * slope, slope];
            }
            let middle = (period as f64 + 1.0) / 2.0;
            let ratio = |i: usize| {
                let place = (i % period + 1) as f64;
                y[i] / (means[i / period] - (middle - place) * start[1])
            };
            let ratios = |s: usize| (s..y.len()).step_by(period).map(ratio);
            let effects: Vec<f64> = (0..period)
                .map(|s| mean(ratios(s).filter(|r| !r.is_nan())))
                .collect();
            // Stata divides by the largest running sum, which is the sum if no effect is negative.
            let running = effects.iter().scan(0.0, |sum, effect| {
                *sum += effect;
                Some(*sum)
            });
            let scale = period as f64 / running.fold(f64::NEG_INFINITY, f64::max);
            effects.iter().map(|effect| effect * scale).collect()
        };
        start.extend::<Vec<f64>>(effects);
        if start.iter().any(|v| !v.is_finite()) {
            return Err(fail(498, "no starting values"));
        }
        Ok((start, seasons))
    }

    /// Smooth the series at a place; those behind it can only add to its starting values.
    fn smooth(&self, all: &[Series], at: usize) -> Result<Smoothed, SessionError> {
        let known = |v: &f64| !v.is_nan();
        let (before, all) = all.split_at(at);
        let series = &all[0];
        let y = if series.timeless.is_none() {
            &series.y[..]
        } else {
            &[]
        };
        let (Some(first), Some(last)) = (y.iter().position(known), y.iter().rposition(known))
        else {
            let near = |s: &&Series| !self.several || s.is_of(series.panel);
            if all.iter().filter(near).any(|s| s.y.iter().any(known)) {
                let what = "tssmooth of a panel with values only where it has no time";
                return Err(SessionError::not_implemented(what));
            }
            // These stop at a panel of the sample that has no value at all.
            let stops = match self.kind {
                Kind::Ma => false,
                Kind::Exponential | Kind::Double => self.parms.is_empty(),
                Kind::Holt => self.from_changes || !self.start.is_empty(),
                Kind::Seasonal => !self.additive && before.iter().any(|s| s.y.iter().any(known)),
            };
            let sampled = all.iter().filter(near).any(|s| s.used() > 0);
            let rc = if stops && sampled { 198 } else { 2000 };
            return Err(fail(rc, "no observations"));
        };
        if series.rows[first..=last].iter().any(Option::is_none) {
            return Err(SessionError::not_implemented(
                "tssmooth of data with gaps in the time variable",
            ));
        }
        let late = series.inside[..first].contains(&true);
        // Rows without a time change the starting seasons of several panels, or of one without its
        // first value, in ways of their own; rows without a panel value behind the only panel do
        // so for the additive form.
        let sampled = || before.iter().chain(all).filter(|s| s.used() > 0);
        let timeless = sampled().any(|s| s.timeless.is_some());
        let loose = |s: &Series| s.panel.is_nan() && !s.is_of(series.panel);
        let loose = !self.several && sampled().any(loose);
        let apart = timeless && (self.several || first > 0) || self.additive && (late || loose);
        if self.kind == Kind::Seasonal && apart {
            let what = "tssmooth shwinters with rows without a time or a panel, or additive without the first value";
            return Err(SessionError::not_implemented(what));
        }
        let mut rows: Vec<Value> = series.values().collect();
        let skipped = series.rows[..first].iter().flatten().count();
        let same = all[1..].iter().filter(|s| s.is_of(series.panel));
        let own = rows.len() - skipped + same.map(|s| s.rows.len()).sum::<usize>();
        rows.extend(all[1..].iter().flat_map(Series::values));
        let rows = &rows[skipped..];
        // Values behind the last one with a time let the smoother go on to the end of the sample.
        let mut end = last + 1 + self.forecast;
        let by_panel = self.several || self.kind == Kind::Double;
        let behind = if by_panel { own } else { rows.len() };
        let more = rows[last - first + 1..behind].iter().any(|v| !v.0.is_nan());
        if more {
            end = series.y.len();
        }
        // The exponential smoothers stop at the first period outside of the sample.
        if matches!(self.kind, Kind::Exponential | Kind::Double) {
            let inside = |i: usize| series.inside.get(i) == Some(&true);
            let goes_on = |i: &usize| inside(*i) || !more && *i > last && *i < end;
            end = (first..).find(|i| !goes_on(i)).unwrap_or(end);
        }
        let value = |i: usize| series.y.get(i).copied().unwrap_or(f64::NAN);
        let y: Vec<f64> = (first..end).map(value).collect();
        // After the last value; missing if that has no time.
        let last = if more { usize::MAX } else { last - first };
        let (start, n) = self.starts(rows, own)?;
        // Of `parms()` the starting values of `dexponential` get 13 decimals.
        let starts = |a: f64| {
            let a: f64 = format!("{a:.13}").parse().unwrap_or(a);
            match self.kind {
                Kind::Double if self.start.is_empty() => {
                    let gap = (1.0 - a) / a * start[1];
                    vec![start[0] - gap, start[0] - 2.0 * gap]
                }
                _ => start.clone(),
            }
        };
        let mut parms = self.parms.clone();
        if parms.is_empty() {
            parms.push(least(|a| {
                squares(
                    &y,
                    &self.run(&y, last, &[a], &starts(a), true).0,
                    self.double,
                )
            }));
        }
        let start = starts(parms[0]);
        let given = !self.parms.is_empty();
        let ahead = self.forecast > 0 && self.kind == Kind::Double
            || !given && self.kind == Kind::Exponential;
        let (mut values, end) = self.run(&y, last, &parms, &start, ahead);
        let found = squares(&y, &values, self.double);
        if self.float {
            values.iter_mut().for_each(|v| *v = f64::from(*v as f32));
        }
        // The errors of the search are those of the series before it is stored.
        let rss = if given {
            squares(&y, &values, self.double)
        } else {
            found
        };
        let pairs = y.iter().zip(&values);
        let errors = pairs.filter(|(y, s)| !(*y - *s).is_nan()).count() as f64;
        let mut results = vec![("N", errors)];
        let from_data = self.start.is_empty() || self.kind == Kind::Seasonal;
        if from_data && (self.before.is_some() || given) {
            results.push(("N_pre", n as f64));
        }
        let of_parms = ["alpha", "beta", "gamma"];
        results.extend(of_parms.into_iter().zip(parms.iter().copied()));
        results.extend([("rss", rss), ("rmse", (rss / errors).sqrt())]);
        results.push(("s1_0", start[0]));
        if self.kind != Kind::Exponential {
            results.extend([("s2_0", start[1]), ("constant", end[0]), ("linear", end[1])]);
        }
        if !more {
            values.resize(values.len().max(last + 1 + self.forecast), f64::NAN);
        }
        Ok((first, values, parms, results))
    }
}

/// The weights of `window()` or `weights()` by their distance from the period, that of the period
/// itself last, and the smoother as Stata writes it down.
fn moving_weights(
    call: &BTreeMap<String, String>,
) -> Result<(Vec<(i64, f64)>, String), SessionError> {
    let (before, center, after, shown);
    match (call.get("window"), call.get("weights")) {
        (Some(window), None) => {
            let sizes = expand_numlist(window)?;
            let size = |i: usize| sizes.get(i).copied().unwrap_or(0.0);
            if size(1) > 1.0 {
                return Err(fail(198, "window() invalid"));
            }
            (before, after) = (vec![1.0; size(0) as usize], vec![1.0; size(2) as usize]);
            (center, shown) = (size(1), format_macro_number(size(1)));
        }
        (None, Some(weights)) => {
            let invalid = || fail(198, "weights() invalid");
            let (left, rest) = weights.split_once('<').ok_or_else(invalid)?;
            let (middle, right) = rest.split_once('>').ok_or_else(invalid)?;
            let list = |text: &str| match text.trim() {
                "" => Ok(Vec::new()),
                text => expand_numlist(text),
            };
            (before, after) = (list(left)?, list(right)?);
            center = middle.trim().parse().map_err(|_| invalid())?;
            shown = middle.trim().to_string();
        }
        _ => return Err(fail(198, "one of window() and weights() must be specified")),
    }
    let lags = (1..).zip(before.iter().rev()).map(|(i, w)| (-i, *w));
    let mut weights: Vec<(i64, f64)> = lags.collect();
    weights.reverse();
    weights.push((0, center));
    weights.extend((1..).zip(after.iter().copied()));
    let total: f64 = weights.iter().map(|w| w.1).sum();
    let plain = call.contains_key("window");
    if total == 0.0 && !plain {
        return Err(fail(198, "weights() sum to zero"));
    }
    let term = |&(at, w): &(i64, f64)| match at {
        0 => format!("{shown}*x(t)"),
        _ if plain => format!("x(t{at:+})"),
        _ => format!("{}*x(t{at:+})", format_macro_number(w)),
    };
    let terms: Vec<String> = weights.iter().map(term).collect();
    let total = format_macro_number(total);
    Ok((weights, format!("(1/{total})*[{}]", terms.join(" + "))))
}

/// The weighted mean of the values of the sample that there are around each period.
fn moving_mean(series: &Series, weights: &[(i64, f64)]) -> Vec<f64> {
    let at = |i: usize| {
        let near = |&(by, w): &(i64, f64)| {
            let y = series.at(i, by);
            (!y.is_nan()).then_some((w * y, w))
        };
        let add = |a: (f64, f64), b: (f64, f64)| (a.0 + b.0, a.1 + b.1);
        let (sum, total) = weights.iter().filter_map(near).fold((0.0, 0.0), add);
        sum / total
    };
    (0..series.y.len()).map(at).collect()
}

/// The expression in the sample, in the order of panels and time; Stata takes it by panel if the
/// sample has several.
fn evaluate(
    session: &mut StataSession,
    [time, panel]: &[String; 2],
    exp: &str,
    kept: &[bool],
    run: &mut Run<'_>,
) -> Result<Vec<f64>, SessionError> {
    let (input, place) = (session.allocate_tempname(), session.allocate_tempname());
    let before = session.dataset().clone();
    let row = |(row, on): (usize, &bool)| if *on { row as f64 } else { f64::NAN };
    let rows: Vec<f64> = kept.iter().enumerate().map(row).collect();
    let column = f64_to_column(StataStorageType::Double, &rows);
    let data = session.dataset_mut();
    data.add_variable(StataVariable::new(&place, column))?;
    let by = match kept_panels(&panel_numbers(session, panel)?, kept) {
        (_, true) => format!("by {panel}: "),
        _ => String::new(),
    };
    let generate = format!("quietly {by}generate double {input} = {exp} if {place} < .");
    let found = run(session, &format!("quietly sort {panel} {time}"))
        .and_then(|()| run(session, &generate))
        .and_then(|()| Ok((numbers(session, &place)?, numbers(session, &input)?)));
    *session.dataset_mut() = before;
    let (places, values) = found?;
    let mut y = vec![f64::NAN; kept.len()];
    for (place, value) in places.iter().zip(values).filter(|(p, _)| !p.is_nan()) {
        y[*place as usize] = value;
    }
    Ok(y)
}

/// The rows of the sample by panel and period.
fn all_series(
    session: &StataSession,
    [time, panel]: &[String; 2],
    kept: &[bool],
    y: &[f64],
    forecast: bool,
) -> Result<Vec<Series>, SessionError> {
    let times = numbers(session, time)?;
    let panels = panel_numbers(session, panel)?;
    let delta = ts_delta(session.dataset());
    if forecast && times.iter().chain(&panels).any(|v| v.is_nan()) {
        return Err(fail(198, "forecast() with missing times or panels"));
    }
    // The rows without a panel value are one more panel.
    let mut rows: Vec<usize> = (0..kept.len()).collect();
    let by_panel = |a: usize, b: usize| panels[a].total_cmp(&panels[b]);
    rows.sort_by(|a, b| by_panel(*a, *b).then(times[*a].total_cmp(&times[*b])));
    let mut found: Vec<Series> = Vec::new();
    for rows in
        rows.chunk_by(|a, b| by_panel(*a, *b).is_eq() && times[*a].is_nan() == times[*b].is_nan())
    {
        let panel = panels[rows[0]];
        let before = found.last().filter(|s| s.is_of(panel));
        let before = before.map_or(0, |s| s.rows.iter().flatten().count());
        let timeless = times[rows[0]].is_nan().then_some(before);
        let place = |i: usize| match timeless {
            Some(_) => i,
            None => ((times[rows[i]] - times[rows[0]]) / delta).round() as usize,
        };
        let length = place(rows.len() - 1) + 1;
        if length > 50_000_000 {
            return Err(fail(901, "the time variable has too many periods"));
        }
        let mut series = Series {
            panel,
            origin: times[rows[0]],
            y: vec![f64::NAN; length],
            rows: vec![None; length],
            inside: vec![false; length],
            timeless,
        };
        for (i, &row) in rows.iter().enumerate() {
            let at = place(i);
            if series.rows[at].replace(row).is_some() {
                return Err(fail(451, "repeated time values"));
            }
            if kept[row] {
                (series.y[at], series.inside[at]) = (y[row], true);
            }
        }
        found.push(series);
    }
    Ok(found)
}

/// Add the smoothed variable, and rows for the forecasts that go beyond the data.
fn store(
    session: &mut StataSession,
    [time, panel]: &[String; 2],
    variable: (&str, String, StataStorageType),
    found: Vec<(&Series, usize, Vec<f64>)>,
) -> Result<(), SessionError> {
    let delta = ts_delta(session.dataset());
    let times = numbers(session, time)?;
    let data = session.dataset_mut();
    let keys = data.sort_keys().to_vec();
    let mut column = vec![f64::NAN; times.len()];
    let mut new = Vec::new();
    for (series, first, values) in found {
        for (i, value) in (first..).zip(values) {
            match series.rows.get(i) {
                Some(Some(row)) => column[*row] = value,
                Some(None) => {}
                None => {
                    new.push((series.panel, series.origin + i as f64 * delta));
                    column.push(value);
                }
            }
        }
    }
    let (name, label, storage) = variable;
    if data.variable(name).is_some() {
        data.remove_variable(name)?;
    }
    // An integer time variable is made wide enough for the last new time.
    let last = new.iter().map(|(_, at)| *at).fold(f64::NAN, f64::max);
    let storage_of = data.variable(time).map(StataVariable::storage_type);
    let wider = storage_of.and_then(|now| required_numeric_type_for_int_promotion(now, last));
    if let Some(wider) = wider.filter(|_| !new.is_empty()) {
        data.recast_variable_data(time, f64_to_column(wider, &times))?;
    }
    if !new.is_empty() {
        data.set_obs(column.len())?;
    }
    for (row, (id, at)) in (times.len()..).zip(&new) {
        let number = |v: f64| StataValue::Numeric(StataNum::Finite(v));
        data.set_cell(time, row, number(*at))?;
        if !panel.is_empty() {
            data.set_cell(panel, row, number(*id))?;
        }
    }
    let mut stored = StataVariable::new(name, f64_to_column(storage, &column));
    let label = crate::byte_text::truncate_label_bytes(label.as_bytes(), 80);
    stored.set_label_bytes(Some(label));
    data.add_variable(stored)?;
    if !new.is_empty() && !keys.is_empty() {
        crate::commands::data::exec_sort(session, &keys.join(" "))?;
    }
    Ok(())
}

pub fn exec_tssmooth(
    session: &mut StataSession,
    rest: &str,
    run: &mut Run<'_>,
) -> Result<(), SessionError> {
    tssmooth(session, rest, run).inspect_err(|_| session.r_returns_mut().clear())
}

fn tssmooth(session: &mut StataSession, rest: &str, run: &mut Run<'_>) -> Result<(), SessionError> {
    let rest = rest.trim();
    let end = rest.find(|c: char| !c.is_ascii_lowercase());
    let (word, rest) = rest.split_at(end.unwrap_or(rest.len()));
    let names = "ma exponential dexponential hwinters shwinters nl";
    let mut names = names.split(' ').filter(|name| name.starts_with(word));
    let (kind, name) = match names.next().filter(|_| !word.is_empty()) {
        Some("nl") => return Err(SessionError::not_implemented("tssmooth nl")),
        Some(name @ "ma") => (Kind::Ma, name),
        Some(name @ "exponential") => (Kind::Exponential, name),
        Some(name @ "dexponential") => (Kind::Double, name),
        Some(name @ "hwinters") => (Kind::Holt, name),
        Some(name) => (Kind::Seasonal, name),
        None => return Err(fail(198, "tssmooth: unknown smoother")),
    };
    if rest.trim().is_empty() {
        return Err(fail(100, "newvarname required"));
    }
    let syntax = || fail(198, "invalid syntax");
    let (target, body) = rest.split_once('=').ok_or_else(syntax)?;
    let (storage, target) = match *target.split_whitespace().collect::<Vec<_>>() {
        [] => return Err(fail(7, "'=' found where name expected")),
        [name] | ["float", name] => (StataStorageType::Float, name),
        ["double", name] => (StataStorageType::Double, name),
        _ => return Err(syntax()),
    };
    let extra = match kind {
        Kind::Ma => "Window(numlist integer >=0 max=3) WEights(string)",
        Kind::Exponential => "PArms(numlist >0 <1 max=1) s0(numlist max=1)",
        Kind::Double => "PArms(numlist >0 <1 max=1) s0(numlist min=2 max=2)",
        Kind::Holt => "PArms(numlist >=0 <=1 min=2 max=2) s0(numlist min=2 max=2) Diff",
        Kind::Seasonal => {
            "PArms(numlist >=0 <=1 min=3 max=3) s0(numlist min=2 max=2) ADDitive \
             PERiod(numlist integer >1 max=1) NORMalize ALTstarts sn0_0(string) sn0_v(string) \
             snt_v(string)"
        }
    };
    let common = match kind {
        Kind::Ma => "",
        _ => "SAMp0(numlist integer >1 max=1) Forecast(integer 0)",
    };
    let call = read_call(
        session,
        &format!("=exp [if] [in] [, replace {extra} {common}]"),
        &format!("={body}"),
    )?;
    if !crate::commands::is_valid_stata_name_syntax(target) {
        return Err(syntax());
    }
    if session.dataset().variable(target).is_some() && !call.contains_key("replace") {
        return Err(fail(110, &format!("variable {target} already defined")));
    }
    let part = |name| call.get(name).map_or("", String::as_str);
    let numbers_of = |name: &str| call.get(name).map_or(Ok(Vec::new()), |v| expand_numlist(v));
    let one = |name: &str| numbers_of(name).map(|v| v.first().map(|v| *v as usize));
    let mut ts = tsset_names(session);
    if ts[0].is_empty() {
        return Err(time_not_set());
    }
    let forecast: i64 = part("forecast").parse().unwrap_or(0);
    let lost = is_lost_panel(session, &ts[1]);
    if lost {
        ts[1].clear();
    }
    let mut smoother = Smoother {
        kind,
        parms: numbers_of("parms")?,
        start: numbers_of("s0")?,
        before: one("samp0")?,
        forecast: usize::try_from(forecast).map_err(|_| fail(125, "forecast() invalid"))?,
        from_changes: call.contains_key("diff"),
        additive: call.contains_key("additive"),
        period: one("period")?.unwrap_or(0),
        checked: call.contains_key("period"),
        float: storage == StataStorageType::Float,
        double: session.default_numeric_type() == StataStorageType::Double,
        several: false,
        sample: 0,
    };
    if !smoother.start.is_empty() && smoother.before.is_some() {
        return Err(fail(198, "s0() and samp0() may not be combined"));
    }
    let options = ["normalize", "altstarts", "sn0_0", "sn0_v", "snt_v"];
    if let Some(option) = options.iter().find(|name| call.contains_key(**name)) {
        let what = format!("tssmooth shwinters, {option}");
        return Err(SessionError::not_implemented(what));
    }
    if kind == Kind::Seasonal && smoother.period == 0 {
        let time = session.dataset().variable(&ts[0]);
        smoother.period = match time.map(|v| v.display_format.get(..3)) {
            Some(Some("%tm")) => 12,
            Some(Some("%tq")) => 4,
            Some(Some("%th")) => 2,
            _ => return Err(fail(198, "period() required")),
        };
    }
    if matches!(kind, Kind::Holt | Kind::Seasonal) && smoother.parms.is_empty() {
        let what = format!("tssmooth {name} without parms()");
        return Err(SessionError::not_implemented(what));
    }
    let weights = match kind {
        Kind::Ma => Some(moving_weights(&call)?),
        _ => None,
    };

    let (_, if_expr, in_range) = extract_if_in(&format!("{} {}", part("if"), part("in")))?;
    let kept = eval_row_mask(session, if_expr.as_deref(), in_range.as_ref())?;
    let rows = kept.iter().filter(|on| **on).count();
    if rows == 0 {
        return Err(fail(198, "no observations"));
    }
    let exp = part("exp").trim_start_matches([' ', '=']);
    let y = evaluate(session, &ts, exp, &kept, run)?;
    let series = all_series(session, &ts, &kept, &y, forecast > 0)?;
    if lost && forecast > 0 {
        return Err(fail(2000, "no observations"));
    }
    if lost && kind != Kind::Ma && series.iter().any(|s| s.rows.contains(&None)) {
        return Err(SessionError::not_implemented(
            "tssmooth of data with gaps in the time variable and without the panel variable of tsset",
        ));
    }
    let several = kept_panels(&panel_numbers(session, &ts[1])?, &kept).1;
    (smoother.several, smoother.sample) = (several, rows);
    // With rows of this kind the search of `dexponential` starts with so few values that all
    // parameters are equally good, and rounding decides.
    let refused = |s: &Series| s.timeless.is_some() || s.panel.is_nan() && !several;
    let refused = series.iter().any(|s| s.used() > 0 && refused(s));
    if kind == Kind::Double && smoother.parms.is_empty() && refused {
        let what = "tssmooth dexponential without parms(), of rows without a time or a panel";
        return Err(SessionError::not_implemented(what));
    }

    let mut results = Vec::new();
    let mut found: Vec<(&Series, usize, Vec<f64>)> = Vec::new();
    let (label, formula);
    let panels = series.chunk_by(|a, b| !several || a.is_of(b.panel));
    let used = panels.map(|panel| panel.iter().map(Series::used).sum::<usize>());
    let longest = used.max().unwrap_or(0);
    let seasons = smoother.before.filter(|_| kind == Kind::Seasonal);
    let least = if smoother.checked { 2 } else { 0 } * smoother.period;
    if longest < seasons.unwrap_or(0).max(least) {
        return Err(fail(125, "period() or samp0() is out of range"));
    }
    if let Some((weights, text)) = &weights {
        let (lags, leads) = (-weights[0].0, weights[weights.len() - 1].0);
        let half = longest as i64 / 2;
        let (option, given, rc) = match call.get("window") {
            Some(given) => ("window", given, 125),
            None => ("weights", &call["weights"], 198),
        };
        if lags > half || leads > half || half == 0 {
            return Err(fail(rc, "the window is too long"));
        }
        found.extend(series.iter().map(|s| (s, 0, moving_mean(s, weights))));
        label = format!("ma: x(t)= {exp}: {option}({given})");
        let by = match several {
            false => String::new(),
            true => format!("by {} : ", ts[1]),
        };
        formula = Some(format!("{by}{text}; x(t)= {exp}"));
        session.write_output_line(&format!(
            "The smoother applied was\n     {text}; x(t)= {exp}"
        ));
        results.push(("N".to_string(), rows as f64));
        results.extend(weights.iter().map(|(at, w)| match at {
            0 => ("w0".to_string(), *w),
            1.. => (format!("wlead{at}"), *w),
            _ => (format!("wlag{}", -at), *w),
        }));
    } else {
        // Stata fills gaps, which moves the rows without a time or a panel behind them.
        let sample: Vec<&Series> = series.iter().filter(|s| s.used() > 0).collect();
        let loose = !several && sample.len() > 1 || sample.iter().any(|s| s.timeless.is_some());
        if loose && sample.iter().any(|s| s.rows.contains(&None)) {
            return Err(SessionError::not_implemented(
                "tssmooth of rows without a time or a panel and data with gaps in the time variable",
            ));
        }
        let mut parms = Vec::new();
        // One panel in the sample stands alone, more of them bring the others along.
        let start = series.iter().position(|s| several || s.used() > 0);
        let start = start.unwrap_or(0);
        let count = if several { series.len() } else { 1 };
        for (at, panel) in series.iter().enumerate().skip(start).take(count) {
            if panel.timeless.is_some_and(|before| before > 0) && at > start {
                continue;
            }
            results.clear();
            let (mut first, mut values) = (0, Vec::new());
            match smoother.smooth(&series, at) {
                Ok(fit) => {
                    // Without `forecast()`, `dexponential, parms()` keeps the last panel only.
                    if kind == Kind::Double && !smoother.parms.is_empty() && forecast == 0 {
                        found.clear();
                    }
                    let named;
                    (first, values, parms, named) = fit;
                    results.extend(named.into_iter().map(|(name, v)| (name.to_string(), v)));
                }
                // A panel that is too short stays missing.
                Err(error) if several && matches!(error.rc(), 2000 | 2001) => {}
                Err(error) => return Err(error),
            }
            found.push((panel, first, values));
        }
        // Every panel gets as many new rows as the one that needs most.
        if forecast > 0 {
            let new = |s: &Series| {
                let last = s.y.iter().rposition(|v| !v.is_nan())?;
                Some((last + 1 + smoother.forecast).saturating_sub(s.rows.len()))
            };
            let most = found.iter().filter_map(|f| new(f.0)).max().unwrap_or(0);
            for (panel, first, values) in &mut found {
                values.resize(panel.rows.len() + most - *first, f64::NAN);
            }
        }
        let digits = if parms.len() == 1 { 4 } else { 3 };
        let shown: Vec<String> = parms.iter().map(|v| format!("{v:.digits$}")).collect();
        let shown = shown.join(" ");
        label = match kind {
            _ if parms.is_empty() => String::new(),
            Kind::Exponential if smoother.parms.is_empty() => format!("parms({shown}) = {exp}"),
            Kind::Double if smoother.parms.is_empty() => format!("dexpc({shown}) = {exp}"),
            Kind::Exponential => format!("exp parms({shown}) = {exp}"),
            Kind::Double => format!("dexp parms({shown}) = {exp}"),
            Kind::Holt => format!("hw parms({shown}) = {exp}"),
            _ if smoother.additive => format!("shw-add parms({shown}) = {exp}"),
            _ => format!("shw parms({shown}) = {exp}"),
        };
        let given = matches!(kind, Kind::Exponential | Kind::Double) && !smoother.parms.is_empty();
        formula = (!given && !parms.is_empty()).then(|| label.clone());
        for (name, value) in &results {
            session.write_output_line(&format!("{name:>10} = {}", format_macro_number(*value)));
        }
    }
    store(session, &ts, (target, label, storage), found)?;
    if let Some(text) = formula {
        session
            .dataset_mut()
            .set_characteristic(target, "tssmoother", text.trim_end());
    }

    let method = match kind {
        Kind::Ma => call.get("weights").map(|_| "ma"),
        Kind::Seasonal if smoother.additive => Some("shwinters, additive"),
        Kind::Seasonal => Some("shwinters, multiplicative"),
        _ => Some(name),
    };
    let r = session.r_returns_mut();
    r.clear();
    for (name, value) in results {
        r.set_scalar(&name, StataScalar::from_f64(value));
    }
    let macros = [
        ("method", method.unwrap_or("")),
        ("exp", exp),
        ("timevar", &ts[0]),
        ("panelvar", &ts[1]),
    ];
    for (name, value) in macros.into_iter().filter(|m| !m.1.is_empty()) {
        r.set_macro(name, value);
    }
    Ok(())
}
