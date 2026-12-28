//! Numbers out of texts, for `destring` and `split, destring`.

use std::borrow::Cow;

use crate::byte_text::text_to_bytes;
use crate::commands::quoted_len;
use crate::commands::vars_egen::{numeric_column, smallest_integer_type};
use crate::dataset::{ColumnData, MAX_STATA_DOUBLE, MAX_STATA_FLOAT, StataNum, StataStorageType};
use crate::runtime::expr_ext::stata_number;
use crate::session::{SessionError, StataMissing};

/// How the texts are read.
#[derive(Default)]
pub(crate) struct TextNumbers {
    pub(crate) ignore: Ignored,
    /// A text that is no number is missing, and does not keep the variable a text.
    pub(crate) force: bool,
    pub(crate) float: bool,
    /// Values are divided by 100, in a variable with a `%` in any of its texts.
    pub(crate) percent: bool,
    /// The decimal sign is a comma. A point is no part of a number then.
    pub(crate) dpcomma: bool,
}

/// The characters of `ignore("chars" [, asbytes | aschars | illegal])`.
#[derive(Default)]
pub(crate) struct Ignored {
    /// Each once, in the order of the option.
    pieces: Vec<Vec<u8>>,
    as_bytes: bool,
    /// Bytes that are no part of a character.
    illegal: bool,
}

/// The numbers of one variable.
pub(crate) struct Converted {
    pub(crate) column: ColumnData,
    pub(crate) storage: StataStorageType,
    pub(crate) format: &'static str,
    /// Which characters were left out.
    pub(crate) note: String,
}

impl Ignored {
    /// `argument` is what stands between the parentheses, with its blanks.
    pub(crate) fn read(argument: &str) -> Result<Self, SessionError> {
        let invalid = || SessionError::syntax("ignore() invalid");
        // The comma in front of the options stands outside of the quotes.
        let mut end = 0;
        while let Some(c) = argument[end..].chars().next().filter(|c| *c != ',') {
            let rest = &argument[end..];
            end += match c == '"' || rest.starts_with("`\"") {
                true => quoted_len(rest).ok_or_else(invalid)?,
                false => c.len_utf8(),
            };
        }
        let (text, options) = (argument[..end].trim(), argument.get(end + 1..));
        // Options need a text in quotes in front of them.
        if options.is_some() && !text.contains('"') {
            return Err(invalid());
        }
        let (mut as_bytes, mut as_chars, mut illegal) = (false, false, false);
        for option in options.unwrap_or_default().split_whitespace() {
            match option {
                "illegal" if !illegal => illegal = true,
                "asb" | "asby" | "asbyt" | "asbyte" | "asbytes" if !as_bytes => as_bytes = true,
                "asc" | "asch" | "ascha" | "aschar" | "aschars" if !as_chars => as_chars = true,
                _ => return Err(invalid()),
            }
        }
        if as_bytes && (as_chars || illegal) {
            return Err(invalid());
        }
        // Black-box Stata 19.5: one pair of quotes around the text goes, all others are characters
        // to remove. With nothing between them the whole argument counts, also its options:
        // `ignore("", illegal)` turns "1, a2" into 12.
        let quotes = || SessionError::runtime(132, "too few quotes");
        let chars = match text.strip_prefix("`\"") {
            Some(inner) => {
                let inner = inner.strip_suffix("\"'").filter(|inner| !inner.is_empty());
                inner
                    .filter(|inner| !inner.contains("\"'"))
                    .ok_or_else(quotes)?
            }
            None if text.contains("`\"") => return Err(quotes()),
            None if text == "\"\"" => argument,
            None => {
                let inner = text.strip_prefix('"');
                inner
                    .and_then(|text| text.strip_suffix('"'))
                    .unwrap_or(text)
            }
        };
        let mut pieces: Vec<Vec<u8>> = Vec::new();
        for (piece, is_char) in characters(&text_to_bytes(chars)) {
            if !as_bytes && !is_char {
                return Err(invalid());
            }
            let parts = if as_bytes { 1 } else { piece.len() };
            for part in piece.chunks(parts) {
                if !pieces.iter().any(|p| p == part) {
                    pieces.push(part.to_vec());
                }
            }
        }
        Ok(Self {
            pieces,
            as_bytes,
            illegal,
        })
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.pieces.is_empty() && !self.illegal
    }

    /// What to do with each byte of a text whose bytes can be looked at one by one:
    /// [`KEPT`], [`PERCENT`], or the number of its piece behind these two.
    fn table(&self, percent: bool) -> [u16; 256] {
        let mut table = [KEPT; 256];
        if percent {
            table[usize::from(b'%')] = PERCENT;
        }
        for (at, piece) in self.pieces.iter().enumerate() {
            if let [byte] = piece[..] {
                table[usize::from(byte)] = at as u16 + 2;
            }
        }
        table
    }
}

const KEPT: u16 = 0;
const PERCENT: u16 = 1;

/// The characters of a text, and the bytes that belong to none (`false`).
fn characters(text: &[u8]) -> impl Iterator<Item = (&[u8], bool)> {
    text.utf8_chunks().flat_map(|chunk| {
        let valid = chunk.valid();
        let chars = valid
            .char_indices()
            .map(|(at, c)| (&valid.as_bytes()[at..at + c.len_utf8()], true));
        chars.chain(chunk.invalid().chunks(1).map(|byte| (byte, false)))
    })
}

impl TextNumbers {
    /// The numbers of `n` texts, or `None` when one of them is no number.
    pub(crate) fn convert<'a>(
        &self,
        n: usize,
        text: impl Fn(usize) -> Cow<'a, [u8]>,
    ) -> Result<Option<Converted>, SessionError> {
        let ignore = &self.ignore;
        // What does not fit into the variable is no number either.
        let limit = match self.float {
            true => f64::from(MAX_STATA_FLOAT),
            false => MAX_STATA_DOUBLE,
        };
        // A `float` is one before it is divided too.
        let rounded = |x: f64| match self.float {
            true => f64::from(x as f32),
            false => x,
        };
        // By the entries of the table.
        let mut removed = vec![false; ignore.pieces.len() + 2];
        let table = ignore.table(self.percent);
        let any_byte =
            ignore.as_bytes || !ignore.illegal && ignore.pieces.iter().all(|p| p.is_ascii());
        let (mut removed_illegal, mut any_percent) = (false, false);
        let mut values = Vec::with_capacity(n);
        let mut kept: Vec<u8> = Vec::new();
        for row in 0..n {
            let whole = text(row);
            any_percent |= self.percent && whole.contains(&b'%');
            // A number ends at a zero byte; without one before it the text is not numeric.
            let end = whole.iter().position(|&b| b == 0);
            let before = &whole[..end.unwrap_or(whole.len())];
            let plain = ignore.is_empty()
                && !(self.percent && before.contains(&b'%'))
                && !(self.dpcomma && before.iter().any(|b| matches!(b, b',' | b'.')));
            let number = if plain {
                number_or_blank(before, self.force)
            } else {
                kept.clear();
                if any_byte || before.is_ascii() {
                    kept.resize(before.len(), 0);
                    let mut len = 0;
                    for &byte in before {
                        let what = table[usize::from(byte)];
                        removed[usize::from(what)] = true;
                        kept[len] = byte;
                        len += usize::from(what == KEPT);
                    }
                    kept.truncate(len);
                } else {
                    for (character, is_char) in characters(before) {
                        if let ([byte], true) = (character, is_char) {
                            let what = table[usize::from(*byte)];
                            removed[usize::from(what)] = true;
                            if what == KEPT {
                                kept.push(*byte);
                            }
                        } else if let Some(at) = ignore.pieces.iter().position(|p| p == character) {
                            removed[at + 2] = true;
                        } else if !is_char && ignore.illegal {
                            removed_illegal = true;
                        } else {
                            kept.extend_from_slice(character);
                        }
                    }
                }
                let has = |sign| self.dpcomma && kept.contains(&sign);
                match (has(b'.'), has(b',')) {
                    // `.` and `.a` are missing also here, but `,` and `,a` are not.
                    (true, _) => {
                        number_or_blank(&kept, false).filter(|v| matches!(v, StataNum::Missing(_)))
                    }
                    (false, true) => {
                        for sign in kept.iter_mut().filter(|b| **b == b',') {
                            *sign = b'.';
                        }
                        let blank = kept.trim_ascii_start().starts_with(b".");
                        number_or_blank(&kept, self.force)
                            .filter(|v| matches!(v, StataNum::Finite(_)) || !blank)
                    }
                    (false, false) => number_or_blank(&kept, self.force),
                }
            };
            // The note names what the option removes behind the zero byte, too.
            let behind = &whole[before.len()..];
            if any_byte {
                for &byte in behind {
                    removed[usize::from(table[usize::from(byte)])] = true;
                }
            } else {
                for (character, is_char) in characters(behind) {
                    match ignore.pieces.iter().position(|p| p == character) {
                        Some(at) => removed[at + 2] = true,
                        None => removed_illegal |= !is_char && ignore.illegal,
                    }
                }
            }
            values.push(match number {
                Some(StataNum::Finite(x)) if rounded(x).abs() <= limit => {
                    StataNum::Finite(rounded(x))
                }
                Some(missing @ StataNum::Missing(_)) if end.is_none() => missing,
                _ if self.force => MISSING,
                _ => return Ok(None),
            });
        }
        if any_percent {
            for v in &mut values {
                *v = match *v {
                    StataNum::Finite(x) => StataNum::Finite(rounded(x / 100.0)),
                    StataNum::Missing(_) => MISSING,
                };
            }
        }
        let integer = smallest_integer_type(&values).filter(|_| n > 0);
        let storage = match (integer, self.float) {
            (Some(t @ (StataStorageType::Byte | StataStorageType::Int)), _) => t,
            (_, true) => StataStorageType::Float,
            (Some(t), false) => t,
            (None, false) => StataStorageType::Double,
        };
        Ok(Some(Converted {
            column: numeric_column(storage, &values)?,
            storage,
            format: if self.float { "%9.0g" } else { "%10.0g" },
            note: self.note(&removed[2..], removed_illegal, any_percent),
        }))
    }

    fn note(&self, removed: &[bool], illegal: bool, percent: bool) -> String {
        let mut names: Vec<Cow<str>> = Vec::new();
        for (piece, _) in self.ignore.pieces.iter().zip(removed).filter(|p| *p.1) {
            names.push(match piece.as_slice() {
                b" " => "space".into(),
                [byte] if self.ignore.as_bytes && !matches!(byte, 0x20..=0x7f) => {
                    format!("\\x{byte:02x}").into()
                }
                _ => String::from_utf8_lossy(piece).into_owned().into(),
            });
        }
        // Where the option names it, it has its place there.
        if percent && !self.ignore.pieces.iter().any(|p| p == b"%") {
            names.push("%".into());
        }
        if illegal {
            names.push("illegal Unicode".into());
        }
        let unit = if self.ignore.as_bytes {
            "Byte"
        } else {
            "Character"
        };
        match names.as_slice() {
            [] => format!("{unit}s removed were:"),
            [one] => format!("{unit} removed was: {one}"),
            many => format!("{unit}s removed were: {}", many.join(" ")),
        }
    }
}

const MISSING: StataNum = StataNum::Missing(StataMissing::Dot);

/// The number of a text that may have blanks, tabs and line ends around it. Only a blank text
/// and `.`, `.a` to `.z` are missing: a number that is too large is none, and a missing value as
/// `%21x` shows it is one only with `tags`.
fn number_or_blank(text: &[u8], tags: bool) -> Option<StataNum> {
    let text = std::str::from_utf8(text).map_or(text, |t| t.trim().as_bytes());
    if text.is_empty() {
        return Some(MISSING);
    }
    stata_number(text).filter(|number| match number {
        StataNum::Finite(_) => true,
        missing => text.starts_with(b".") && text.len() <= 2 || tags && *missing != MISSING,
    })
}
