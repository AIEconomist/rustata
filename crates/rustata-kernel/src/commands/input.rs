//! `input [varlist] [, automatic label]`: rows of data that stand in a do-file.
//!
//! Black-box verified against StataNow/SE 19.5 with 220 small do-files and every kind of word.

use std::collections::HashMap;

use crate::byte_text::text_to_bytes;
use crate::commands::vars_egen::{fix_label_formats, label_key};
use crate::commands::{is_valid_stata_varname, parse_options, quoted_len, split_options};
use crate::dataset::{
    ColumnData, StataNum, StataStorageType, StataValue, StataVariable, StrLValue,
};
use crate::runtime::control_flow::next_row_of_do_file;
use crate::runtime::expr_ext::stata_number;
use crate::session::{SessionError, StataMissing, StataSession};

/// One variable of the rows.
struct Field {
    name: String,
    kind: StataStorageType,
    label: Option<String>,
    values: Vec<StataValue>,
}

/// Read the rows that follow in the do-file.
///
/// Without a `varlist` they are added to the data, up to a line that begins with `end`. New
/// variables beside others get a value for each observation: reading ends with the last one, without
/// an `end`, or at an earlier `end`, which leaves the others missing. Words that a row lacks are
/// empty texts. A blank row, or one with a word that is no number where one is needed, does not
/// count. When the file ends first, the rows up to there stay.
pub fn exec_input(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (varlist, options) = split_options(rest);
    let (use_labels, automatic) = read_options(options)?;
    let mut fields = new_fields(session, varlist)?;
    let new = !fields.is_empty();
    if !new {
        fields.extend(session.dataset().variables().iter().map(added_to));
    }
    if fields.is_empty() {
        return Err(SessionError::runtime(104, "nothing to input"));
    }

    let before = session.dataset().n_obs();
    let beside = before > 0 || !session.dataset().variables().is_empty();
    let wanted = (new && beside).then_some(before);
    let mut labels = Labels {
        use_labels: use_labels || automatic,
        automatic,
        known: HashMap::new(),
    };
    let result = read_rows(session, &mut labels, &mut fields, wanted);
    let rows = fields[0].values.len();
    // Without a row there is nothing to define.
    if new && !beside && rows == 0 {
        return result;
    }
    if wanted.is_none() {
        session.dataset_mut().set_obs(before + rows)?;
    }
    let first = if new { 0 } else { before };
    for field in fields {
        let old = session.dataset().variable(&field.name);
        let mut column = match old {
            Some(old) => old.data().clone(),
            None => ColumnData::with_capacity_for_concat(field.kind, before + rows, 0),
        };
        if old.is_none() {
            column.extend_missing(session.dataset().n_obs());
        }
        for (row, value) in field.values.into_iter().enumerate() {
            column.set_value(first + row, value)?;
        }
        let data = session.dataset_mut();
        if new {
            data.add_variable(StataVariable::new(field.name.clone(), column))?;
            data.set_variable_value_label(&field.name, field.label.clone())?;
        } else {
            data.replace_variable_data(&field.name, column)?;
        }
        if let Some(label) = field.label.filter(|_| automatic) {
            fix_label_formats(data, &label, Some(&field.name));
        }
    }
    result
}

/// Read rows into `fields` up to their end, or up to as many as are `wanted`.
fn read_rows(
    session: &mut StataSession,
    labels: &mut Labels,
    fields: &mut [Field],
    wanted: Option<usize>,
) -> Result<(), SessionError> {
    let mut rows = 0;
    while wanted.is_none_or(|wanted| rows < wanted) {
        let Some(row) = next_row_of_do_file()? else {
            let message = "unexpected end of file: the rows of `input` need an `end`";
            return Err(SessionError::runtime(612, message));
        };
        let words = words_of(&row);
        if are_the_end(&words) {
            break;
        }
        if words.is_empty() {
            continue;
        }
        match read_row(session, labels, fields, &words) {
            Ok(()) => rows += 1,
            Err(message) => {
                session.write_output_text(&format!("{message}\n"));
                for field in &mut *fields {
                    field.values.truncate(rows);
                }
            }
        }
    }
    Ok(())
}

/// The options `label` and `automatic`. Each may be there once, also as `nolabel` or `noautomatic`.
fn read_options(options: &str) -> Result<(bool, bool), SessionError> {
    let (mut label, mut automatic) = (None, None);
    for option in parse_options(options)? {
        let given = option.raw_name.as_str();
        let positive = given.strip_prefix("no");
        let name = positive.unwrap_or(given);
        let slot = match name.chars().next() {
            Some('l') if "label".starts_with(name) => &mut label,
            Some('a') if "automatic".starts_with(name) => &mut automatic,
            _ => return Err(SessionError::option_not_allowed(given)),
        };
        if option.arg.is_some() || slot.replace(positive.is_none()).is_some() {
            return Err(SessionError::option_not_allowed(given));
        }
    }
    Ok((label == Some(true), automatic == Some(true)))
}

/// The words of `row` as the values of `fields`, or what is wrong with the first one that is none.
fn read_row(
    session: &mut StataSession,
    labels: &mut Labels,
    fields: &mut [Field],
    words: &[Word],
) -> Result<(), String> {
    for (i, field) in fields.iter_mut().enumerate() {
        let word = words.get(i).unwrap_or(&Word::NONE);
        let value = if field.kind == StataStorageType::StrL {
            StataValue::StrL(StrLValue::of_bytes(&text_to_bytes(word.text)))
        } else if field.kind.is_string() {
            StataValue::StrBytes(text_to_bytes(word.text).into_owned())
        } else {
            let number = (!word.quoted).then(|| stata_number(word.text.as_bytes()));
            let label = field.label.as_deref();
            let number = number
                .flatten()
                .or_else(|| labels.number_of(session, label?, word.text));
            StataValue::Numeric(
                number.ok_or_else(|| format!("'{}' cannot be read as a number", word.text))?,
            )
        };
        field.values.push(value);
    }
    Ok(())
}

/// The numbers behind the texts of value labels.
struct Labels {
    use_labels: bool,
    automatic: bool,
    /// For each label the least number of each text, and the largest number.
    known: HashMap<String, (HashMap<Vec<u8>, i32>, i32)>,
}

impl Labels {
    /// The number that `label` gives `text` without the blanks at its end. With `automatic` a new
    /// text gets the number behind the largest one, also when its row turns out to be bad.
    fn number_of(
        &mut self,
        session: &mut StataSession,
        label: &str,
        text: &str,
    ) -> Option<StataNum> {
        if !self.use_labels {
            return None;
        }
        let (numbers, largest) = self.known.entry(label.to_string()).or_insert_with(|| {
            let data = session.dataset();
            let missing = label_key(StataNum::Missing(StataMissing::A)).unwrap_or(i32::MAX);
            let codes = data.value_labels().get(label).into_iter().flatten();
            let (mut numbers, mut largest) = (HashMap::new(), 0);
            for (&code, _) in codes.filter(|(code, _)| **code < missing) {
                let text = data.value_label_entry_bytes(label, code);
                numbers
                    .entry(text.unwrap_or_default().to_vec())
                    .or_insert(code);
                largest = largest.max(code);
            }
            (numbers, largest)
        });
        let text = text_to_bytes(text.trim_end_matches([' ', '\t'])).into_owned();
        if !numbers.contains_key(&text) && self.automatic {
            *largest += 1;
            let data = session.dataset_mut();
            data.edit_value_label(label, vec![(*largest, text.clone())]);
            numbers.insert(text.clone(), *largest);
        }
        let number = numbers.get(&text)?;
        Some(StataNum::from_f64(f64::from(*number)))
    }
}

fn added_to(variable: &StataVariable) -> Field {
    Field {
        name: variable.name.clone(),
        kind: variable.storage_type(),
        label: variable.value_label_name.clone(),
        values: Vec::new(),
    }
}

/// The variables that `varlist` names: `x`, `byte x`, `str9(a b)`, `x1-x4`, each with `:label`.
fn new_fields(session: &StataSession, varlist: &str) -> Result<Vec<Field>, SessionError> {
    let mut fields: Vec<Field> = Vec::new();
    let mut kind = None;
    let mut group = None;
    let mut rest = varlist.trim_start();
    while let Some(next) = rest.chars().next() {
        if next == '(' {
            // Only behind a storage type, and not in another one.
            let Some(kind) = kind.take().filter(|_| group.is_none()) else {
                return Err(SessionError::syntax("( invalid name"));
            };
            group = Some(kind);
            rest = rest[1..].trim_start();
            continue;
        }
        if next == ')' {
            if group.take().is_none() {
                return Err(SessionError::runtime(101, ") not allowed"));
            }
            rest = rest[1..].trim_start();
            continue;
        }
        let word = take_name(&mut rest);
        if let Some(found) = StataStorageType::parse(word) {
            if group.is_some() {
                return Err(SessionError::runtime(101, format!("{word} not allowed")));
            }
            // The last one of several counts.
            kind = Some(found);
            continue;
        }
        let names = if rest.starts_with('-') {
            rest = rest[1..].trim_start();
            names_from_to(word, take_name(&mut rest))?
        } else {
            vec![word.to_string()]
        };
        let mut label = None;
        if let Some(behind) = rest.strip_prefix(':') {
            rest = behind.trim_start();
            label = Some(take_name(&mut rest).to_string());
        }
        let kind = group.or(kind.take());
        let kind = kind.unwrap_or_else(|| session.default_numeric_type());
        for name in names {
            if matches!(name.as_str(), "if" | "in" | "using" | "_all" | "_skip") {
                return Err(SessionError::runtime(101, format!("{name} not allowed")));
            }
            if !is_valid_stata_varname(&name) || name == "_se" {
                let wrong = if name.is_empty() { rest } else { &name };
                return Err(SessionError::syntax(format!("{wrong} invalid name")));
            }
            if kind.is_string() && label.is_some() {
                return Err(SessionError::runtime(181, "may not label strings"));
            }
            let exists = session.dataset().variable(&name).is_some();
            if exists || fields.iter().any(|field| field.name == name) {
                let message = format!("variable {name} already defined");
                return Err(SessionError::runtime(110, message));
            }
            fields.push(Field {
                name,
                kind,
                label: label.clone().filter(|label| !label.is_empty()),
                values: Vec::new(),
            });
        }
    }
    match group {
        Some(_) => Err(SessionError::syntax("( never closed")),
        None => Ok(fields),
    }
}

/// The name at the start of `rest`, which moves behind it and the blanks that follow.
fn take_name<'a>(rest: &mut &'a str) -> &'a str {
    let belongs = |c: char| c.is_ascii_alphanumeric() || c == '_' || !c.is_ascii();
    let end = rest.find(|c| !belongs(c)).unwrap_or(rest.len());
    let (name, behind) = rest.split_at(end);
    *rest = behind.trim_start();
    name
}

/// `x1-x4`: the first name as it is, the others without leading zeros (`x08-x10` is `x08 x9 x10`).
fn names_from_to(first: &str, last: &str) -> Result<Vec<String>, SessionError> {
    let parts = |name: &str| {
        let stub = name.trim_end_matches(|c: char| c.is_ascii_digit());
        let number: Option<u32> = name[stub.len()..].parse().ok();
        number.map(|number| (stub.to_string(), number))
    };
    match (parts(first), parts(last)) {
        (Some((stub, from)), Some((same, to))) if stub == same && from < to => {
            if to - from >= 120_000 {
                return Err(SessionError::runtime(103, "too many variables"));
            }
            let others = (from + 1..=to).map(|number| format!("{stub}{number}"));
            Ok(std::iter::once(first.to_string()).chain(others).collect())
        }
        _ => {
            let message = format!("{first}-{last} invalid name");
            Err(SessionError::syntax(message))
        }
    }
}

struct Word<'a> {
    text: &'a str,
    quoted: bool,
}

impl Word<'_> {
    const NONE: Word<'static> = Word {
        text: "",
        quoted: true,
    };
}

/// The words of a row.
///
/// Letters, digits, `_`, `.`, `+`, `-` and everything beyond ASCII go together. Any other character
/// is a word of its own (`10:30` has three), but `==`, `~=`, `!=`, `<=` and `>=` stay whole. A
/// quoted text ends at its quote, whatever comes next, or with the row when it is never closed.
fn words_of(row: &str) -> Vec<Word<'_>> {
    let mut words = Vec::new();
    let mut rest = row.trim();
    while let Some(first) = rest.chars().next() {
        let quote = ["`\"", "\""].iter().find(|quote| rest.starts_with(**quote));
        let (text, end) = if let Some(quote) = quote {
            match quoted_len(rest) {
                Some(end) => (&rest[quote.len()..end - quote.len()], end),
                None => (&rest[quote.len()..], rest.len()),
            }
        } else {
            let belongs = |c: char| {
                c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '+' | '-') || !c.is_ascii()
            };
            let pairs = ["==", "~=", "!=", "<=", ">="];
            let end = if belongs(first) {
                rest.find(|c| !belongs(c)).unwrap_or(rest.len())
            } else if pairs.iter().any(|pair| rest.starts_with(pair)) {
                2
            } else {
                1
            };
            (&rest[..end], end)
        };
        words.push(Word {
            text,
            quoted: quote.is_some(),
        });
        rest = rest[end..].trim_start();
    }
    words
}

/// Whether a row ends the data: its first word is `end`, whatever follows.
fn are_the_end(words: &[Word]) -> bool {
    let first = words.first();
    first.is_some_and(|word| word.text == "end" && !word.quoted)
}

/// Whether `row` is the line behind the rows of `input`.
pub(crate) fn ends_rows(row: &str) -> bool {
    are_the_end(&words_of(row))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(row: &str) -> Vec<&str> {
        words_of(row).iter().map(|word| word.text).collect()
    }

    #[test]
    fn rows_are_split_as_stata_does() {
        assert_eq!(words("a-b 1.5e-3 .a x_1"), ["a-b", "1.5e-3", ".a", "x_1"]);
        assert_eq!(
            words("10:30 a,b 50%"),
            ["10", ":", "30", "a", ",", "b", "50", "%"]
        );
        assert_eq!(
            words("a<=b a<>b a//b"),
            ["a", "<=", "b", "a", "<", ">", "b", "a", "/", "/", "b"]
        );
        assert_eq!(
            words("\"a b\"c `\"x \"y\" z\"' é1"),
            ["a b", "c", "x \"y\" z", "é1"]
        );
        assert_eq!(words("  "), Vec::<&str>::new());
        let open = words_of("x \"y 1");
        assert!(open.len() == 2 && open[1].text == "y 1" && open[1].quoted);
        for (row, ends) in [
            ("end", true),
            (" end;", true),
            ("end x", true),
            ("end//x", true),
            ("\"end\"", false),
            ("end1", false),
            ("x end", false),
        ] {
            assert_eq!(ends_rows(row), ends, "{row}");
        }
    }

    #[test]
    fn long_texts_are_no_binary_data() {
        let mut session = StataSession::new(std::env::temp_dir());
        let rows = "input strL s\n\"hello\"\nend\n";
        crate::runtime::execute_source(&mut session, "rows.do", rows, None).unwrap();
        let text = session.dataset().variable("s").unwrap().data().clone();
        assert_eq!(
            text,
            ColumnData::StrL(vec![StrLValue::Text("hello".to_string())])
        );
    }

    /// Black-box Stata 19.5: what is left when the file ends before the rows do.
    #[test]
    fn rows_before_the_end_of_the_file_stay() {
        let label = "label define L 1 \"one\"\n";
        let two = "set obs 2\ngenerate q = 1\n";
        for (before, lines, rc, rows, columns, last) in [
            ("", "input x\n1\n2\n", 612, 2, 1, "2"),
            ("", "capture input x\n1\nword\n2", 0, 2, 1, "2"),
            ("", "input x\n", 612, 0, 0, ""),
            ("", "input x y\n1 2\n3\n", 612, 1, 2, "2"),
            ("", "input x\n1\nend\ninput\n3\n", 612, 2, 1, "3"),
            (label, "input x:L, automatic\none\nnew\n", 612, 2, 1, "2"),
            (two, "input x\n5\n", 612, 2, 2, "."),
            (two, "input x\n5\n6", 0, 2, 2, "6"),
            ("generate q = 1\n", "input x\nscalar s = 1", 0, 0, 2, ""),
        ] {
            let mut session = StataSession::new(std::env::temp_dir());
            let text = format!("{before}{lines}");
            let done = crate::runtime::execute_source(&mut session, "rows.do", &text, None);
            assert_eq!(done.map_or_else(|err| err.rc(), |_| 0), rc, "{text}");
            let data = session.dataset();
            assert_eq!(
                (data.n_obs(), data.variables().len()),
                (rows, columns),
                "{text}"
            );
            let shown = data.variables().last().filter(|_| rows > 0);
            let shown = shown.and_then(|x| x.data().get_num(rows - 1));
            let shown = shown.map_or(String::new(), |x| match x {
                StataNum::Finite(x) => x.to_string(),
                StataNum::Missing(_) => ".".to_string(),
            });
            assert_eq!(shown, last, "{text}");
        }
    }

    #[test]
    fn ranges_of_names_drop_leading_zeros() {
        assert_eq!(names_from_to("x08", "x10").unwrap(), ["x08", "x9", "x10"]);
        for (first, last) in [
            ("x3", "x1"),
            ("x1", "x1"),
            ("x1", "y3"),
            ("a", "c"),
            ("x1", "3"),
            ("x1", ""),
        ] {
            assert_eq!(
                names_from_to(first, last).unwrap_err().rc(),
                198,
                "{first}-{last}"
            );
        }
    }
}
