//! `_mkvec`: the vector of starting values behind the option `from()` of maximum likelihood
//! commands.

use super::ado_support::bound;
use super::expr_ext::stata_number;
use crate::commands::varabbrev_enabled;
use crate::dataset::StataNum;
use crate::estimation::postest::{canon_coef_name, exec_matrix};
use crate::session::{MatrixCell, SessionError, StataMatrix, StataSession};

/// A value with the `(equation, name)` it is for.
type Entry = ((String, String), MatrixCell);
/// The equation and name of a column, and its [`marks`].
type Column<'a> = (&'a str, String, Option<[bool; 2]>);

/// `_mkvec name [, from(spec [, copy skip]) update colnames(names) first error(text)]`, where `spec`
/// lists matrices and `name=#`, or numbers with `copy`. The rules are those of black-box Stata 19.5.
pub(super) fn exec_mkvec(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    if rest.trim_start().starts_with(',') {
        return Err(SessionError::syntax("a name is required"));
    }
    let spec = "name(name=target) [, from(string) UPDATE COLnames(string) first error(string)]";
    let line = super::ado_loader::bind_command_line(session, spec, rest)?;
    let target = bound(&line, "target").to_string();
    let (from, names) = (bound(&line, "from"), bound(&line, "colnames").trim());
    let is_update = !bound(&line, "update").is_empty();
    if is_update && !names.is_empty() || !is_update && names.is_empty() && from.trim().is_empty() {
        return Err(SessionError::syntax(
            "one of update and colnames() required",
        ));
    }
    let start = match (is_update, names.is_empty()) {
        (true, _) => Some(matrix_named(session, &target)?),
        (false, true) => None,
        (false, false) => Some(zeros(session, names)?),
    };
    session.s_returns_mut().clear();
    if start.as_ref().is_some_and(|vector| vector.rows != 1) {
        return Err(SessionError::runtime(503, "a row vector is required"));
    }
    let (values, options) = crate::commands::split_options(from);
    let values = values.trim().trim_matches('"').to_string();
    if values.is_empty() && !options.trim().is_empty() {
        return Err(SessionError::runtime(101, "from() without values"));
    }
    let filled = fill(session, start, &values, options);
    if filled.is_err() {
        session.s_returns_mut().set_macro("from", values);
        let text = bound(&line, "error");
        if !text.is_empty() {
            session.write_output_line(text);
        }
    }
    let (vector, k_fill) = filled?;
    let s = session.s_returns_mut();
    s.set_macro("k", vector.cols.to_string());
    s.set_macro("k_fill", k_fill.to_string());
    session.set_matrix(target, vector);
    Ok(())
}

fn matrix_named(session: &StataSession, name: &str) -> Result<StataMatrix, SessionError> {
    let within = |space: &str| name.strip_prefix(space)?.strip_suffix(')');
    let found = match (within("e("), within("r(")) {
        (Some(name), _) => session.e_returns().get_matrix(name),
        (_, Some(name)) => session.r_returns().get_matrix(name),
        _ => session.matrix(name),
    };
    let found = found.cloned();
    found.ok_or_else(|| SessionError::runtime(111, format!("matrix {name} not found")))
}

fn row_vector(stripes: Vec<(String, String)>, values: Vec<MatrixCell>) -> StataMatrix {
    let row = vec![(String::new(), "r1".to_string())];
    StataMatrix::new(1, values.len(), row, stripes, values)
}

/// A vector of zeros whose columns are named as `matrix colnames` names them.
fn zeros(session: &mut StataSession, names: &str) -> Result<StataMatrix, SessionError> {
    const NAME: &str = "__mkvec";
    let own = session.matrix(NAME).cloned();
    let k = names.split_whitespace().count();
    let stripes = vec![(String::new(), "c1".to_string()); k];
    session.set_matrix(NAME, row_vector(stripes, vec![MatrixCell::Finite(0.0); k]));
    let named = exec_matrix(session, &format!("colnames {NAME} = {names}"));
    let vector = matrix_named(session, NAME);
    exec_matrix(session, &format!("drop {NAME}"))?;
    own.into_iter()
        .for_each(|own| session.set_matrix(NAME, own));
    named.and(vector)
}

/// `start` with the values put in, and their number. Without `start`, the values are the vector.
fn fill(
    session: &mut StataSession,
    start: Option<StataMatrix>,
    values: &str,
    options: &str,
) -> Result<(StataMatrix, usize), SessionError> {
    let (mut copy, mut skip) = (false, false);
    for option in options.split_whitespace() {
        match option {
            "copy" => copy = true,
            "skip" => skip = true,
            other => return Err(SessionError::option_not_allowed(other)),
        }
        session.s_returns_mut().set_macro(option, option);
    }
    let entries = entries(session, values, copy)?;
    let Some(mut vector) = start else {
        let k = entries.len();
        let (stripes, cells) = entries.into_iter().unzip();
        return Ok((row_vector(stripes, cells), k));
    };
    if copy {
        if entries.len() != vector.values.len() {
            let message = "initial vector: copy option requires as many values as parameters";
            return Err(SessionError::runtime(503, message));
        }
        let k = entries.len();
        vector.values = entries.into_iter().map(|(_, value)| value).collect();
        return Ok((vector, k));
    }
    let columns = vector.col_stripes.iter();
    let columns: Vec<_> = columns
        .map(|(eq, name)| (eq.as_str(), canon_coef_name(name), marks(name)))
        .collect();
    let mut filled = vec![false; columns.len()];
    for (stripe, value) in entries {
        match find_column(&columns, &stripe) {
            None if skip => {}
            None => {
                let ((eq, name), colon) = (&stripe, if stripe.0.is_empty() { "" } else { ":" });
                let message = format!("initial vector: extra parameter {eq}{colon}{name} found");
                return Err(SessionError::runtime(111, message));
            }
            // A second value of an omitted parameter is ignored.
            Some(at) if filled[at] && marks(&stripe.1).is_some() => {}
            Some(at) if filled[at] => {
                let message = format!("initial vector: {} is given twice", stripe.1);
                return Err(SessionError::runtime(507, message));
            }
            Some(at) => (filled[at], vector.values[at]) = (true, value),
        }
    }
    let k_fill = filled.iter().filter(|&&is_filled| is_filled).count();
    Ok((vector, k_fill))
}

/// Whether the marks `o` and `b` (not `bn`) are in a name in which every part has one of them.
fn marks(name: &str) -> Option<[bool; 2]> {
    let mut found = [false; 2];
    for part in name.split('#') {
        let (mark, _) = part.split_once('.')?;
        let is_base = mark.contains('b') && !mark.contains("bn");
        (mark.contains('o') || is_base).then_some(())?;
        found = [found[0] || mark.contains('o'), found[1] || is_base];
    }
    Some(found)
}

/// The column for `(equation, name)`. An omitted parameter looks among the omitted columns first.
/// Without an equation the first column of that name counts, and `/name` can be the constant of the
/// equation `name`. A short name or equation counts where only one column fits.
fn find_column(columns: &[Column], (eq, name): &(String, String)) -> Option<usize> {
    let eq = if eq == "_" { "" } else { eq.as_str() };
    let omitted = marks(name).filter(|marks| marks[0]);
    let name = canon_coef_name(name);
    let is_short_for = |short: &str, full: &str| {
        let part = |part| str::rsplit_once(part, '.').unwrap_or(("", part));
        let (mut short, mut full) = (short.split('#').map(part), full.split('#').map(part));
        short.all(|(op, name)| {
            let own = full.next();
            own.is_some_and(|(own_op, own)| own_op == op && own.starts_with(name))
        }) && full.next().is_none()
    };
    let find = |eq: &str, name: &str, is_omitted: bool, is_short: bool| {
        let fits = |(own_eq, own, marks): &Column| {
            (eq.is_empty() || *own_eq == eq || is_short && eq != "/" && own_eq.starts_with(eq))
                && (own == name || is_short && is_short_for(name, own))
                && (!is_omitted
                    || marks.is_some_and(|own| own[1] || omitted == Some([true, false])))
        };
        let mut fits = (0..columns.len()).filter(|&at| fits(&columns[at]));
        let first = fits.next();
        first.filter(|_| !is_short || fits.next().is_none())
    };
    let ways = [(true, false), (true, true), (false, false), (false, true)].into_iter();
    ways.filter(|way| (!way.0 || omitted.is_some()) && (!way.1 || varabbrev_enabled()))
        .find_map(|(is_omitted, is_short)| {
            let constant = || find(&name, "_cons", is_omitted, is_short).filter(|_| eq == "/");
            find(eq, &name, is_omitted, is_short).or_else(constant)
        })
}

/// The values that `from()` lists.
fn entries(session: &StataSession, values: &str, copy: bool) -> Result<Vec<Entry>, SessionError> {
    let number = |text: &str| match stata_number(text.as_bytes()) {
        Some(StataNum::Finite(x)) => Some(MatrixCell::Finite(x)),
        _ => None,
    };
    let spaced = values.replace('=', " = ");
    let words: Vec<&str> = spaced.split_whitespace().collect();
    let mut entries = Vec::new();
    let mut at = 0;
    while let Some(&word) = words.get(at) {
        at += 1;
        if words.get(at) == Some(&"=") {
            if copy {
                return Err(SessionError::syntax("copy takes values without names"));
            }
            let text = words.get(at + 1).copied().unwrap_or_default();
            let value = number(text).ok_or_else(|| {
                SessionError::runtime(7, format!("'{text}' found where number expected"))
            })?;
            let stripe = match (word.split_once(':'), word.strip_prefix('/')) {
                (Some((eq, name)), _) => (eq.to_string(), name.to_string()),
                (None, Some(name)) => ("/".to_string(), name.to_string()),
                (None, None) => (String::new(), word.to_string()),
            };
            entries.push((stripe, value));
            at += 2;
        } else if let Some(value) = number(word) {
            if !copy {
                let message = "initial vector: numbers without names require the copy option";
                return Err(SessionError::syntax(message));
            }
            entries.push(((String::new(), "c1".to_string()), value));
        } else if copy && matches!(word.as_bytes()[0], b'0'..=b'9' | b'.' | b'-' | b'+') {
            return Err(SessionError::syntax(format!("'{word}' is no number")));
        } else {
            let matrix = matrix_named(session, word)?;
            if matrix.rows > 1 && matrix.cols > 1 {
                let message = format!("initial vector: {word} is not a vector");
                return Err(SessionError::runtime(503, message));
            }
            let is_column = matrix.rows > 1;
            let stripes = [matrix.col_stripes, matrix.row_stripes];
            let stripes = stripes.into_iter().nth(usize::from(is_column));
            entries.extend(stripes.into_iter().flatten().zip(matrix.values));
        }
    }
    Ok(entries)
}
