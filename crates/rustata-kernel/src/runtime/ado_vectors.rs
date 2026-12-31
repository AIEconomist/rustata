//! `_mkvec`: the vector of starting values behind the option `from()` of maximum likelihood
//! commands.

use super::ado_support::bound;
use super::expr_ext::stata_number;
use crate::dataset::StataNum;
use crate::estimation::postest::{canon_coef_name, exec_matrix};
use crate::session::{MatrixCell, SessionError, StataMatrix, StataSession};

/// A value with the `(equation, name)` it is for.
type Entry = ((String, String), MatrixCell);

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
    let (values, options) = crate::commands::split_options(from);
    let values = values.trim().trim_matches('"').to_string();
    if values.is_empty() && !options.trim().is_empty() {
        return Err(SessionError::runtime(101, "from() without values"));
    }
    session.s_returns_mut().clear();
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
    let k = names.split_whitespace().count();
    let stripes = vec![(String::new(), "c1".to_string()); k];
    session.set_matrix(NAME, row_vector(stripes, vec![MatrixCell::Finite(0.0); k]));
    let named = exec_matrix(session, &format!("colnames {NAME} = {names}"));
    let vector = matrix_named(session, NAME);
    exec_matrix(session, &format!("drop {NAME}"))?;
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
    let is_column = vector.cols == 1 && vector.rows > 1;
    let stripes = [&vector.col_stripes, &vector.row_stripes][usize::from(is_column)];
    // The marks of base and omitted levels do not count, and a name without an equation is one of
    // the first equation.
    let first = stripes
        .first()
        .map(|(eq, _)| eq.clone())
        .unwrap_or_default();
    let plain = |(eq, name): &(String, String)| {
        let eq = if eq.is_empty() { &first } else { eq };
        (eq.clone(), canon_coef_name(name))
    };
    let places: Vec<_> = stripes.iter().map(plain).collect();
    let mut filled = vec![false; places.len()];
    for (stripe, value) in entries {
        let wanted = plain(&stripe);
        let Some(at) = places.iter().position(|place| *place == wanted) else {
            if skip {
                continue;
            }
            let ((eq, name), colon) = (&stripe, if stripe.0.is_empty() { "" } else { ":" });
            let message = format!("initial vector: extra parameter {eq}{colon}{name} found");
            return Err(SessionError::runtime(111, message));
        };
        if std::mem::replace(&mut filled[at], true) {
            let message = format!("initial vector: {} is given twice", stripe.1);
            return Err(SessionError::runtime(507, message));
        }
        vector.values[at] = value;
    }
    let k_fill = filled.iter().filter(|&&is_filled| is_filled).count();
    Ok((vector, k_fill))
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
            let stripes = stripes
                .into_iter()
                .nth(usize::from(is_column))
                .unwrap_or_default();
            entries.extend(stripes.into_iter().zip(matrix.values));
        }
    }
    Ok(entries)
}
