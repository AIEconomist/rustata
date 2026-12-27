//! `twoway contour` and `twoway contourline` (black-box Stata 19.5): the grid of every x and every
//! y of the sample, its interpolated points, and the regions and lines between the cuts.

use std::collections::BTreeMap;

use faer::Mat;
use faer::prelude::Solve;

use super::gr_edit::resolve_stata_color;
use super::{
    ParsedOption, SERIES_PALETTE, not_yet, numlist_arg, opt_is, parse_count, parse_stata_width,
    split_options, split_quoted_tokens,
};
use crate::commands::split_tokens;
use crate::session::SessionError;

/// A larger grid is thinned to this many lines in each direction.
const MAX_GRID_LINES: usize = 100;
/// The spline goes through at most this many observations.
const MAX_KNOTS: usize = 1000;

/// Options of `contour` and `contourline`.
#[derive(Debug, Clone, Default)]
pub(super) struct ContourOptions {
    cuts: Vec<f64>,
    levels: Option<usize>,
    colors: Vec<Option<String>>,
    first_color: Option<String>,
    last_color: Option<String>,
    color_lines: bool,
    /// `clwidths()`: the width of each line.
    pub(super) line_widths: Vec<Option<f64>>,
    /// `interp(none)`: a grid point without an observation stays empty.
    pub(super) no_interpolation: bool,
    pub(super) heatmap: bool,
}

/// Points of several paths and the index at which each path but the first starts.
pub(super) type Paths = (Vec<(f64, f64)>, Vec<usize>);

impl ContourOptions {
    /// Consume an option of `contour`, or of `contourline` (`lines`).
    pub(super) fn take(&mut self, lines: bool, opt: &ParsedOption) -> Result<bool, SessionError> {
        let n = opt.name.as_str();
        let arg = opt.arg.as_deref();
        let text = arg.unwrap_or("").trim();
        if opt_is(n, "ccuts", 4) {
            self.cuts = numlist_arg(arg)?;
        } else if opt_is(n, "levels", 3) {
            self.levels = (text != "0").then(|| parse_count(opt)).transpose()?;
        } else if opt_is(n, "ccolors", 4) {
            let none = |word: &String| (word == "none").then(|| word.clone());
            let color = |word: &String| resolve_stata_color(word).or_else(|| none(word));
            self.colors = split_quoted_tokens(text)?.iter().map(color).collect();
        } else if opt_is(n, "clwidths", 3) && lines {
            let words = split_quoted_tokens(text)?;
            self.line_widths = words.iter().map(|w| parse_stata_width(w)).collect();
        } else if opt_is(n, "scolor", 2) {
            self.first_color = resolve_stata_color(text);
        } else if opt_is(n, "ecolor", 2) {
            self.last_color = resolve_stata_color(text);
        } else if opt_is(n, "interp", 3) {
            if opt_is(text, "shepard", 4) {
                return Err(not_yet("twoway contour,", "interp(shepard)"));
            }
            // Any other word than these two, in capitals or shorter, turns it off.
            self.no_interpolation = !text.is_empty() && !opt_is(text, "thinplatespline", 4);
        } else if arg.is_some() {
            return Ok(matches!(n, "format" | "crule"));
        } else if n == "heatmap" && !lines {
            self.heatmap = true;
        } else if opt_is(n, "colorlines", 6) && lines {
            self.color_lines = true;
        } else {
            return Ok(opt_is(n, "reversekey", 3) || n == "minmax");
        }
        Ok(true)
    }

    /// The cuts, ascending: `ccuts()`, `levels()`, or the labels of the z axis. Black-box Stata
    /// 19.5: every `zlabel()` (`labels`) gives a rule (`#5`, `0(10)60`), single values or both;
    /// with `add` those before it stay, but there is only one rule. With a rule the first and the
    /// last label are no cut.
    pub(super) fn cuts(&self, labels: &[String], z: &[f64]) -> Result<Vec<f64>, SessionError> {
        let levels = self.levels.filter(|&n| n > 1);
        if !self.cuts.is_empty() && levels.is_some() {
            let message = "options ccuts() and levels() may not be combined";
            return Err(SessionError::runtime(198, message));
        }
        let lo = z.iter().copied().fold(f64::INFINITY, f64::min);
        let hi = z.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let mut cuts = self.cuts.clone();
        if let Some(n) = levels {
            let step = (hi - lo) / n as f64;
            cuts = (1..n).map(|k| lo + step * k as f64).collect();
        } else if cuts.is_empty() {
            let mut rule = Some(axis_labels(lo, hi, 5));
            let numbers = |words: &[&str]| numlist_arg(Some(&words.join(" ")));
            for label in labels {
                let (text, options) = split_options(label);
                // The words in quotes are the text of the labels.
                let mut words = split_tokens(text, true).0;
                words.retain(|word| !word.contains('"'));
                let text = words.join(" ").replace('(', " (").replace(')', ") ");
                let words: Vec<&str> = text.split_whitespace().collect();
                if words.is_empty() {
                    continue;
                }
                if !options.split_whitespace().any(|word| word == "add") {
                    (rule, cuts) = (None, Vec::new());
                }
                let (len, new) = match words[..] {
                    ["none", ..] => (1, None),
                    ["minmax", ..] => (1, Some(vec![lo, hi])),
                    [word, ..] if word.starts_with('#') => {
                        let n = word.trim_start_matches('#').parse().unwrap_or(5);
                        (1, Some(axis_labels(lo, hi, n)))
                    }
                    [_, step, _, ..] if step.starts_with('(') && !step.starts_with("(-") => {
                        (3, Some(numbers(&words[..3])?))
                    }
                    _ => (0, None),
                };
                rule = new.or(rule);
                cuts.extend(numbers(&words[len..])?);
            }
            if let Some(rule) = rule {
                cuts.extend(rule);
                cuts.sort_by(f64::total_cmp);
                if cuts.len() > 1 {
                    cuts.remove(0);
                    cuts.truncate((cuts.len() - 1).max(1));
                }
            }
        }
        cuts.retain(|cut| cut.is_finite());
        cuts.sort_by(f64::total_cmp);
        cuts.dedup();
        Ok(cuts)
    }

    /// The colour of region or line `level` of `count`: `ccolors()`, or a step of the way from
    /// `scolor()` to `ecolor()`. Lines have the colour of their plot unless they get their own.
    pub(super) fn color(&self, lines: bool, level: usize, count: usize) -> Option<String> {
        if let Some(Some(color)) = self.colors.get(level) {
            return Some(color.clone());
        }
        if lines && !self.color_lines {
            return None;
        }
        let first = self.first_color.as_deref().unwrap_or("#E6ECF9");
        let last = self.last_color.as_deref().unwrap_or(SERIES_PALETTE[0]);
        let share = level as f64 / (count.max(2) - 1) as f64;
        let mut color = "#".to_string();
        for at in [1, 3, 5] {
            let [a, b] = [first, last].map(|hex| {
                let part = hex.get(at..at + 2).unwrap_or("0");
                f64::from(u8::from_str_radix(part, 16).unwrap_or(0))
            });
            color += &format!("{:02x}", (a + share * (b - a)).round() as u8);
        }
        Some(color)
    }
}

/// The labels of an axis from `lo` to `hi`: steps of 1, 2 or 5 times a power of ten, as near to
/// `n` labels as possible.
fn axis_labels(lo: f64, hi: f64, n: usize) -> Vec<f64> {
    if !(hi > lo && n > 1) {
        return Vec::new();
    }
    let power = ((hi - lo) / (n - 1) as f64).log10().floor() as i32;
    let distance = |step: f64| ((hi - lo) / step + 1.0 - n as f64).abs();
    let step = [power - 1, power, power + 1]
        .into_iter()
        .flat_map(|p| [1.0, 2.0, 5.0].map(|m: f64| m * 10f64.powi(p)))
        .min_by(|a, b| distance(*a).total_cmp(&distance(*b)))
        .unwrap_or(hi - lo);
    let nearest = |v: f64, round: f64| (v / step + round).floor() as i64;
    let labels = nearest(lo, 0.43)..=nearest(hi, 0.57);
    labels.map(|i| i as f64 * step).collect()
}

/// `z` over the grid of every `x` and `y`.
#[derive(Debug)]
pub(super) struct Surface {
    xs: Vec<f64>,
    ys: Vec<f64>,
    z: Vec<Option<f64>>,
}

impl Surface {
    /// The surface through the observations `(x, y, z)`. Of two at one point the last one counts
    /// (in Stata any of them).
    pub(super) fn new(
        rows: &[(f64, f64, Option<f64>)],
        options: &ContourOptions,
        lines: bool,
    ) -> Result<Self, SessionError> {
        // Adding 0 turns -0 into 0.
        let key = |x: f64, y: f64| ((x + 0.0).to_bits(), (y + 0.0).to_bits());
        let known = rows
            .iter()
            .filter_map(|&(x, y, z)| Some((key(x, y), [x, y, z?])));
        let known: BTreeMap<(u64, u64), [f64; 3]> = known.collect();
        let grid = |of: fn(&(f64, f64, Option<f64>)) -> f64| {
            let mut values: Vec<f64> = rows.iter().map(|row| of(row) + 0.0).collect();
            values.sort_by(f64::total_cmp);
            values.dedup();
            thin(&values, MAX_GRID_LINES)
        };
        let (xs, ys) = (grid(|row| row.0), grid(|row| row.1));
        let points = ys.iter().flat_map(|&y| xs.iter().map(move |&x| (x, y)));
        let points: Vec<(f64, f64)> = points.collect();
        let known_z = |&(x, y): &(f64, f64)| known.get(&key(x, y)).map(|knot| knot[2]);
        let mut z: Vec<Option<f64>> = points.iter().map(known_z).collect();
        if z.contains(&None) && options.no_interpolation && lines {
            return Err(not_yet("twoway contourline,", "interp(none)"));
        } else if z.contains(&None) && !options.no_interpolation {
            let knots: Vec<[f64; 3]> = known.into_values().collect();
            let values = spline(&thin(&knots, MAX_KNOTS), &points)?;
            for (z, value) in z.iter_mut().zip(values) {
                z.get_or_insert(value);
            }
        }
        Ok(Self { xs, ys, z })
    }

    /// The corners `(x, y, z)` of every cell of the grid, in turn around the cell.
    fn cells(&self) -> impl Iterator<Item = [(f64, f64, Option<f64>); 4]> {
        let width = self.xs.len();
        (1..self.ys.len()).flat_map(move |j| {
            (1..width).map(move |i| {
                [(i - 1, j - 1), (i, j - 1), (i, j), (i - 1, j)]
                    .map(|(i, j)| (self.xs[i], self.ys[j], self.z[j * width + i]))
            })
        })
    }

    /// The region of `level`, the number of cuts below it. The part of a cell below a cut is drawn
    /// over the higher regions. Around an empty corner, and everywhere in a `heatmap`, each corner
    /// fills its quarter of the cell instead. A corner on a cut is below it, in a `heatmap` above.
    pub(super) fn region(&self, cuts: &[f64], level: usize, heatmap: bool) -> Paths {
        let level_of = |z| cuts.partition_point(|&cut| cut < z || (heatmap && cut == z));
        let mut paths = Paths::default();
        for cell in self.cells() {
            if let Some(corners) = complete(&cell).filter(|_| !heatmap) {
                let top = corners.map(|c| level_of(c.2)).into_iter().max();
                let part = below(&corners, cuts.get(level).copied().unwrap_or(f64::INFINITY));
                if top == Some(level) || (top > Some(level) && part.len() > 2) {
                    push_path(&mut paths, part.iter().map(|p| (p.0, p.1)));
                }
                continue;
            }
            let (xm, ym) = ((cell[0].0 + cell[2].0) / 2.0, (cell[0].1 + cell[2].1) / 2.0);
            for (x, y, z) in cell {
                if z.is_some_and(|z| level_of(z) == level) {
                    push_path(&mut paths, [(x, y), (xm, y), (xm, ym), (x, ym)]);
                }
            }
        }
        paths
    }

    /// The line where the surface crosses `cut`, cell by cell. In a cell without a corner below
    /// `cut` it joins the corners on it, open unless all four are.
    pub(super) fn line(&self, cut: f64) -> Paths {
        let mut paths = Paths::default();
        for corners in self.cells().filter_map(|cell| complete(&cell)) {
            let part = below(&corners, cut);
            let closed = part.len() == 4 || part.iter().any(|p| !p.2);
            let sides = part.iter().zip(part.iter().cycle().skip(1));
            for (a, b) in sides.take(part.len().saturating_sub(usize::from(!closed))) {
                if a.2 && b.2 {
                    push_path(&mut paths, [(a.0, a.1), (b.0, b.1)]);
                }
            }
        }
        paths
    }
}

fn push_path(paths: &mut Paths, points: impl IntoIterator<Item = (f64, f64)>) {
    if !paths.0.is_empty() {
        paths.1.push(paths.0.len());
    }
    paths.0.extend(points);
}

/// The corners of a cell without an empty one.
fn complete(cell: &[(f64, f64, Option<f64>); 4]) -> Option<[(f64, f64, f64); 4]> {
    let [a, b, c, d] = cell.map(|(x, y, z)| z.map(|z| (x, y, z)));
    Some([a?, b?, c?, d?])
}

/// The part of a cell below `cut`, as `(x, y, whether the point is on the cut)`.
fn below(corners: &[(f64, f64, f64); 4], cut: f64) -> Vec<(f64, f64, bool)> {
    let mut part = Vec::with_capacity(6);
    for (k, a) in corners.iter().enumerate() {
        let b = corners[(k + 1) % 4];
        if a.2 <= cut {
            part.push((a.0, a.1, a.2 == cut));
        }
        if (a.2 < cut && cut < b.2) || (b.2 < cut && cut < a.2) {
            let share = (cut - a.2) / (b.2 - a.2);
            part.push((a.0 + share * (b.0 - a.0), a.1 + share * (b.1 - a.1), true));
        }
    }
    part
}

/// At most `max` of the `items`, evenly spread, with the first and the last one.
fn thin<T: Copy>(items: &[T], max: usize) -> Vec<T> {
    let n = items.len();
    if n <= max {
        return items.to_vec();
    }
    (0..max).map(|k| items[k * (n - 1) / (max - 1)]).collect()
}

/// The thin-plate spline through `knots` (a sum of `r^2 ln r` over them, and a plane) at `points`;
/// empty where the knots lie on one line, r(199) where rounding would show.
fn spline(knots: &[[f64; 3]], points: &[(f64, f64)]) -> Result<Vec<f64>, SessionError> {
    let Some(&[x0, y0, _]) = knots.first() else {
        return Ok(Vec::new());
    };
    // Moving the knots, and one scale for both coordinates, leave the surface as it is.
    let spans = [0, 1].map(|axis| {
        let distances = knots.iter().map(|k| (k[axis] - knots[0][axis]).abs());
        distances.fold(0.0, f64::max)
    });
    let size = spans[0].hypot(spans[1]);
    let scaled = |x: f64, y: f64| ((x - x0) / size, (y - y0) / size);
    let at: Vec<(f64, f64)> = knots.iter().map(|k| scaled(k[0], k[1])).collect();
    // Whether they lie on one line does not depend on the units of x and y.
    let unit = |k: &[f64; 3]| ((k[0] - x0) / spans[0], (k[1] - y0) / spans[1]);
    let mut units = knots.iter().map(unit);
    let far = (units.clone()).max_by(|a, b| a.0.hypot(a.1).total_cmp(&b.0.hypot(b.1)));
    let far = far.unwrap_or_default();
    let apart = units.any(|k| (far.0 * k.1 - far.1 * k.0).abs() > 1e-9);
    if !apart {
        return Ok(Vec::new());
    }
    let n = at.len();
    let term = |(x, y): (f64, f64), k: usize| match at.get(k) {
        Some(knot) => {
            let square = (knot.0 - x).powi(2) + (knot.1 - y).powi(2);
            // 0 at the knot itself.
            square * square.max(f64::MIN_POSITIVE).ln()
        }
        None => [1.0, x, y][k - n],
    };
    let system = Mat::from_fn(n + 3, n + 3, |i, k| match (at.get(i), at.get(k)) {
        (Some(&point), _) => term(point, k),
        (None, Some(&point)) => term(point, i),
        (None, None) => 0.0,
    });
    let z = Mat::from_fn(n + 3, 1, |i, _| knots.get(i).map_or(0.0, |k| k[2]));
    let weights = system.partial_piv_lu().solve(&z);
    let lo = knots.iter().map(|k| k[2]).fold(f64::INFINITY, f64::min);
    let hi = knots.iter().map(|k| k[2]).fold(f64::NEG_INFINITY, f64::max);
    let spread = (hi - lo).max(1e-8 * hi.abs().max(lo.abs()));
    // The digits lost in the sum are a good measure of the error of the weights.
    let value = |&(x, y): &(f64, f64)| {
        let point = scaled(x, y);
        let parts = (0..n + 3).map(|k| weights[(k, 0)] * term(point, k));
        let (value, sum) = parts.fold((0.0, 0.0), |(v, s), part| (v + part, s + part.abs()));
        (sum * f64::EPSILON <= 1e-4 * spread).then_some(value)
    };
    let unlike = || not_yet("twoway contour,", "interp() of x and y so unlike in scale");
    (points.iter().map(value).collect::<Option<_>>()).ok_or_else(unlike)
}
