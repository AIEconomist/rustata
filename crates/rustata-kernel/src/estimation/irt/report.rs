//! The estimates as discrimination `a` and difficulty `b`, for the logit `a (theta - b)`.
//!
//! From [IRT] irt hybrid, Methods and formulas: `b = -c / a` for the intercept `c`, with standard
//! errors by the delta method.

use statrs::distribution::{ContinuousCDF, Normal};

use crate::commands::result_tables::show;
use crate::estimation::heavy_math::norm_cdf;
use crate::session::{
    MatrixCell, SessionError, StataMatrix, StataMissing, StataScalar, StataSession,
};

use super::model::{ItemColumns, TRAIT};
use super::{Fitted, TITLE};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum What {
    Discrimination,
    Difficulty,
    Mean,
    Variance,
}

/// A line of the table: a function of numbers in `e(b)`.
struct Line {
    what: What,
    /// Empty for the discrimination, which the items share.
    equation: String,
    label: String,
    value: f64,
    /// Columns of `e(b)` with the derivatives.
    gradient: Vec<(usize, f64)>,
}

/// The lines of the table for `group`.
fn lines(fitted: &Fitted, group: usize) -> Vec<Line> {
    let Fitted {
        model, layout, b, ..
    } = fitted;
    let line = |what, equation: &str, label: &str, value, gradient| Line {
        what,
        equation: equation.to_string(),
        label: label.to_string(),
        value,
        gradient,
    };
    let mut all = Vec::new();
    for (item, ItemColumns { slope, intercept }) in model.items.iter().zip(&layout.items[group]) {
        let (a, c) = (b[*slope], b[*intercept]);
        if all.is_empty() {
            let gradient = vec![(*slope, 1.0)];
            all.push(line(What::Discrimination, "", "Discrim", a, gradient));
        }
        let gradient = vec![(*slope, c / (a * a)), (*intercept, -1.0 / a)];
        all.push(line(What::Difficulty, item, "Diff", -c / a, gradient));
    }
    if let (Some(mean), var) = layout.latents[group] {
        for (what, name, at) in [(What::Mean, "mean", mean), (What::Variance, "var", var)] {
            let label = format!("{name}({TRAIT})");
            all.push(line(what, "/", &label, b[at], vec![(at, 1.0)]));
        }
    }
    all
}

impl Line {
    fn name(&self) -> (String, String) {
        (self.equation.clone(), self.label.clone())
    }

    /// The name in the results of several groups, with the `term` of the group.
    fn name_in_group(&self, term: &str) -> (String, String) {
        let label = match self.what {
            What::Mean | What::Variance => format!("{}#{term}", self.label),
            _ => format!("{term}#c.{}", self.label),
        };
        (self.equation.clone(), label)
    }
}

/// A difficulty is not defined where the discrimination is 0.
fn finite(value: f64) -> MatrixCell {
    if value.is_finite() {
        MatrixCell::Finite(value)
    } else {
        MatrixCell::Missing(StataMissing::Dot)
    }
}

/// The product of two gradients with `e(V)` between them.
fn covariance(fitted: &Fitted, one: &Line, other: &Line) -> f64 {
    let (v, k) = (&fitted.v, fitted.b.len());
    let cell = |(row, x): &(usize, f64), (col, y): &(usize, f64)| x * y * v[row * k + col];
    let rows = one.gradient.iter();
    rows.flat_map(|row| other.gradient.iter().map(move |col| cell(row, col)))
        .sum()
}

/// `r(table)`. Black-box Stata 19.5: a variance has `.b` for z and p, and its limits are those of its
/// logarithm. With groups the names do not have the group.
fn table(fitted: &Fitted, lines: &[Line], level: f64) -> StataMatrix {
    let n = lines.len();
    let critical = Normal::standard().inverse_cdf(0.5 + level / 200.0);
    let mut cells = vec![MatrixCell::Missing(StataMissing::Dot); 9 * n];
    for (col, line) in lines.iter().enumerate() {
        let mut put = |row: usize, value: f64| cells[row * n + col] = finite(value);
        let b = line.value;
        let se = covariance(fitted, line, line).sqrt();
        put(0, b);
        put(7, critical);
        put(8, 0.0);
        if se > 0.0 && se.is_finite() {
            put(1, se);
            let half = critical * se;
            if line.what == What::Variance {
                put(4, b * (-half / b).exp());
                put(5, b * (half / b).exp());
            } else {
                let z = b / se;
                put(2, z);
                put(3, 2.0 * norm_cdf(-z.abs()));
                put(4, b - half);
                put(5, b + half);
            }
        }
        if line.what == What::Variance {
            for row in [2, 3] {
                cells[row * n + col] = MatrixCell::Missing(StataMissing::B);
            }
        }
    }
    let rows = ["b", "se", "z", "pvalue", "ll", "ul", "df", "crit", "eform"];
    StataMatrix::new(
        9,
        n,
        rows.map(|row| (String::new(), row.to_string())).to_vec(),
        lines.iter().map(Line::name).collect(),
        cells,
    )
}

fn show_header(session: &mut StataSession, fitted: &Fitted) {
    session.write_output_line("");
    let count = show(fitted.n, "%12.0fc");
    let count = format!("Number of obs = {}", count.trim());
    session.write_output_line(&format!("{TITLE}{count:>50}"));
    let ll = show(fitted.ll, "%10.0g");
    session.write_output_line(&format!("Log likelihood = {}", ll.trim()));
}

fn show_lines(session: &mut StataSession, lines: &[Line], table: &StataMatrix, level: f64) {
    let n = lines.len();
    let cell = |row: usize, col: usize, format: &str| match table.values[row * n + col] {
        MatrixCell::Finite(value) => show(value, format),
        MatrixCell::Missing(_) if row == 0 => format!("{:>9}", "."),
        MatrixCell::Missing(_) => " ".repeat(show(0.0, format).len()),
    };
    session.write_output_line(&"-".repeat(78));
    let limits = format!("[{}% conf. interval]", show(level, "%9.0g").trim());
    session.write_output_line(&format!(
        "             | Coefficient  Std. err.      z    P>|z|{limits:>25}"
    ));
    for (col, line) in lines.iter().enumerate() {
        session.write_output_line(&format!("{}+{}", "-".repeat(13), "-".repeat(64)));
        if line.what == What::Difficulty {
            let item = crate::commands::inspect::abbreviated_name(&line.equation, 12);
            session.write_output_line(&format!("{item:<12} |"));
        }
        let b = cell(0, col, "%9.0g");
        // Black-box Stata 19.5: the names of the trait end at the line.
        let label = match line.what {
            What::Mean | What::Variance => format!("{:>13}", line.label),
            _ => format!("{:>12} ", line.label),
        };
        let text = match (table.values[n + col], line.what) {
            (MatrixCell::Missing(_), What::Variance) => format!("{label}|  {b}  (constrained)"),
            (MatrixCell::Missing(_), _) => format!("{label}|  {b}  (omitted)"),
            (MatrixCell::Finite(_), _) => format!(
                "{label}|  {b}  {} {}   {}    {}   {}",
                cell(1, col, "%9.0g"),
                cell(2, col, "%8.2f"),
                cell(3, col, "%5.3f"),
                cell(4, col, "%9.0g"),
                cell(5, col, "%9.0g"),
            ),
        };
        session.write_output_line(text.trim_end());
    }
    session.write_output_line(&"-".repeat(78));
}

/// How to show the estimates.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Display {
    pub level: Option<f64>,
    pub no_header: bool,
    pub no_table: bool,
}

/// Shows the estimates and leaves `r()`. Black-box Stata 19.5: with groups there are results only
/// after `estat report`, where `r(table)` has the last group.
pub(super) fn report(
    session: &mut StataSession,
    fitted: &Fitted,
    display: Display,
    is_estat: bool,
) -> Result<(), SessionError> {
    let level = display
        .level
        .unwrap_or_else(|| crate::runtime::ado_spine::confidence_level(session));
    session.r_returns_mut().clear();
    if !display.no_header {
        show_header(session, fitted);
    }
    if display.no_table {
        return Ok(());
    }
    let groups = fitted.model.groups.as_ref();
    let (mut all, mut names, mut last) = (Vec::new(), Vec::new(), None);
    for group in 0..fitted.model.group_count() {
        let lines = lines(fitted, group);
        let table = table(fitted, &lines, level);
        if let Some(groups) = groups {
            session.write_output_line("");
            let label = fitted.group_label(session, groups, group);
            session.write_output_line(&format!("Group: {label}"));
            session.write_output_line("");
        }
        show_lines(session, &lines, &table, level);
        let term = groups.map(|groups| groups.term(group));
        names.extend(lines.iter().map(|line| match &term {
            None => line.name(),
            Some(term) => line.name_in_group(term),
        }));
        all.extend(lines);
        last = Some(table);
    }
    if groups.is_none() || is_estat {
        let n = all.len();
        let b = all.iter().map(|line| finite(line.value));
        let first = vec![(String::new(), "r1".to_string())];
        let b = StataMatrix::new(1, n, first, names.clone(), b.collect());
        // Black-box Stata 19.5: with groups `r(V)` has 0 between the groups, though these share their
        // items, and for the mean and the variance it has covariances with the numbers in `e(b)`, those
        // of the intercept and the discrimination in each other's place. So there is none here.
        let v = groups.is_none().then(|| {
            let pairs = all
                .iter()
                .flat_map(|one| all.iter().map(move |other| (one, other)));
            let v = pairs.map(|(one, other)| finite(covariance(fitted, one, other)));
            StataMatrix::new(n, n, names.clone(), names, v.collect())
        });
        let r = session.r_returns_mut();
        r.set_matrix("b", b);
        if let Some(v) = v {
            r.set_matrix("V", v);
        }
        if let Some(table) = last {
            r.set_matrix("table", table);
        }
        r.set_scalar("level", StataScalar::from_f64(level));
    }
    session.set_last_rc(0);
    Ok(())
}
