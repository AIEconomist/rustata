//! `tabdisp`: a table of the values of up to five variables, by one to three variables.
//!
//! The rules are black-box StataNow/SE 19.5. The command computes nothing: a cell shows the first
//! of its observations in the order of the data.

use std::cmp::Ordering;
use std::collections::HashMap;

use super::resolve_varlist_repeats;
use super::vars_egen::label_key;
use crate::byte_text::display_text;
use crate::dataset::{StataNum, StataValue, StataVariable};
use crate::runtime::ado_loader::{base_mark_selection, bind_command_line};
use crate::runtime::ado_support::bound;
use crate::runtime::expr_ext::format_display;
use crate::session::{SessionError, StataMissing, StataSession};

const SYNTAX: &str = "varlist(min=1 max=3) [if] [in] [, Cellvar(string) by(string) \
    Format(string) CENter Left CONcise Missing Totals dotz CELLWidth(integer -1) \
    CSEPwidth(integer -1) SCSEPwidth(integer -1) STUBWidth(integer -1)]";

/// The widest column, cut longer texts and headings.
const WIDEST: usize = 20;

/// The categories of a variable that makes the rows, columns or panels of a table.
struct Axis {
    title: String,
    /// The category of each observation of the table.
    category: Vec<usize>,
    texts: Vec<String>,
    /// The last category is the one that `totals` calls `Total`.
    has_total: bool,
}

/// Where `value` stands among the categories: behind the values come `.a` to `.z` and then `.`,
/// which `dotz` puts before them. An empty string is a missing value too.
fn category_class(value: &StataValue, dotz: bool) -> u8 {
    match value {
        StataValue::Numeric(StataNum::Finite(_)) => 0,
        StataValue::Numeric(StataNum::Missing(tag)) if *tag != StataMissing::Dot => 2,
        StataValue::Numeric(_) => 3 - 2 * u8::from(dotz),
        text if text.as_bytes_if_string().unwrap_or_default().is_empty() => 3 - 2 * u8::from(dotz),
        _ => 0,
    }
}

pub(super) fn title(variable: &StataVariable) -> String {
    let label = variable.label.as_ref().filter(|label| !label.is_empty());
    display_text(label.unwrap_or(&variable.name)).into_owned()
}

/// The value label of `value`, or the value in the format `format`.
fn value_text(
    session: &StataSession,
    variable: &StataVariable,
    value: &StataValue,
    format: &str,
) -> String {
    let StataValue::Numeric(number) = value else {
        let bytes = value.as_bytes_if_string().unwrap_or_default();
        return String::from_utf8_lossy(bytes).into_owned();
    };
    let formatted = || format_display(*number, format).unwrap_or_default();
    match value_label(session, variable, *number) {
        Some(label) => display_text(label).into_owned(),
        None => formatted().trim().to_string(),
    }
}

fn value_label<'a>(
    session: &'a StataSession,
    variable: &StataVariable,
    number: StataNum,
) -> Option<&'a String> {
    let labels = session.dataset().value_labels();
    let labels = labels.get(variable.value_label_name.as_ref()?)?;
    labels.get(&label_key(number)?)
}

/// `text`, the value `number` in `format`, in the at most nine characters of a column heading.
fn short_number(number: StataNum, format: &str, text: String) -> String {
    let shorter = match format {
        time if time.contains('t') && text.len() > 9 => time.get(..3).unwrap_or(time),
        time if is_time(time) => return text,
        general if general.contains('g') && text.len() > 8 => "%9.0g",
        fixed if !fixed.contains('g') && text.replace(',', "").len() > 9 => "%9.2e",
        fixed if !fixed.contains('g') && text.len() > 9 => return text.replace(',', ""),
        _ => return text,
    };
    format_display(number, shorter).map_or(text, |text| text.trim().to_string())
}

/// Whether `format` is for dates, which the option `format()` leaves alone.
fn is_time(format: &str) -> bool {
    format.contains(['t', 'd'])
}

impl Axis {
    fn new(
        session: &StataSession,
        variable: &StataVariable,
        rows: &[usize],
        (is_column, dotz, totals): (bool, bool, bool),
    ) -> Self {
        let value = |i: usize| {
            let value = variable.data().get(rows[i]);
            value.unwrap_or(StataValue::Numeric(StataNum::Missing(StataMissing::Dot)))
        };
        let values: Vec<StataValue> = (0..rows.len()).map(value).collect();
        let compare = |a: usize, b: usize| {
            let class = |i: usize| category_class(&values[i], dotz);
            let same_class = || values[a].cmp_stata(&values[b]).unwrap_or(Ordering::Equal);
            class(a).cmp(&class(b)).then_with(same_class)
        };
        let mut order: Vec<usize> = (0..rows.len()).collect();
        order.sort_by(|a, b| compare(*a, *b));
        let mut category = vec![0; rows.len()];
        let mut texts: Vec<String> = Vec::new();
        for (k, &i) in order.iter().enumerate() {
            if k == 0 || compare(order[k - 1], i) != Ordering::Equal {
                let mut text = match &values[i] {
                    value if value.is_numeric() || category_class(value, dotz) == 0 => {
                        value_text(session, variable, value, &variable.display_format)
                    }
                    _ => ".".to_string(),
                };
                if let StataValue::Numeric(number @ StataNum::Finite(_)) = values[i]
                    && is_column
                    && value_label(session, variable, number).is_none()
                {
                    text = short_number(number, &variable.display_format, text);
                }
                texts.push(text);
            }
            category[i] = texts.len() - 1;
        }
        let last = order.last().map(|&i| &values[i]);
        let has_total = totals
            && last.is_some_and(|value| match value {
                StataValue::Numeric(StataNum::Missing(StataMissing::Z)) => dotz,
                value => category_class(value, dotz) == 3,
            });
        if has_total && let Some(text) = texts.last_mut() {
            *text = "Total".to_string();
        }
        Self {
            title: title(variable),
            category,
            texts,
            has_total,
        }
    }
}

fn length(text: &str) -> usize {
    text.chars().count()
}

fn cut(text: &str, width: usize) -> String {
    text.chars().take(width).collect()
}

pub(super) fn centered(text: &str, width: usize) -> String {
    let spare = width.saturating_sub(length(text));
    let (left, right) = (spare.div_ceil(2), spare / 2);
    format!("{}{text}{}", " ".repeat(left), " ".repeat(right))
}

/// `text` in lines of `width` characters; only longer words are divided.
pub(super) fn wrapped(text: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in text.split_whitespace() {
        let mut word: Vec<char> = word.chars().collect();
        let last = &lines[lines.len() - 1];
        if !last.is_empty() && length(last) + 1 + word.len() > width {
            lines.push(String::new());
        }
        while word.len() > width {
            let rest = word.split_off(width);
            let last = lines.len() - 1;
            lines[last] = word.iter().collect();
            lines.push(String::new());
            word = rest;
        }
        let last = lines.len() - 1;
        if !lines[last].is_empty() {
            lines[last].push(' ');
        }
        lines[last].extend(word);
    }
    lines
}

/// `tabdisp rowvar [colvar [supercolvar]] [if] [in], cellvar(varlist) [by(varlist) ...]`.
pub fn exec_tabdisp(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    for line in table_lines(session, rest)? {
        session.write_output_line(&line);
    }
    Ok(())
}

fn table_lines(session: &StataSession, rest: &str) -> Result<Vec<String>, SessionError> {
    let args = bind_command_line(session, SYNTAX, rest)?;
    let given = |name: &str| !bound(&args, name).is_empty();
    let invalid = |message: String| SessionError::runtime(198, message);
    let width_option = |name: &str, least: usize, most: usize| {
        let text = bound(&args, name).trim();
        match text.parse::<usize>() {
            _ if text == "-1" => Ok(None),
            Ok(width) if (least..=most).contains(&width) => Ok(Some(width)),
            _ => Err(invalid(format!(
                "{name} must be between {least} and {most}"
            ))),
        }
    };
    let cell_width = width_option("cellwidth", 4, WIDEST)?;
    let separator = width_option("csepwidth", 1, 10)?;
    let super_separator = width_option("scsepwidth", 1, 10)?;
    let stub_width = width_option("stubwidth", 4, 40)?;
    let format = bound(&args, "format").trim();
    if format.split_whitespace().count() > 1 {
        return Err(invalid(format!("format({format}) invalid")));
    }
    if !format.is_empty() && format_display(StataNum::Finite(0.0), format).is_none() {
        return Err(SessionError::runtime(
            120,
            format!("invalid %format {format}"),
        ));
    }

    let dataset = session.dataset();
    let variables = |option: &str, most: usize| {
        let names = match bound(&args, option).trim() {
            "" => Vec::new(),
            text => resolve_varlist_repeats(dataset, text)
                .map_err(|error| invalid(format!("{option}(): {error}")))?,
        };
        if names.len() > most {
            return Err(invalid(format!("{option}(): too many variables specified")));
        }
        let found = names.iter().filter_map(|name| dataset.variable(name));
        Ok::<Vec<&StataVariable>, SessionError>(found.collect())
    };
    let shown = variables("cellvar", 5)?;
    if shown.is_empty() {
        return Err(SessionError::runtime(100, "option cellvar() required"));
    }
    let panels = variables("by", 4)?;
    let mut rows: Vec<usize> = Vec::new();
    let (if_text, in_text) = (bound(&args, "if"), bound(&args, "in"));
    let selection = base_mark_selection(session, if_text, in_text, "", "", false, false)?;
    selection.for_each_row(|row| rows.push(row));
    if rows.is_empty() {
        return Err(SessionError::runtime(2000, "no observations"));
    }

    // Panels, rows, supercolumns and columns.
    let axis = |variable: &StataVariable, is_column: bool| {
        let options = (is_column, given("dotz"), given("totals"));
        Axis::new(session, variable, &rows, options)
    };
    let by: Vec<Axis> = panels.iter().map(|panel| axis(panel, false)).collect();
    let names = bound(&args, "varlist").split_whitespace().enumerate();
    let mut main = names.filter_map(|(i, name)| Some(axis(dataset.variable(name)?, i > 0)));
    let Some(row_axis) = main.next() else {
        return Err(SessionError::runtime(100, "varlist required"));
    };
    let (columns, groups): (Option<Axis>, Option<Axis>) = (main.next(), main.next());
    let size = |axis: &Axis| axis.texts.len();
    let (n_rows, n_columns) = (size(&row_axis), columns.as_ref().map_or(1, size));
    let n_groups = groups.as_ref().map_or(1, size);
    let mut axes = by.iter().chain([&row_axis]).chain(&columns).chain(&groups);
    let n_cells = axes.try_fold(1usize, |n, axis| n.checked_mul(size(axis)));
    // Stata draws 3,000 rows.
    if n_rows > 3_000 || n_cells.is_none_or(|n| n > 2_000_000) {
        return Err(SessionError::runtime(134, "too many values"));
    }
    let n_panels: usize = by.iter().map(size).product();
    let category = |axis: &Option<Axis>, i: usize| axis.as_ref().map_or(0, |axis| axis.category[i]);
    let mut cells: HashMap<[usize; 4], usize> = HashMap::new();
    for (i, &row) in rows.iter().enumerate() {
        let panel = (by.iter()).fold(0, |n, axis| n * size(axis) + axis.category[i]);
        let place = [
            panel,
            row_axis.category[i],
            category(&groups, i),
            category(&columns, i),
        ];
        cells.entry(place).or_insert(row);
    }

    // The text of a cell, none if there is no value.
    let cell_text = |variable: &StataVariable, row: usize| {
        let value = variable.data().get(row)?;
        let own = Some(&*variable.display_format).filter(|own| format.is_empty() || is_time(own));
        let format = own.unwrap_or(format);
        let text = value_text(session, variable, &value, format);
        let is_missing = category_class(&value, false) > 0;
        Some(text).filter(|_| !is_missing || given("missing") && value.is_numeric())
    };
    let has_value = |row: usize| {
        let mut values = shown.iter().filter_map(|variable| variable.data().get(row));
        values.any(|value| category_class(&value, false) == 0)
    };
    let headings: Vec<String> = shown.iter().map(|variable| title(variable)).collect();
    // The width of the longest text counts all observations, not only those in the table.
    let longest = |of_numbers: bool| {
        let texts = shown.iter().flat_map(|variable| {
            let is_wanted = move |row: &&usize| {
                let number = variable.data().get_num(**row);
                let label = number.and_then(|number| value_label(session, variable, number));
                !of_numbers || number.is_some() && label.is_none()
            };
            let texts = rows.iter().filter(is_wanted);
            texts.filter_map(move |&row| cell_text(variable, row))
        });
        texts.map(|text| length(&text)).max().unwrap_or(0)
    };
    let widest = || {
        let above = columns.as_ref().map_or(&headings, |axis| &axis.texts);
        let above = above.iter().map(|text| length(text)).max().unwrap_or(0);
        let least = if columns.is_some() { 4 } else { 10 };
        longest(false).max(above).clamp(least, WIDEST)
    };
    let width = cell_width.unwrap_or_else(widest);
    let stub_texts = by.iter().chain([&row_axis]).flat_map(|axis| &axis.texts);
    let stub_text = stub_texts.map(|text| length(text)).max().unwrap_or(0);
    let stub = stub_width.unwrap_or(stub_text.max(9));
    let separator = match separator {
        None if super_separator.is_some() && groups.is_some() => 1,
        given => given.unwrap_or(2),
    };
    let super_separator = " ".repeat(super_separator.unwrap_or(4));
    let line = |groups: Vec<Vec<String>>| {
        let groups = groups
            .iter()
            .map(|cells| cells.join(&" ".repeat(separator)));
        format!(" {}", groups.collect::<Vec<_>>().join(&super_separator))
    };
    let right = |text: &str| format!("{:>width$}", cut(text, width));
    let heading = |text: &str| match given("center") {
        true => centered(&cut(text, width), width),
        false => right(text),
    };

    // The heading: the titles of the columns and of the stub, both at its bottom.
    let mut above: Vec<String> = Vec::new();
    let last = if let Some(columns) = &columns {
        let texts: Vec<String> = columns.texts.iter().map(|text| heading(text)).collect();
        let last = line(vec![texts; n_groups]);
        let data_width = length(&last);
        let mut titles = columns.title.clone();
        if let Some(groups) = &groups {
            titles = format!("{} and {titles}", groups.title);
        }
        let titles = wrapped(&titles, data_width);
        above.extend(titles.iter().map(|title| centered(title, data_width)));
        if let Some(groups) = &groups {
            let group_width = n_columns * width + (n_columns - 1) * separator;
            let titles = groups.texts.iter().map(|text| {
                let text = cut(text, group_width.saturating_sub(4).max(1));
                let spare = group_width.saturating_sub(length(&text) + 2);
                let (left, right) = ("-".repeat(spare.div_ceil(2)), "-".repeat(spare / 2));
                vec![format!("{left} {text} {right}")]
            });
            above.push(line(titles.collect()));
        }
        last
    } else {
        let titles = headings.iter().zip(&shown).map(|(title, variable)| {
            let fits = length(title) <= width;
            heading(if fits { title } else { &variable.name })
        });
        line(vec![titles.collect()])
    };
    let data_width = length(&last);
    above.push(last);
    let titles: Vec<&str> = by.iter().map(|axis| axis.title.as_str()).collect();
    let joint = if by.is_empty() { "" } else { " and " };
    let title = format!("{}{joint}{}", titles.join(", "), row_axis.title);
    let mut beside = wrapped(&title, stub);
    if beside.len() == 1 {
        beside[0] = format!("{:>stub$}", beside[0]);
    }
    let height = above.len().max(beside.len());
    let border = "-".repeat(stub + 2 + data_width);
    let rule = format!("{}+{}", "-".repeat(stub + 1), "-".repeat(data_width));
    let mut lines = vec![String::new(), border.clone()];
    for i in 0..height {
        let at = |lines: &[String]| {
            let skipped = height - lines.len();
            (i.checked_sub(skipped)).map_or_else(String::new, |i| lines[i].clone())
        };
        lines.push(format!("{:<stub$} |{}", at(&beside), at(&above)));
    }
    if by.is_empty() {
        lines.push(rule.clone());
    }

    // `center` keeps the numbers of a table below each other.
    let block = match given("center") {
        true => longest(true).min(width),
        false => 0,
    };
    let cell = |variable: &StataVariable, row: Option<&usize>| {
        let Some(&row) = row else {
            let is_shown = given("missing") && variable.data().get_num(0).is_some();
            return right(if is_shown { "." } else { "" });
        };
        let text = cell_text(variable, row).unwrap_or_default();
        let number = variable.data().get_num(row);
        let text = match number.filter(|n| value_label(session, variable, *n).is_none()) {
            Some(number) if length(&text) > width && !is_time(&variable.display_format) => {
                format_display(number, &format!("%{width}.0g")).unwrap_or(text)
            }
            Some(_) => format!("{text:>block$}"),
            None => cut(&text, width),
        };
        match given("center") {
            true => centered(&text, width),
            false => format!("{text:>width$}"),
        }
    };
    let blank = format!("{:stub$} | ", "");
    for panel in 0..n_panels {
        if !by.is_empty() {
            lines.push(rule.clone());
            let mut below = n_panels;
            for axis in &by {
                below /= size(axis);
                let text = &axis.texts[panel / below % size(axis)];
                lines.push(format!("{:<stub$} |", cut(text, stub)));
            }
        }
        let mut is_first = true;
        for row in 0..n_rows {
            let at = |group: usize, column: usize| cells.get(&[panel, row, group, column]);
            let mut found = (0..n_groups).flat_map(|g| (0..n_columns).map(move |c| (g, c)));
            if given("concise") && !found.any(|(g, c)| at(g, c).is_some_and(|&row| has_value(row)))
            {
                continue;
            }
            let is_total = row_axis.has_total && row + 1 == n_rows;
            let is_stacked = columns.is_some() && shown.len() > 1;
            if !is_first && (is_total || is_stacked) {
                lines.push(blank.clone());
            }
            is_first = false;
            let mut name = cut(&row_axis.texts[row], stub);
            if given("left") && name.parse::<f64>().is_err() {
                name = format!("{name:<stub$}");
            }
            for k in 0..if columns.is_some() { shown.len() } else { 1 } {
                let cells = |group: usize| match &columns {
                    Some(_) => (0..n_columns)
                        .map(|column| cell(shown[k], at(group, column)))
                        .collect(),
                    None => shown.iter().map(|shown| cell(shown, at(0, 0))).collect(),
                };
                let groups = (0..n_groups).map(cells).collect();
                lines.push(format!("{name:>stub$} |{}", line(groups)));
                name.clear();
            }
        }
    }
    lines.push(border);
    Ok(lines)
}
