//! Agreement of raters and areas under ROC curves: `kap`, `kappa`, `roctab` and `roccomp`.
//! Formulas, error codes, `r()` and tables follow black-box Stata 19.5.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use crate::commands::data_glue::{norm_cdf, norm_inv};
use crate::commands::graphics::{exec_twoway, histogram_weights};
use crate::commands::inspect::abbreviated_name;
use crate::commands::stats::exec_stats_command;
use crate::commands::vars_egen::{exec_vars_command, lookup_value_label};
use crate::commands::{eval_row_mask, parse_in_range};
use crate::dataset::{
    ColumnData, PackedCol, PackedDouble, StataDataset, StataNum, StataValue, StataVariable,
};
use crate::estimation::ml_common::{chi2_tail, wald_invsym};
use crate::estimation::postest_diag::{is_lroc_curve_option, is_lroc_global_graph_option};
use crate::runtime::ado_loader::{bind_command_line, split_option_tokens};
use crate::runtime::ado_support::bound;
use crate::runtime::expr_ext::format_display_padded;
use crate::session::{
    MatrixCell, SessionError, StataMatrix, StataScalar, StataSession, format_macro_number,
};

type Args = [(String, String)];
type Done = Result<(), SessionError>;
/// A variable and its values, `NaN` for the missing ones.
type Column = (StataVariable, Vec<f64>);

/// Run `kap`, `kappa`, `roctab` or `roccomp`. After an error `r()` is empty.
pub(crate) fn exec(session: &mut StataSession, command: &str, rest: &str) -> Done {
    let done = match command {
        "kap" => kap(session, rest),
        "kappa" => kappa(session, rest),
        "roctab" => roctab(session, rest),
        _ => roccomp(session, rest),
    };
    done.inspect_err(|_| session.r_returns_mut().clear())
}

fn fail<T>(code: i32, message: impl Into<String>) -> Result<T, SessionError> {
    Err(SessionError::runtime(code, message))
}

fn given<'a>(args: &'a Args, name: &str) -> Option<&'a str> {
    Some(bound(args, name)).filter(|value| !value.is_empty())
}

/// The frequency weight of each row, `0` outside `if` and `in` and where a value of `needed` is
/// missing. `kap` drops rows with a negative weight, the others refuse them.
fn row_weights(
    session: &StataSession,
    args: &Args,
    kap: bool,
    needed: &[Column],
) -> Result<Vec<f64>, SessionError> {
    let range = given(args, "in").map(parse_in_range).transpose()?;
    let mut mask = eval_row_mask(session, given(args, "if"), range.as_ref())?;
    for (at, on) in mask.iter_mut().enumerate() {
        *on &= needed.iter().all(|column| !column.1[at].is_nan());
    }
    let weight = given(args, "weight").map(|kind| {
        let exp = bound(args, "exp").trim_start_matches('=');
        let positive = || format!("max(0, {exp})");
        (kind.to_string(), if kap { positive() } else { exp.into() })
    });
    histogram_weights(session, weight.as_ref(), &mask)
}

fn columns(session: &StataSession, args: &Args) -> Result<Vec<Column>, SessionError> {
    let data = session.dataset();
    let column = |name| {
        let Some(variable) = data.variable(name) else {
            return fail(111, format!("variable {name} not found"));
        };
        let value = |at| variable.data().get_num(at).and_then(|v| v.finite());
        let values = (0..data.n_obs()).map(|at| value(at).unwrap_or(f64::NAN));
        Ok((variable.clone(), values.collect()))
    };
    let names = bound(args, "varlist").split_whitespace();
    names.map(column).collect()
}

/// Numbers as `display` shows them with their formats. One more `%` stays behind the number.
fn row(cells: &[(f64, &str)]) -> String {
    let show = |&(value, format): &(f64, &str)| {
        let percent = format.strip_suffix('%');
        let text = format_display_padded(StataNum::from_f64(value), percent.unwrap_or(format));
        text.unwrap_or_default() + if percent.is_some() { "%" } else { "" }
    };
    cells.iter().map(show).collect()
}

/// `level(#)` and the title of the interval.
fn level(args: &Args) -> (f64, String) {
    let level = bound(args, "level").parse().unwrap_or(95.0);
    let title = format!("[{}% conf. interval]", format_macro_number(level));
    (level, format!("{title:>26}"))
}

fn return_scalars(session: &mut StataSession, scalars: &[(&str, f64)]) {
    let results = session.r_returns_mut();
    results.clear();
    for (name, value) in scalars {
        results.set_scalar(*name, StataScalar::from_f64(*value));
    }
}

/// A matrix with the rows `r1`, `r2`, ...
fn matrix(columns: &[String], values: Vec<f64>) -> StataMatrix {
    let rows = values.len() / columns.len();
    let cell = |value| match StataNum::from_f64(value) {
        StataNum::Finite(value) => MatrixCell::Finite(value),
        StataNum::Missing(missing) => MatrixCell::Missing(missing),
    };
    StataMatrix {
        rows,
        cols: columns.len(),
        row_stripes: (1..=rows)
            .map(|i| (String::new(), format!("r{i}")))
            .collect(),
        col_stripes: columns.iter().map(|c| (String::new(), c.clone())).collect(),
        values: values.into_iter().map(cell).collect(),
        notes: Default::default(),
    }
}

/// Run `command` on the dataset `other` in place of the user's data.
fn on_dataset(
    session: &mut StataSession,
    mut other: StataDataset,
    command: impl FnOnce(&mut StataSession) -> Done,
) -> Done {
    std::mem::swap(session.dataset_mut(), &mut other);
    let done = command(session);
    std::mem::swap(session.dataset_mut(), &mut other);
    done
}

fn new_variable(name: &str, values: impl Iterator<Item = f64>) -> StataVariable {
    let cells = values.map(|v| StataNum::from_f64(v).to_packed_double());
    let cells: Vec<PackedDouble> = cells.collect();
    StataVariable::new(name, ColumnData::Double(PackedCol::from(cells)))
}

/// `tabulate` of cells `[row value, column value, count]`, of which some may be empty.
fn cross_table(
    session: &mut StataSession,
    variables: [&StataVariable; 2],
    cells: &[[f64; 3]],
    options: &str,
) -> Done {
    let mut table = StataDataset::new();
    table.set_obs(cells.len())?;
    for (at, source) in variables.into_iter().enumerate() {
        let mut copy = new_variable(&source.name, cells.iter().map(|c| c[at]));
        copy.label.clone_from(&source.label);
        copy.display_format.clone_from(&source.display_format);
        copy.value_label_name.clone_from(&source.value_label_name);
        if let Some(name) = &source.value_label_name
            && let Some(texts) = session.dataset().value_labels().get(name)
        {
            table.define_value_label(name, texts.clone());
        }
        table.add_variable(copy)?;
    }
    let [first, second] = variables.map(|v| v.name.as_str());
    let mut names = ["__count", "__counts", "__counted"].into_iter();
    let count = names.find(|name| ![first, second].contains(name));
    let count = count.expect("two of the names at most are taken");
    table.add_variable(new_variable(count, cells.iter().map(|c| c[2])))?;
    let line = format!("{first} {second} [iweight={count}]{options}");
    on_dataset(session, table, |session| {
        exec_vars_command(session, "tabulate", &line)
    })
}

fn kap(session: &mut StataSession, rest: &str) -> Done {
    let syntax = "varlist(min=2 numeric) [if/] [in/] [fweight/] [, Tab Wgt(string) Absolute]";
    let args = bind_command_line(session, syntax, rest)?;
    let mut raters = columns(session, &args)?;
    if raters.len() == 2 {
        return kap_pair(session, &args, &raters);
    }
    let mut pair_only = ["tab", "wgt", "absolute"].into_iter();
    if let Some(option) = pair_only.find(|option| given(&args, option).is_some()) {
        return fail(198, format!("{option} not allowed with 3 or more raters"));
    }
    let on = row_weights(session, &args, false, &[])?;
    if on.iter().all(|weight| *weight == 0.0) {
        return fail(2000, "no observations");
    }
    // Raters without any rating do not count.
    raters.retain(|rater| (0..on.len()).any(|at| on[at] > 0.0 && !rater.1[at].is_nan()));
    match raters.len() {
        0 | 1 => return fail(498, "fewer than two raters with ratings"),
        2 => return kap_pair(session, &args, &raters),
        _ if given(&args, "weight").is_none() => {}
        _ => return fail(101, "weights not allowed with 3 or more raters"),
    }
    // How many of the `m` raters of a subject gave a rating: `(rating, raters, m)`.
    let mut shares: Vec<(f64, f64, f64)> = Vec::new();
    let mut sizes = Vec::new();
    for at in (0..on.len()).filter(|&at| on[at] > 0.0) {
        let mut ratings: Vec<f64> = raters.iter().map(|rater| rater.1[at]).collect();
        ratings.retain(|rating| !rating.is_nan());
        ratings.sort_by(f64::total_cmp);
        let m = ratings.len() as f64;
        let same = ratings.chunk_by(|a, b| a == b);
        shares.extend(same.map(|same| (same[0], same.len() as f64, m)));
        sizes.extend(Some(m).filter(|m| *m > 0.0));
    }
    let mut sorted = sizes.clone();
    sorted.sort_by(f64::total_cmp);
    let (low, high) = (sorted[0], sorted[sorted.len() - 1]);
    let middle = f64::midpoint(sorted[(sorted.len() - 1) / 2], sorted[sorted.len() / 2]);
    let many = if low == high {
        format!("{low}")
    } else {
        format!("between {low} and {high} (median = {middle:.2})")
    };
    session.write_output_line(&format!("\nThere are {many} raters per subject:"));
    shares.sort_by(|a, b| a.0.total_cmp(&b.0));
    let rating = |same: &[(f64, f64, f64)]| {
        let label = row(&[(same[0].0, "%12.0g")]);
        let mut rating = Rating {
            label,
            ..Rating::default()
        };
        same.iter().for_each(|&(_, x, m)| rating.add(x, m));
        rating
    };
    let ratings: Vec<Rating> = shares.chunk_by(|a, b| a.0 == b.0).map(rating).collect();
    if ratings.len() < 2 {
        return fail(102, "all ratings are the same");
    }
    agreement(session, &ratings, &sizes);
    Ok(())
}

fn kap_pair(session: &mut StataSession, args: &Args, raters: &[Column]) -> Done {
    let ((first, a), (second, b)) = (&raters[0], &raters[1]);
    let weights = row_weights(session, args, true, raters)?;
    let rows: Vec<usize> = (0..a.len()).filter(|&at| weights[at] > 0.0).collect();
    if rows.len() < 2 {
        return fail(2001, "insufficient observations");
    }
    if first.name == second.name {
        return fail(110, format!("variable {} already defined", first.name));
    }
    let mut values: Vec<f64> = rows.iter().flat_map(|&at| [a[at], b[at]]).collect();
    values.sort_by(f64::total_cmp);
    values.dedup();
    let absolute = given(args, "absolute").is_some();
    if absolute && values.iter().any(|v| *v < 1.0 || v.fract() != 0.0) {
        return fail(498, "with absolute the ratings must be integers 1, ..., K");
    }
    let scheme = bound(args, "wgt").trim();
    if !matches!(scheme, "" | "w" | "w2") {
        return fail(111, format!("weights {scheme} not found"));
    }
    let (k, tab) = (values.len(), given(args, "tab").is_some());
    if k == 1 {
        return fail(499, "both raters always give the same rating");
    }
    if tab && k > 80 {
        return fail(134, "too many values");
    }
    // How much of an agreement the ratings `i` and `j` are.
    let credit = |i: usize, j: usize| {
        let step = if absolute {
            (values[i] - values[j]).abs() / (values[k - 1] - 1.0)
        } else {
            i.abs_diff(j) as f64 / (k - 1) as f64
        };
        match scheme {
            "" => f64::from(u8::from(i == j)),
            "w" => 1.0 - step,
            _ => 1.0 - step * step,
        }
    };

    let mut cells: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for &at in &rows {
        let place = |value: f64| values.partition_point(|v| *v < value);
        *cells.entry((place(a[at]), place(b[at]))).or_default() += weights[at];
    }
    let total: f64 = cells.values().sum();
    let (mut p, mut q, mut observed) = (vec![0.0; k], vec![0.0; k], 0.0);
    for (&(i, j), count) in &cells {
        p[i] += count / total;
        q[j] += count / total;
        observed += credit(i, j) * count / total;
    }
    let mean = |shares: &[f64], at: usize| -> f64 {
        let terms = shares.iter().enumerate();
        terms.map(|(other, share)| share * credit(at, other)).sum()
    };
    let row_means: Vec<f64> = (0..k).map(|i| mean(&q, i)).collect();
    let column_means: Vec<f64> = (0..k).map(|j| mean(&p, j)).collect();
    let expected: f64 = p.iter().zip(&row_means).map(|(p, mean)| p * mean).sum();
    let mut spread = 0.0;
    for i in (0..k).filter(|&i| p[i] > 0.0) {
        for j in 0..k {
            spread += p[i] * q[j] * (credit(i, j) - (row_means[i] + column_means[j])).powi(2);
        }
    }
    let kappa = (observed - expected) / (1.0 - expected);
    let se = (spread - expected * expected).sqrt() / ((1.0 - expected) * total.sqrt());
    let z = kappa / se;

    if tab {
        let count = |i, j| cells.get(&(i, j)).copied().unwrap_or(0.0);
        let every = (0..k * k).map(|at| (at / k, at % k));
        let every = every.map(|(i, j)| [values[i], values[j], count(i, j)]);
        cross_table(session, [first, second], &every.collect::<Vec<_>>(), "")?;
    } else {
        session.write_output_line("");
    }
    if !scheme.is_empty() {
        session.write_output_line("Ratings weighted by:");
        for i in 0..k {
            let line: Vec<_> = (0..k).map(|j| (credit(i, j), "%9.4f")).collect();
            session.write_output_line(&row(&line));
        }
        session.write_output_line("");
    }
    session.write_output_line("             Expected");
    session.write_output_line("Agreement   agreement     Kappa   Std. err.         Z      Prob>Z");
    session.write_output_line(&"-".repeat(65));
    session.write_output_line(&row(&[
        (100.0 * observed, "%7.2f%"),
        (100.0 * expected, "%11.2f%"),
        (kappa, "%11.4f"),
        (se, "%11.4f"),
        (z, "%11.2f"),
        (norm_cdf(-z), "%12.4f"),
    ]));
    let shares = [("prop_e", expected), ("prop_o", observed), ("N", total)];
    let test = [("se", se), ("z", z), ("kappa", kappa)];
    return_scalars(session, &[test, shares].concat());
    Ok(())
}

/// One of the ratings that several raters give to subjects.
#[derive(Default)]
struct Rating {
    label: String,
    /// How many raters gave it, over all subjects.
    count: f64,
    /// The sum of `x² / m` over the subjects, where `x` of the `m` raters gave it.
    squares: f64,
}

impl Rating {
    fn add(&mut self, x: f64, m: f64) {
        self.count += x;
        self.squares += x * x / m;
    }
}

fn kappa(session: &mut StataSession, rest: &str) -> Done {
    let args = bind_command_line(session, "varlist(min=2) [if/] [in/]", rest)?;
    let counts = columns(session, &args)?;
    let on = row_weights(session, &args, false, &[])?;
    let mut ratings: Vec<Rating> = Vec::new();
    for (count, _) in &counts {
        let label = abbreviated_name(&count.name, 12);
        ratings.push(Rating {
            label,
            ..Rating::default()
        });
    }
    let mut sizes = Vec::new();
    for at in (0..on.len()).filter(|&at| on[at] > 0.0) {
        let good = |x: f64| x >= 0.0 && x.fract() == 0.0;
        if !counts.iter().all(|count| good(count.1[at])) {
            let code = if counts.len() == 2 { 499 } else { 498 };
            return fail(code, "negative, missing or noninteger counts");
        }
        let size: f64 = counts.iter().map(|count| count.1[at]).sum();
        if size > 0.0 {
            sizes.push(size);
            let each = ratings.iter_mut().zip(&counts);
            each.for_each(|(rating, count)| rating.add(count.1[at], size));
        }
    }
    if sizes.is_empty() {
        return fail(2000, "no observations");
    }
    agreement(session, &ratings, &sizes);
    Ok(())
}

/// Kappa of several raters per subject, from the sums of each rating and the raters of each
/// subject.
fn agreement(session: &mut StataSession, ratings: &[Rating], sizes: &[f64]) {
    let (n, raters) = (sizes.len() as f64, sizes.iter().sum::<f64>());
    let m = raters / n;
    let one = |rating: &Rating| {
        let p = rating.count / raters;
        let between = (rating.squares - p * rating.count) / n;
        let within = (rating.count - rating.squares) / (n * (m - 1.0));
        (p, (between - within) / (between + (m - 1.0) * within))
    };
    let each: Vec<(f64, f64)> = ratings.iter().map(one).collect();
    if ratings.len() == 2 {
        let (p, kappa) = each[0];
        let harmonic = n / sizes.iter().map(|size| 1.0 / size).sum::<f64>();
        let pq = p * (1.0 - p);
        let varying = (m - harmonic) * (1.0 - 4.0 * pq) / (m * pq);
        let root = (2.0 * (harmonic - 1.0) + varying).sqrt();
        let z = kappa * (m - 1.0) * (n * harmonic).sqrt() / root;
        session.write_output_line("\nTwo-outcomes, multiple raters:\n");
        session.write_output_line("         Kappa        Z        Prob>Z");
        session.write_output_line(&format!("        {}", "-".repeat(29)));
        let line = [(kappa, "%14.4f"), (z, "%11.2f"), (norm_cdf(-z), "%12.4f")];
        session.write_output_line(&row(&line));
        return_scalars(session, &[("kappa", kappa), ("z", z)]);
        return;
    }
    // Stata tests only when every subject has the same number of raters.
    let constant = sizes.iter().all(|size| *size == sizes[0]);
    let testable = |z: f64| if constant { z } else { f64::NAN };
    let pairs = n * m * (m - 1.0);
    let sum = |term: &dyn Fn(f64, f64) -> f64| -> f64 {
        let term = |&(p, kappa): &(f64, f64)| p * (1.0 - p) * term(p, kappa);
        each.iter().map(term).sum()
    };
    let pq = sum(&|_, _| 1.0);
    let combined = sum(&|_, kappa| kappa) / pq;
    let root = (pq * pq - sum(&|p, _| 1.0 - 2.0 * p)).sqrt();
    let combined_z = testable(combined * pq * (pairs / 2.0).sqrt() / root);
    let line = |label: &str, kappa: f64, z: f64| {
        let cells = [(kappa, "%10.4f"), (z, "%11.2f"), (norm_cdf(-z), "%10.4f")];
        format!("{label:>16} |{}", row(&cells))
    };
    let rule = format!("{}+{}", "-".repeat(17), "-".repeat(31));
    session.write_output_line("\n         Outcome |    Kappa          Z     Prob>Z");
    session.write_output_line(&rule);
    for (rating, (_, kappa)) in ratings.iter().zip(&each) {
        let z = testable(kappa * (pairs / 2.0).sqrt());
        session.write_output_line(&line(&rating.label, *kappa, z));
    }
    session.write_output_line(&rule);
    session.write_output_line(&line("combined", combined, combined_z));
    if !constant {
        let note = "\nNote: Number of ratings per subject vary; cannot calculate test";
        session.write_output_line(&format!("{note}\n      statistics."));
    }
    return_scalars(session, &[("kappa", combined), ("z", combined_z)]);
}

/// The empirical ROC curve of a classifier.
struct Roc {
    /// Value, weight of the rows with outcome 0 and of those with outcome 1, ascending.
    cuts: Vec<[f64; 3]>,
    /// For each cut and outcome the share of the rows with the other outcome on the right side of
    /// it; ties count half.
    places: Vec<[f64; 2]>,
    /// The weight of all rows with outcome 0 and with outcome 1.
    totals: [f64; 2],
    area: f64,
}

/// Stata keeps the points of the curve in single precision.
fn single(value: f64) -> f64 {
    f64::from(value as f32)
}

impl Roc {
    /// The curve of the values `x` for the outcomes `y` in `rows`.
    fn new(x: &[f64], y: &[f64], weights: &[f64], rows: &[usize]) -> Self {
        let mut rows = rows.to_vec();
        rows.sort_by(|&a, &b| x[a].total_cmp(&x[b]));
        let cut = |same: &[usize]| {
            let mut cut = [x[same[0]], 0.0, 0.0];
            for &at in same {
                cut[1 + usize::from(y[at] == 1.0)] += weights[at];
            }
            cut
        };
        let cuts: Vec<[f64; 3]> = rows.chunk_by(|&a, &b| x[a] == x[b]).map(cut).collect();
        let totals = [1, 2].map(|at| cuts.iter().map(|cut| cut[at]).sum::<f64>());
        let mut below = [0.0; 2];
        let places = cuts.iter().map(|[_, zeros, ones]| {
            let place = [
                (totals[1] - below[1] - ones / 2.0) / totals[1],
                (below[0] + zeros / 2.0) / totals[0],
            ];
            below = [below[0] + zeros, below[1] + ones];
            place
        });
        let places = places.collect();
        // An area below 1/2 is 1 minus the area of the curve that starts at the other end.
        let area = match trapezoids(cuts.iter().rev(), totals) {
            area if area < 0.5 => 1.0 - trapezoids(cuts.iter(), totals),
            area => area,
        };
        Self {
            cuts,
            places,
            totals,
            area,
        }
    }

    /// The points `[sensitivity, 1 - specificity]`, or with the specificity itself.
    fn points(&self, specificity: bool) -> Vec<[f64; 2]> {
        let mut seen = [0.0; 2];
        let mut points = vec![[0.0; 2]];
        points.extend(self.cuts.iter().rev().map(|cut| {
            seen = [seen[0] + cut[2], seen[1] + cut[1]];
            [seen[0] / self.totals[1], seen[1] / self.totals[0]]
        }));
        if specificity {
            points
                .iter_mut()
                .for_each(|point| point[1] = 1.0 - point[1]);
        }
        points
    }

    /// The standard error of the area by DeLong, DeLong and Clarke-Pearson, by Hanley and McNeil,
    /// or by Bamber.
    fn se(&self, method: &str) -> f64 {
        let ([n0, n1], area) = (self.totals, self.area);
        let (mut below, mut sums, mut unequal) = ([0.0; 2], [0.0; 2], 0.0);
        for ([_, x0, x1], place) in self.cuts.iter().zip(&self.places) {
            let above = [n0 - below[0] - x0, n1 - below[1] - x1];
            let apart = |at: usize| (below[at] - above[at]).powi(2) - (below[at] + above[at]);
            let third = |far: f64, near: f64| far * far + far * near + near * near / 3.0;
            let terms = match method {
                "Hanley" => [
                    single(x0 * third(above[1], *x1)),
                    single(x1 * third(below[0], *x0)),
                ],
                "Bamber" => [x0 * apart(1), x1 * apart(0)],
                _ => [
                    x0 * (place[0] - area).powi(2),
                    x1 * (place[1] - area).powi(2),
                ],
            };
            sums = [sums[0] + terms[0], sums[1] + terms[1]];
            unequal += x1 * (below[0] + above[0]);
            below = [below[0] + x0, below[1] + x1];
        }
        let (m0, m1, square) = (n0 - 1.0, n1 - 1.0, area * area);
        let variance = match method {
            "Hanley" => {
                let (q1, q2) = (sums[0] / (n0 * n1 * n1), sums[1] / (n1 * n0 * n0));
                (area * (1.0 - area) + m1 * (q1 - square) + m0 * (q2 - square)) / (n1 * n0)
            }
            "Bamber" => {
                let zeros = m1 * (sums[0] / (n1 * m1) / n0);
                let ones = m0 * (sums[1] / (n0 * m0) / n1);
                let centre = 4.0 * (n1 + n0 - 1.0) * (area - 0.5).powi(2);
                (unequal / (n0 * n1) + ones + zeros - centre) / (4.0 * m1 * m0)
            }
            _ => sums[1] / (m1 * n1) + sums[0] / (m0 * n0),
        };
        if variance.is_finite() {
            variance.max(0.0).sqrt()
        } else {
            f64::NAN
        }
    }

    /// Sensitivity and specificity in percent for each cut, and behind the last one.
    fn rates(&self) -> Vec<[f64; 2]> {
        let percent = |share: f64| single(100.0 * single(share));
        let [n0, n1] = self.totals;
        let mut below = [0.0; 2];
        let after = [[0.0; 3]];
        let rates = self.cuts.iter().chain(&after).map(|[_, zeros, ones]| {
            let (sensitivity, others) = if self.area < 0.5 {
                let others = 1.0 - single(below[0] / n0);
                (1.0 - single(below[1] / n1), others)
            } else {
                ((n1 - below[1]) / n1, (n0 - below[0]) / n0)
            };
            below = [below[0] + zeros, below[1] + ones];
            [percent(sensitivity), percent(1.0 - single(others))]
        });
        rates.collect()
    }
}

/// The area under the points that `cuts` add one after the other.
fn trapezoids<'a>(cuts: impl Iterator<Item = &'a [f64; 3]>, totals: [f64; 2]) -> f64 {
    let (mut seen, mut last, mut area) = ([0.0; 2], [0.0; 2], 0.0);
    for [_, zeros, ones] in cuts {
        seen = [seen[0] + zeros, seen[1] + ones];
        let point = [single(seen[0] / totals[0]), single(seen[1] / totals[1])];
        area += (point[0] - last[0]) * (point[1] + last[1]) / 2.0;
        last = point;
    }
    area
}

/// The limits of the normal interval of an area. Without a standard error the upper one is 1.
fn limits(area: f64, se: f64, level: f64) -> [f64; 2] {
    let z = norm_inv(0.5 + level / 200.0);
    let low = area - z * se;
    [if low < 0.0 { 0.0 } else { low }, (area + z * se).min(1.0)]
}

/// The complete rows with a weight, or an error unless their outcomes are 0 or 1.
fn roc_rows(weights: &[f64], columns: &[Column]) -> Result<Vec<usize>, SessionError> {
    let mut rows: Vec<usize> = (0..weights.len()).collect();
    rows.retain(|&at| weights[at] > 0.0 && columns.iter().all(|c| !c.1[at].is_nan()));
    let (outcome, y) = &columns[0];
    if rows.iter().any(|&at| y[at] != 0.0 && y[at] != 1.0) {
        let message = format!("true status variable {} must be 0 or 1", outcome.name);
        return fail(198, message);
    }
    Ok(rows)
}

/// An error unless the outcome `y` varies in `rows`.
fn needs_both_outcomes(y: &[f64], rows: &[usize], code: i32) -> Done {
    if rows.iter().all(|&at| y[at] == y[rows[0]]) {
        return fail(code, "outcome does not vary");
    }
    Ok(())
}

fn roctab(session: &mut StataSession, rest: &str) -> Done {
    let syntax = "varlist(min=2 max=2 numeric) [if/] [in/] [fweight/] [, BINOmial BAMber HANley \
                  Detail TABle SUMmary NOLABel LORenz Graph SPECificity NOGraph Level(cilevel) \
                  noREFline rlopts(string asis) plotopts(string asis) addplot(string asis) *]";
    let args = bind_command_line(session, syntax, rest)?;
    let on = |name: &str| given(&args, name).is_some();
    let drawing = drawing(&args, 1)?;
    if on("lorenz") {
        let mut others = ["binomial", "bamber", "hanley", "refline"].into_iter();
        if let Some(other) = others.find(|name| on(name)) {
            return Err(SessionError::option_not_allowed(other));
        }
    }
    if on("addplot") {
        return Err(SessionError::not_implemented("roctab with addplot()"));
    }
    let weights = row_weights(session, &args, false, &[])?;
    let method = match (on("hanley"), on("bamber")) {
        (true, true) => return fail(198, "bamber and hanley not allowed together"),
        (true, _) => "Hanley",
        (_, true) => "Bamber",
        _ => "",
    };
    let columns = columns(session, &args)?;
    let rows = roc_rows(&weights, &columns)?;
    let [(outcome, y), (classifier, x)] = columns.as_slice() else {
        return fail(103, "too many variables specified");
    };
    needs_both_outcomes(y, &rows, 2000)?;
    let mut roc = Roc::new(x, y, &weights, &rows);
    if on("detail") && roc.cuts.len() == 1 {
        return fail(111, "the classification variable does not vary");
    }
    let n = roc.totals[0] + roc.totals[1];
    let (level, title) = level(&args);
    let se = roc.se(method);
    let mut interval = limits(roc.area, se, level);
    if on("binomial") {
        let line = format!("proportions {n} {}, level({level})", (roc.area * n).round());
        let shows = session.output_enabled();
        session.set_output_enabled(false);
        let done = exec_stats_command(session, "cii", &line);
        session.set_output_enabled(shows);
        done?;
        interval = ["lb", "ub"].map(|name| match session.r_returns().get_scalar(name) {
            Some(StataScalar::Float(value)) => *value,
            _ => f64::NAN,
        });
    }

    let mut classifier = classifier.clone();
    if on("nolabel") {
        // Stata shows the numbers 1, 2, ... of its groups.
        classifier.value_label_name = None;
        let cuts = roc.cuts.iter_mut().enumerate();
        cuts.for_each(|(at, cut)| cut[0] = (at + 1) as f64);
    }
    if on("table") {
        let cells = roc.cuts.iter();
        let cells = cells.flat_map(|&[value, a, b]| [[0.0, value, a], [1.0, value, b]]);
        let options = if on("nolabel") { ", nolabel" } else { "" };
        let cells: Vec<[f64; 3]> = cells.collect();
        cross_table(session, [outcome, &classifier], &cells, options)?;
    }
    let details = on("detail").then(|| detailed_report(session, &roc, &classifier));
    let shows = drawing.is_none() || on("summary");
    if on("lorenz") {
        return lorenz(session, &roc, &outcome.name, shows, drawing);
    }
    let (spelling, kind) = match (method, on("binomial")) {
        ("", false) => ("Std. err.", "Asymptotic normal  "),
        ("", true) => ("Std. err.", "  Binomial exact   "),
        (_, false) => ("std. err.", "Asymptotic normal  "),
        (_, true) => ("std. err.", "  Binomial exact   "),
    };
    if shows || on("detail") || on("table") {
        session.write_output_line(&format!("\n{:22}ROC{method:>12}{:9}{kind}", "", ""));
        session.write_output_line(&format!("           Obs       area     {spelling}{title}"));
        session.write_output_line(&format!("     {}", "-".repeat(60)));
        session.write_output_line(&row(&[
            (n, "%14.0fc"),
            (roc.area, "%11.4f"),
            (se, "%13.4f"),
            (interval[0], "%15.5f"),
            (interval[1], "%12.5f"),
        ]));
    }
    if let Some(drawing) = drawing {
        let falls = on("specificity");
        let title = if falls { "Specificity" } else { ONE_MINUS };
        let note = format!("note(\"Area under ROC curve = {:.4}\")", roc.area);
        let defaults = format!("{} {note} legend(off)", titles("Sensitivity", title));
        drawing.draw(session, &[roc.points(falls)], falls, &defaults)?;
    }
    let shape = [("N", n), ("area", roc.area), ("se", se)];
    let limits = [("lb", interval[0]), ("ub", interval[1]), ("level", level)];
    return_scalars(session, &[shape, limits].concat());
    if let Some((cutpoints, detail)) = details {
        let results = session.r_returns_mut();
        results.set_macro("cutpoints", cutpoints);
        results.set_matrix("detail", detail);
    }
    Ok(())
}

/// The Pietra and Gini indices of `roctab, lorenz`, and its graph. As in Stata a value of the
/// classifier counts only if rows with either outcome have it.
fn lorenz(
    session: &mut StataSession,
    roc: &Roc,
    outcome: &str,
    shows: bool,
    drawing: Option<Drawing>,
) -> Done {
    let mut cuts = roc.cuts.clone();
    cuts.retain(|cut| cut[1] > 0.0 && cut[2] > 0.0);
    cuts.sort_by(|a, b| (a[2] / a[1]).total_cmp(&(b[2] / b[1])));
    let [zeros, ones] = [1, 2].map(|at| cuts.iter().map(|cut| cut[at]).sum::<f64>());
    let mut points = vec![[0.0; 2]];
    let mut seen = [0.0; 2];
    for cut in &cuts {
        seen = [seen[0] + cut[2], seen[1] + cut[1]];
        points.push([single(seen[0] / ones), single(seen[1] / zeros)]);
    }
    let distances = points.iter().skip(1).map(|[y, x]| x - y);
    let pietra = distances.reduce(f64::max).unwrap_or(f64::NAN);
    let twice = points.windows(2);
    let twice = twice.map(|p| (p[1][1] - p[0][1]) * (p[1][0] + p[0][0]));
    let gini = if cuts.is_empty() {
        0.0
    } else {
        1.0 - twice.sum::<f64>()
    };
    if shows {
        session.write_output_line(&format!("\n Lorenz curve \n{}", "-".repeat(27)));
        for (name, value) in [("Pietra index", pietra), ("Gini index  ", gini)] {
            let value = row(&[(value, "%9.4f")]);
            session.write_output_line(&format!("  {name} ={value}"));
        }
    }
    if let Some(drawing) = drawing {
        let [y, x] = [1, 0].map(|value| format!("Cumulative % of {outcome}={value}"));
        let labels = "ylabel(0(.1)1) xlabel(0(.1)1) title(\"Lorenz curve\") legend(off)";
        let defaults = format!("{} {labels}", titles(&y, &x));
        drawing.draw(session, &[points], false, &defaults)?;
    }
    return_scalars(session, &[("pietra", pietra), ("gini", gini)]);
    Ok(())
}

/// Print the table of `roctab, detail`, and give `r(cutpoints)` and `r(detail)`.
fn detailed_report(
    session: &mut StataSession,
    roc: &Roc,
    classifier: &StataVariable,
) -> (String, StataMatrix) {
    let label = |value: f64| {
        let label = lookup_value_label(session.dataset(), classifier, StataNum::from_f64(value));
        let number = || row(&[(value, "%9.0g")]).trim().to_string();
        let whole = Some(value).filter(|value| value.fract() == 0.0);
        let text = || whole.map_or_else(number, format_macro_number);
        label.map_or_else(text, String::from)
    };
    let mut cuts: Vec<_> = roc.cuts.iter().map(|cut| (">=", label(cut[0]))).collect();
    cuts.push((">", label(roc.cuts[roc.cuts.len() - 1][0])));
    let rule = "-".repeat(78);
    session.write_output_line("\nDetailed report of sensitivity and specificity");
    session.write_output_line(&rule);
    session.write_output_line(&format!("{:43}Correctly", ""));
    session.write_output_line(
        "Cutpoint      Sensitivity   Specificity   classified          LR+          LR-",
    );
    session.write_output_line(&rule);
    let [n0, n1] = roc.totals;
    let (mut values, mut texts) = (Vec::new(), Vec::new());
    for (at, ((sign, cut), [sensitivity, specificity])) in cuts.iter().zip(roc.rates()).enumerate()
    {
        let correct = (sensitivity * n1 + specificity * n0) / (n1 + n0);
        let more = sensitivity / (100.0 - specificity);
        let less = (100.0 - sensitivity) / specificity;
        let shares = [
            (sensitivity, "%7.2f%"),
            (specificity, "%13.2f%"),
            (correct, "%12.2f%"),
        ];
        let ratio = |ratio: f64, blanks: usize| {
            if ratio.is_finite() {
                row(&[(ratio, "%13.4f")])
            } else {
                " ".repeat(blanks)
            }
        };
        let ratios = ratio(more, 13) + &ratio(less, 5);
        texts.push(format!("{}:( {sign:<2} {cut} )", at + 1));
        // The table cuts long names, `r(cutpoints)` does not.
        let cut = if cut.chars().count() > 7 {
            &(cut.chars().take(5).collect::<String>() + "..")
        } else {
            cut
        };
        let cut = format!("( {sign:<2} {cut} )");
        session.write_output_line(&format!("{cut:<17}{}{ratios}", row(&shares)));
        let place = (at + 1) as f64;
        values.extend([place, sensitivity, specificity, correct, more, less]);
    }
    session.write_output_line(&format!("{rule}\n"));
    let columns = "cutpoint sensitivity specificity correct lr+ lr-".split(' ');
    let columns: Vec<String> = columns.map(String::from).collect();
    (texts.join(" "), matrix(&columns, values))
}

/// The curves that `roccomp` compares, their names and the covariances of their areas.
type Curves = (Vec<String>, Vec<Roc>, Vec<f64>);

/// The curves of several classifiers for the same rows.
fn correlated_curves(
    columns: &[Column],
    weights: &[f64],
    rows: &[usize],
) -> Result<Curves, SessionError> {
    let (y, classifiers) = (&columns[0].1, &columns[1..]);
    let rocs = classifiers.iter().map(|x| Roc::new(&x.1, y, weights, rows));
    let rocs: Vec<Roc> = rocs.collect();
    if rocs.iter().any(|roc| roc.cuts.len() < 2) {
        return fail(2000, "a classification variable does not vary");
    }
    needs_both_outcomes(y, rows, 198)?;
    let m = rocs.len();
    let mut v = vec![0.0; m * m];
    let mut distances = vec![0.0; m];
    for &at in rows {
        let outcome = usize::from(y[at] == 1.0);
        for (distance, (roc, x)) in distances.iter_mut().zip(rocs.iter().zip(classifiers)) {
            let cut = roc.cuts.partition_point(|cut| cut[0] < x.1[at]);
            *distance = roc.places[cut][outcome] - roc.area;
        }
        let total = rocs[0].totals[outcome];
        let weight = weights[at] / ((total - 1.0) * total);
        for (cells, a) in v.chunks_mut(m).zip(&distances) {
            for (cell, b) in cells.iter_mut().zip(&distances) {
                *cell += weight * a * b;
            }
        }
    }
    let names = classifiers.iter().map(|x| abbreviated_name(&x.0.name, 12));
    Ok((names.collect(), rocs, v))
}

/// The curves of one classifier in the groups of `by`, of which a table needs `least`.
fn curves_by_group(
    columns: &[Column],
    weights: &[f64],
    rows: &mut [usize],
    by: &StataVariable,
    least: usize,
) -> Result<Curves, SessionError> {
    let data = by.data();
    if matches!(data, ColumnData::StrL(_)) {
        return fail(109, "type mismatch");
    }
    rows.sort_by(|&a, &b| data.cmp_rows(a, b));
    let (mut names, mut rocs) = (Vec::new(), Vec::new());
    for rows in rows.chunk_by(|&a, &b| data.cmp_rows(a, b) == Ordering::Equal) {
        names.push(match data.get(rows[0]) {
            Some(StataValue::Numeric(value)) => {
                value.finite().map(format_macro_number).unwrap_or_default()
            }
            value => {
                let bytes = value.as_ref().and_then(StataValue::as_bytes_if_string);
                String::from_utf8_lossy(bytes.unwrap_or_default()).into_owned()
            }
        });
        rocs.push(Roc::new(&columns[1].1, &columns[0].1, weights, rows));
    }
    match rocs.len() {
        0 => return fail(2000, "no observations"),
        few if few < least => return fail(198, "by() has only one group"),
        _ => {}
    }
    if rocs.iter().any(|roc| roc.totals.contains(&0.0)) {
        return fail(2001, "outcome does not vary in one of the groups");
    }
    if rocs.iter().any(|roc| roc.cuts.len() == 1) {
        return fail(111, "the classification variable does not vary in a group");
    }
    let m = rocs.len();
    let mut v = vec![0.0; m * m];
    for (at, roc) in rocs.iter_mut().enumerate() {
        v[at * (m + 1)] = single(roc.se("")).powi(2);
        roc.area = single(roc.area);
    }
    Ok((names, rocs, v))
}

fn roccomp(session: &mut StataSession, rest: &str) -> Done {
    let syntax = "varlist(min=2 numeric) [if/] [in/] [fweight/] [, by(varname) test(string) \
                  SUMmary Graph NOGraph Level(cilevel) SEParate BINormal noREFline \
                  rlopts(string asis) *]";
    let args = bind_command_line(session, syntax, rest)?;
    let on = |name: &str| given(&args, name).is_some();
    let columns = columns(session, &args)?;
    let by = given(&args, "by").and_then(|name| session.dataset().variable(name));
    match (&by, columns.len()) {
        (None, 2) => return fail(198, "option by() required"),
        (Some(_), 3..) => return fail(191, "by() allows one classification variable"),
        _ => {}
    }
    let mut classifiers = columns[1..].iter().enumerate();
    let twice = classifiers.any(|(at, c)| columns[1..=at].iter().any(|b| b.0.name == c.0.name));
    if on("binormal") || (on("separate") && on("graph")) || (on("test") && twice) {
        let what = "roccomp with binormal, separate or test() of a repeated variable";
        return Err(SessionError::not_implemented(what));
    }
    let weights = row_weights(session, &args, false, &[])?;
    let mut rows = roc_rows(&weights, &columns)?;
    let (names, rocs, v) = if let Some(by) = by {
        needs_both_outcomes(&columns[0].1, &rows, 198)?;
        rows.retain(|&at| by.data().get(at).is_some_and(|value| !value.is_missing()));
        let least = if on("graph") && !on("summary") { 1 } else { 2 };
        curves_by_group(&columns, &weights, &mut rows, by, least)?
    } else {
        correlated_curves(&columns, &weights, &rows)?
    };
    let m = rocs.len();
    let drawing = drawing(&args, m)?;
    if v.iter().any(|value| !value.is_finite()) {
        return fail(504, "matrix has missing values");
    }

    let contrasts: Vec<Vec<f64>> = if let Some(name) = given(&args, "test") {
        let Some(matrix) = session.matrix(name.trim()).filter(|c| c.cols == m) else {
            return fail(198, format!("matrix {name} not found or not conformable"));
        };
        let cell = |cell: &MatrixCell| match cell {
            MatrixCell::Finite(value) => Ok(*value),
            MatrixCell::Missing(_) => fail(504, "matrix has missing values"),
        };
        let cells: Result<Vec<f64>, _> = matrix.values.iter().map(cell).collect();
        let cells = cells?;
        cells.chunks(m).map(<[f64]>::to_vec).collect()
    } else {
        let unit = |at: usize, j: usize| f64::from(u8::from(at == j));
        let next = |at: usize| (0..m).map(|j| unit(at, j) - unit(at + 1, j)).collect();
        (0..m - 1).map(next).collect()
    };
    let weigh = |a: &[f64], b: &[f64]| -> f64 { a.iter().zip(b).map(|(a, b)| a * b).sum() };
    let areas: Vec<f64> = rocs.iter().map(|roc| roc.area).collect();
    let tested: Vec<f64> = contrasts.iter().map(|c| weigh(c, &areas)).collect();
    let side = |c: &Vec<f64>| v.chunks(m).map(|line| weigh(line, c)).collect();
    let sides: Vec<Vec<f64>> = contrasts.iter().map(side).collect();
    let mut covered = Vec::new();
    for a in &contrasts {
        covered.extend(sides.iter().map(|b| weigh(a, b)));
    }
    let count = contrasts.len();
    let every: Vec<usize> = (0..count).collect();
    let (chi2, df) = match wald_invsym(&tested, &covered, count, &every) {
        // Stata has no test when a classifier is there twice.
        _ if twice => (f64::NAN, count as f64),
        (_, 0) => (0.0, 0.0),
        (chi2, df) => (chi2, df as f64),
    };
    let p = chi2_tail(df, chi2);

    let shows = drawing.is_none() || on("summary");
    if shows {
        let (level, title) = level(&args);
        let (head, end) = given(&args, "by").map_or(("", ""), |by| (by, "  "));
        session.write_output_line(&format!("\n{:30}ROC{:21}Asymptotic normal{end}", "", ""));
        let line = format!("{head:<16}   Obs       area     Std. err.{title}");
        session.write_output_line(&line);
        let rule = "-".repeat(73);
        session.write_output_line(&rule);
        for (at, (name, roc)) in names.iter().zip(&rocs).enumerate() {
            let se = v[at * (m + 1)].sqrt();
            let [low, high] = limits(roc.area, se, level);
            let mut line = name.clone();
            for (width, value, format) in [
                (14, roc.totals[0] + roc.totals[1], "%8.0f"),
                (25, roc.area, "%8.4f"),
                (38, se, "%8.4f"),
                (53, low, "%8.5f"),
                (65, high, "%8.5f"),
            ] {
                line = format!("{line:<width$}{}", row(&[(value, format)]));
            }
            session.write_output_line(&line);
        }
        session.write_output_line(&rule);
        let areas: Vec<String> = names.iter().map(|name| format!("area({name})")).collect();
        let hypothesis = given(&args, "test").map_or_else(
            || areas.join(" = "),
            |name| format!("Comparison as defined by contrast matrix: {name}"),
        );
        session.write_output_line(&format!("H0: {hypothesis}"));
        let (chi2, p) = (row(&[(chi2, "%8.2f")]), row(&[(p, "%8.4f")]));
        let line = format!("    chi2({df}) = {chi2}       Prob>chi2 = {p}");
        session.write_output_line(&line);
    }
    if let Some(drawing) = drawing {
        let mut order = String::new();
        for (at, (name, roc)) in names.iter().zip(&rocs).enumerate() {
            let name = if on("by") {
                name
            } else {
                &columns[at + 1].0.name
            };
            let area = legend_area(roc.area);
            order += &format!(" {} `\"{name} ROC area: {area}\"'", at + 1);
        }
        order += &format!(" {} \"Reference\"", m + 1);
        let curves: Vec<_> = rocs.iter().map(|roc| roc.points(false)).collect();
        let defaults = titles("Sensitivity", ONE_MINUS);
        let defaults = format!("{defaults} legend(order({order}))");
        drawing.draw(session, &curves, false, &defaults)?;
    }
    session.r_returns_mut().clear();
    if shows {
        let scalars = [("N_g", m as f64), ("chi2", chi2), ("df", df), ("p", p)];
        return_scalars(session, &scalars);
        let columns: Vec<String> = (1..=m).map(|j| format!("c{j}")).collect();
        session.r_returns_mut().set_matrix("V", matrix(&columns, v));
    }
    Ok(())
}

/// The area in a legend. Stata puts a zero in front of the rounded area, also in front of 1.
fn legend_area(area: f64) -> String {
    "0".to_string() + row(&[((area * 1e4).round() / 1e4, "%9.0g")]).trim()
}

const ONE_MINUS: &str = "1 - specificity";

fn titles(y: &str, x: &str) -> String {
    format!("ytitle(\"{y}\") xtitle(\"{x}\")")
}

/// How `graph` draws the curves.
struct Drawing {
    /// The options of each curve.
    curves: Vec<String>,
    /// The options of the diagonal, `None` with `norefline`.
    diagonal: Option<String>,
    graph: String,
}

/// The graph that the options of a command ask for, or an error for options that only a graph
/// has.
fn drawing(args: &Args, curves: usize) -> Result<Option<Drawing>, SessionError> {
    let extra = split_option_tokens(bound(args, "options"));
    if given(args, "graph").is_none() {
        let mut others = ["refline", "rlopts", "plotopts", "addplot", "separate"].into_iter();
        let other = others.find(|option| given(args, option).is_some());
        let first = extra.first().map(|option| option.name.as_str()).or(other);
        return first.map_or(Ok(None), |name| Err(SessionError::option_not_allowed(name)));
    }
    if given(args, "nograph").is_some() {
        return fail(198, "graph and nograph not allowed together");
    }
    let diagonal = Some(bound(args, "rlopts").to_string());
    let mut drawing = Drawing {
        curves: vec![bound(args, "plotopts").to_string(); curves],
        diagonal: diagonal.filter(|_| given(args, "refline").is_none()),
        graph: String::new(),
    };
    for option in extra {
        // `plot#opts()` and `line#opts()` are the options of one of several curves.
        let one = option.name.strip_suffix("opts");
        let one = one.and_then(|n| n.strip_prefix("plot").or(n.strip_prefix("line")));
        let one = one.and_then(|n| n.parse::<usize>().ok()?.checked_sub(1));
        let one = one.and_then(|n| drawing.curves.get_mut(n));
        match one.filter(|_| curves > 1) {
            Some(options) => *options += &format!(" {}", option.arg.unwrap_or_default()),
            None if curves == 1 && is_lroc_curve_option(&option.name, option.arg.as_deref()) => {
                drawing.curves[0] += &format!(" {}", option.raw);
            }
            None if is_lroc_global_graph_option(&option.name, option.arg.is_some()) => {
                drawing.graph += &format!(" {}", option.raw);
            }
            None => return Err(SessionError::option_not_allowed(&option.name)),
        }
    }
    Ok(Some(drawing))
}

impl Drawing {
    /// Draw the points `[y, x]` of each curve and a diagonal, which `falls` or rises, with the
    /// graph options `defaults` before those of the command.
    fn draw(
        self,
        session: &mut StataSession,
        curves: &[Vec<[f64; 2]>],
        falls: bool,
        defaults: &str,
    ) -> Done {
        let longest = curves.iter().map(Vec::len).max();
        let rows = longest.unwrap_or(0).max(2);
        let mut data = StataDataset::new();
        data.set_obs(rows)?;
        let mut plots = String::new();
        for (at, (points, options)) in curves.iter().zip(self.curves).enumerate() {
            for (axis, side) in [("y", 0), ("x", 1)] {
                let shares = points.iter().map(|point| point[side]);
                let shares = shares.chain(std::iter::repeat(f64::NAN)).take(rows);
                data.add_variable(new_variable(&format!("__{axis}{at}"), shares))?;
            }
            plots += &format!("(connected __y{at} __x{at}, {options}) ");
        }
        if let Some(options) = &self.diagonal {
            for (name, first) in [("__up", 0.0), ("__down", 1.0)] {
                let ends = [first, 1.0 - first].into_iter();
                let ends = ends.chain(std::iter::repeat(f64::NAN)).take(rows);
                data.add_variable(new_variable(name, ends))?;
            }
            let other = if falls { "__down" } else { "__up" };
            plots += &format!("(line {other} __up, {options}) ");
        }
        let line = format!("{plots}, {defaults}{}", self.graph);
        on_dataset(session, data, |session| exec_twoway(session, &line))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn legends_show_areas_without_rounding_noise() {
        for n in 1..10_000 {
            let area = format!("0.{n:04}");
            let shown = super::legend_area(f64::from(n) / 1e4);
            assert_eq!(shown, area.trim_end_matches('0'));
        }
        assert_eq!([1.0, 0.90625].map(super::legend_area), ["01", "0.9063"]);
    }
}
