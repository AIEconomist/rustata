//! Names and numbers in the columns of printed tables, measured black-box in StataNow/SE 19.5.
//!
//! A piece of a name that ends in `:`, `#`, `.` or `)` stands one column further right than the
//! numbers below it.

use crate::commands::ParsedOption;
use crate::commands::inspect::{abbreviated_name, screen_width};
use crate::runtime::macros::unquote_stata_literal;
use crate::session::SessionError;

/// The words of a list such as `title2= nohalf4`: a name, its shortest abbreviation, and whether it
/// takes an argument.
fn words_of(list: &'static str) -> impl Iterator<Item = (&'static str, usize, bool)> {
    list.split_whitespace().map(|word| {
        let name = word.trim_end_matches(|c: char| c == '=' || c.is_ascii_digit());
        let digits = word[name.len()..].trim_end_matches('=');
        (name, digits.parse().unwrap_or(1), word.ends_with('='))
    })
}

/// The first of `choices` that `word` stands for, `r(198)` without one. A list such as
/// `title2 star4` holds each name with the length of its shortest abbreviation.
pub(super) fn choice(word: &str, choices: &'static str) -> Result<&'static str, SessionError> {
    words_of(choices)
        .find(|(name, min, _)| name.starts_with(word) && word.len() >= *min)
        .map(|(name, ..)| name)
        .ok_or_else(|| SessionError::option_not_allowed(word))
}

/// The options of a command with their arguments.
pub(super) struct Options(Vec<(&'static str, Option<String>)>);

impl Options {
    /// Reads `given`; `r(198)` for an option that is not in `known`, that has or lacks an argument,
    /// or that is given twice. `b` and `b()` are two options.
    pub(super) fn read(given: &[ParsedOption], known: &'static str) -> Result<Self, SessionError> {
        let mut found: Vec<(&'static str, Option<String>)> = Vec::new();
        for opt in given {
            let (word, takes) = (opt.raw_name.as_str(), opt.arg.is_some());
            let spec = words_of(known).find(|(name, min, argument)| {
                name.starts_with(word) && word.len() >= *min && *argument == takes
            });
            let is_new = |name| {
                let mut same = found.iter().filter(|(other, _)| *other == name);
                same.all(|(_, arg)| arg.is_some() != takes)
            };
            match spec {
                Some((name, ..)) if is_new(name) => found.push((name, opt.arg.clone())),
                _ => {
                    let shown = format!("{word}{}", if takes { "()" } else { "" });
                    return Err(SessionError::option_not_allowed(&shown));
                }
            }
        }
        Ok(Self(found))
    }

    pub(super) fn has(&self, name: &str) -> bool {
        self.0.iter().any(|(other, _)| *other == name)
    }

    /// Whether an option is given without parentheses or with something between them.
    pub(super) fn is_on(&self, name: &str) -> bool {
        self.0.contains(&(name, None)) || self.raw(name).is_some()
    }

    /// The argument of an option as written, `None` for an empty one.
    pub(super) fn raw(&self, name: &str) -> Option<&str> {
        let mut same = self.0.iter().filter(|(other, _)| *other == name);
        let arg = same.find_map(|(_, arg)| arg.as_deref())?;
        Some(arg.trim()).filter(|arg| !arg.is_empty())
    }

    /// The argument of an option without its quotes.
    pub(super) fn arg(&self, name: &str) -> Option<&str> {
        self.raw(name).map(unquote_stata_literal)
    }
}

pub(super) fn right(text: &str, width: usize) -> String {
    format!("{:1$}{text}", "", width.saturating_sub(screen_width(text)))
}

pub(super) fn left(text: &str, width: usize) -> String {
    format!("{text}{:1$}", "", width.saturating_sub(screen_width(text)))
}

pub(super) fn center(text: &str, width: usize) -> String {
    let blanks = width.saturating_sub(screen_width(text));
    left(&format!("{:1$}{text}", "", blanks / 2), width)
}

/// Whether a piece of a name ends in a mark that stands right of the numbers.
fn sticks_out(piece: &str) -> bool {
    piece.ends_with([':', '#', '@', '|', '.', ')', ','])
}

/// `piece` right-aligned with the numbers of `width` columns, always in `width + 1` columns.
pub(super) fn aligned(piece: &str, width: usize) -> String {
    left(
        &right(piece, width + usize::from(sticks_out(piece))),
        width + 1,
    )
}

/// The operator of a variable (`1b.`, `cL.`, or nothing) and its name.
fn operator(atom: &str) -> (&str, &str) {
    atom.split_at(atom.find('.').map_or(0, |dot| dot + 1))
}

/// One variable of an interaction, whole or cut like a name; its operator is a piece of its own
/// where less than five columns are left for the name.
fn atom_pieces(atom: &str, width: usize) -> Vec<String> {
    let (op, name) = operator(atom);
    if screen_width(atom) > width && !op.is_empty() && op.len() + 5 > width {
        return vec![op.to_string(), abbreviated_name(name, width)];
    }
    vec![abbreviated_name(atom, width)]
}

/// The pieces of a name in `width` columns, one below the other: one for each variable of an
/// interaction.
fn name_pieces(name: &str, width: usize) -> Vec<String> {
    if let Some((function, inner)) = name.strip_suffix(')').and_then(|n| n.split_once('(')) {
        let function = format!("{function}(");
        if let Some((first, second)) = inner.split_once(',') {
            return vec![format!("{function}{first},"), format!("{second})")];
        }
        if screen_width(name) <= width + 1 {
            return vec![name.to_string()];
        }
        let room = width.saturating_sub(function.len());
        if !inner.contains('[') && room >= operator(inner).0.len() + 5 {
            return vec![format!("{function}{})", abbreviated_name(inner, room))];
        }
        let room = width.max(operator(inner).0.len() + 5);
        return vec![function, format!("{})", abbreviated_name(inner, room))];
    }
    let is_mark = |c: char| matches!(c, '#' | '@' | '|');
    let mut pieces = Vec::new();
    let mut rest = name;
    while let Some(at) = rest.find(is_mark) {
        let mut atom = atom_pieces(&rest[..at], width);
        if let Some(last) = atom.last_mut() {
            last.push_str(&rest[at..=at]);
        }
        pieces.extend(atom);
        rest = &rest[at + 1..];
    }
    pieces.extend(atom_pieces(rest, width));
    pieces
}

/// The pieces of the name of a row: one line where it fits.
pub(super) fn row_pieces(name: &str, width: usize) -> Vec<String> {
    if screen_width(name) <= width {
        return vec![name.to_string()];
    }
    name_pieces(name, width)
}
