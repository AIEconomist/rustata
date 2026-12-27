//! The `tokenget()` family: a parsing environment created by `tokeninit()` and advanced in
//! place (the environment is an ordinary struct value held by the caller's variable).
//!
//! - White-space characters (`wchars`, default `" "`) separate tokens and are skipped.
//! - Parsing characters (`pchars`, a string vector, default none) are tokens by themselves;
//!   the longest matching parsing string wins.
//! - Quote pairs (`qchars`, default `""""'` and compound quotes) delimit tokens returned
//!   with their quotes; compound quotes nest.
//! - A token starting with a digit that reads as a number (`1.5`, `2e5`, `1.5e-3`, ending at
//!   white space, a parsing character, a quote, or the end) is one token even when it
//!   contains parsing characters; Stata 19.5 does this whether or not `allownum` is set, and
//!   a sign or a leading `.` is not part of the number. With `allowhex`, so is a `%21x`
//!   hexadecimal literal.
//! - Before `tokenset()`, reading tokens is `r(3010)` (no string to parse).
//! - `tokenget()` returns `""` once the input is exhausted; `tokenoffset()` is the 1-based
//!   position of the next unread character.

use super::*;
use crate::value::MataStruct;

const TYPE_NAME: &str = "tokenenv__struct";

fn default_qchars() -> Vec<Vec<u8>> {
    vec![b"\"\"".to_vec(), b"`\"\"'".to_vec()]
}

#[derive(Debug, Clone)]
struct Env {
    wchars: Vec<u8>,
    pchars: Vec<Vec<u8>>,
    qchars: Vec<Vec<u8>>,
    allownum: bool,
    allowhex: bool,
    /// `None` until `tokenset()`.
    text: Option<Vec<u8>>,
    offset: usize,
}

fn strings_of(v: &MataValue) -> Vec<Vec<u8>> {
    match v {
        MataValue::StringMatrix(m) => m
            .as_slice()
            .iter()
            .map(|s| s.as_bytes().to_vec())
            .filter(|s| !s.is_empty())
            .collect(),
        _ => Vec::new(),
    }
}

fn strings_value(v: &[Vec<u8>]) -> MataValue {
    MataValue::StringMatrix(Matrix::row_vector(
        v.iter().map(|s| MataString::from(s.clone())).collect(),
    ))
}

fn token_env_layout() -> std::sync::Arc<crate::value::StructLayout> {
    static LAYOUT: std::sync::OnceLock<std::sync::Arc<crate::value::StructLayout>> =
        std::sync::OnceLock::new();
    std::sync::Arc::clone(LAYOUT.get_or_init(|| {
        crate::value::StructLayout::new(
            TYPE_NAME,
            vec![
                "wchars".into(),
                "pchars".into(),
                "qchars".into(),
                "allownum".into(),
                "allowhex".into(),
                "text".into(),
                "offset".into(),
            ],
            false,
        )
        .expect("unique tokenenv fields")
    }))
}

impl Env {
    fn to_struct(&self) -> MataResult<MataValue> {
        Ok(MataValue::structure(MataStruct::from_layout(
            token_env_layout(),
            vec![
                sv(self.wchars.clone()),
                strings_value(&self.pchars),
                strings_value(&self.qchars),
                bool_value(self.allownum),
                bool_value(self.allowhex),
                self.text
                    .as_ref()
                    .map_or_else(|| MataValue::missing(MissingTag::Dot), |t| sv(t.clone())),
                rcount(self.offset),
            ],
        )?))
    }

    fn from_value(v: &MataValue, what: &str) -> MataResult<Self> {
        let MataValue::Struct(m) = v else {
            return Err(MataError::type_mismatch(format!(
                "{what}: tokeninit() environment required"
            )));
        };
        let Some(s) = m.as_slice().first().filter(|s| s.type_name() == TYPE_NAME) else {
            return Err(MataError::type_mismatch(format!(
                "{what}: tokeninit() environment required"
            )));
        };
        let get = |name: &str| s.field(name).cloned().unwrap_or_default();
        let real = |name: &str| match get(name) {
            MataValue::RealMatrix(m) if m.is_scalar() => m.as_slice()[0].value().unwrap_or(0.0),
            _ => 0.0,
        };
        let bytes = |name: &str| match get(name) {
            MataValue::StringMatrix(m) if m.is_scalar() => m.as_slice()[0].as_bytes().to_vec(),
            _ => Vec::new(),
        };
        Ok(Self {
            wchars: bytes("wchars"),
            pchars: strings_of(&get("pchars")),
            qchars: strings_of(&get("qchars")),
            allownum: real("allownum") != 0.0,
            allowhex: real("allowhex") != 0.0,
            text: match get("text") {
                MataValue::StringMatrix(_) => Some(bytes("text")),
                _ => None,
            },
            offset: real("offset") as usize,
        })
    }

    fn t(&self) -> &[u8] {
        self.text.as_deref().unwrap_or_default()
    }

    /// `r(3010)` before `tokenset()`.
    fn require_text(&self, what: &str) -> MataResult<()> {
        if self.text.is_none() {
            return Err(MataError::NullPointer(format!("{what}: no string set")));
        }
        Ok(())
    }

    fn is_white(&self, b: u8) -> bool {
        self.wchars.contains(&b)
    }

    fn skip_white(&self, mut pos: usize) -> usize {
        while pos < self.t().len() && self.is_white(self.t()[pos]) {
            pos += 1;
        }
        pos
    }

    /// Length of the parsing string starting at `pos` (longest match).
    fn pchar_at(&self, pos: usize) -> usize {
        self.pchars
            .iter()
            .filter(|p| self.t()[pos..].starts_with(p))
            .map(Vec::len)
            .max()
            .unwrap_or(0)
    }

    /// `(open, close)` halves of the quote pair opening at `pos`.
    fn quote_at(&self, pos: usize) -> Option<(Vec<u8>, Vec<u8>)> {
        self.qchars
            .iter()
            .filter(|q| q.len() >= 2 && q.len() % 2 == 0)
            .map(|q| (q[..q.len() / 2].to_vec(), q[q.len() / 2..].to_vec()))
            .filter(|(open, _)| self.t()[pos..].starts_with(open))
            .max_by_key(|(open, _)| open.len())
    }

    fn number_len(&self, pos: usize) -> usize {
        let t = &self.t()[pos..];
        let mut i = 0;
        if self.allowhex {
            let mut j = 0;
            if j < t.len() && (t[j] == b'-' || t[j] == b'+') {
                j += 1;
            }
            if j + 1 < t.len() && t[j] == b'1' && t[j + 1] == b'.' {
                let mut k = j + 2;
                while k < t.len() && t[k].is_ascii_hexdigit() {
                    k += 1;
                }
                if k + 1 < t.len() && t[k] == b'X' {
                    let mut e = k + 1;
                    if e < t.len() && (t[e] == b'-' || t[e] == b'+') {
                        e += 1;
                    }
                    let digits = e;
                    while e < t.len() && t[e].is_ascii_hexdigit() {
                        e += 1;
                    }
                    if e > digits {
                        return e;
                    }
                }
            }
        }
        if !t.first().is_some_and(u8::is_ascii_digit) {
            return 0;
        }
        let mant = i;
        while i < t.len() && t[i].is_ascii_digit() {
            i += 1;
        }
        let mut digits = i - mant;
        if i < t.len() && t[i] == b'.' {
            i += 1;
            let frac = i;
            while i < t.len() && t[i].is_ascii_digit() {
                i += 1;
            }
            digits += i - frac;
        }
        if digits == 0 {
            return 0;
        }
        if i < t.len() && (t[i] == b'e' || t[i] == b'E') {
            let mut e = i + 1;
            if e < t.len() && (t[e] == b'-' || t[e] == b'+') {
                e += 1;
            }
            let ed = e;
            while e < t.len() && t[e].is_ascii_digit() {
                e += 1;
            }
            if e > ed {
                i = e;
            }
        }
        i
    }

    /// The next token from `self.offset` (0-based internally) and the offset after it.
    fn next(&self) -> (Vec<u8>, usize) {
        let n = self.t().len();
        let start = self.skip_white(self.offset);
        if start >= n {
            return (Vec::new(), n);
        }
        {
            let len = self.number_len(start);
            let end = start + len;
            if len > 0
                && (end == n
                    || self.is_white(self.t()[end])
                    || self.pchar_at(end) > 0
                    || self.quote_at(end).is_some())
            {
                return (self.t()[start..end].to_vec(), end);
            }
        }
        if let Some((open, close)) = self.quote_at(start) {
            let mut depth = 1;
            let mut i = start + open.len();
            while i < n {
                if self.t()[i..].starts_with(&close) {
                    depth -= 1;
                    i += close.len();
                    if depth == 0 {
                        return (self.t()[start..i].to_vec(), i);
                    }
                } else if open != close && self.t()[i..].starts_with(&open) {
                    depth += 1;
                    i += open.len();
                } else {
                    i += 1;
                }
            }
            return (self.t()[start..].to_vec(), n);
        }
        let p = self.pchar_at(start);
        if p > 0 {
            return (self.t()[start..start + p].to_vec(), start + p);
        }
        let mut i = start;
        while i < n
            && !self.is_white(self.t()[i])
            && self.pchar_at(i) == 0
            && self.quote_at(i).is_none()
        {
            i += 1;
        }
        (self.t()[start..i].to_vec(), i)
    }
}

fn env(c: &Call<'_>) -> MataResult<Env> {
    Env::from_value(&*c.value(0)?, &c.what())
}

fn store(c: &mut Call<'_>, e: &Env) -> MataResult<()> {
    let v = e.to_struct()?;
    c.set(0, v)
}

pub(super) fn register(
    map: &mut std::collections::HashMap<&'static str, super::BuiltinEntry>,
    next_id: &mut u16,
) {
    use crate::effects::{BuiltinArgMode as B, BuiltinEffects as E, BuiltinMeta as M};
    super::register_builtins!(map, next_id,
        "tokeninit" [M::PURE_READONLY] => |c| {
            c.arity(0, 5)?;
            let wchars = if c.has(0) {
                c.str_bytes(0)?.as_bytes().to_vec()
            } else {
                b" ".to_vec()
            };
            let pchars = if c.has(1) {
                strings_of(&*c.value(1)?)
            } else {
                Vec::new()
            };
            let qchars = if c.has(2) {
                strings_of(&*c.value(2)?)
            } else {
                default_qchars()
            };
            let e = Env {
                wchars,
                pchars,
                qchars,
                allownum: c.flag(3, false)?,
                allowhex: c.flag(4, false)?,
                text: None,
                offset: 0,
            };
            e.to_struct()
        },
        "tokenset" [M::mutate_slot(1 << 0, E::PURE)] => |c| {
            c.arity(2, 2)?;
            let mut e = env(c)?;
            e.text = Some(c.str_bytes(1)?.as_bytes().to_vec());
            e.offset = 0;
            store(c, &e)?;
            Ok(MataValue::Void)
        },
        "tokenget" [M::mutate_slot(1 << 0, E::PURE)] => |c| {
            c.arity(1, 1)?;
            let mut e = env(c)?;
            e.require_text(&c.what())?;
            let (tok, next) = e.next();
            e.offset = next;
            store(c, &e)?;
            Ok(sv(tok))
        },
        "tokenpeek" [M::PURE_READONLY] => |c| {
            c.arity(1, 1)?;
            let e = env(c)?;
            e.require_text(&c.what())?;
            Ok(sv(e.next().0))
        },
        "tokengetall" [M::mutate_slot(1 << 0, E::PURE)] => |c| {
            c.arity(1, 1)?;
            let mut e = env(c)?;
            e.require_text(&c.what())?;
            let mut out = Vec::new();
            loop {
                let (tok, next) = e.next();
                e.offset = next;
                if tok.is_empty() {
                    break;
                }
                out.push(MataString::from(tok));
            }
            store(c, &e)?;
            Ok(MataValue::StringMatrix(Matrix::row_vector(out)))
        },
        "tokenrest" [M::PURE_READONLY] => |c| {
            c.arity(1, 1)?;
            let e = env(c)?;
            e.require_text(&c.what())?;
            Ok(sv(e.t()[e.offset.min(e.t().len())..].to_vec()))
        },
        "tokenoffset" [M::mutate_from(2, B::MutateSlot(1 << 0), E::PURE)] => |c| {
            c.arity(1, 2)?;
            let mut e = env(c)?;
            if !c.has(1) {
                return Ok(rcount(e.offset + 1));
            }
            let off = c.real_scalar(1)?.value().unwrap_or(1.0).max(1.0) as usize;
            e.offset = (off - 1).min(e.t().len());
            store(c, &e)?;
            Ok(MataValue::Void)
        },
        "tokenwchars" [M::mutate_from(2, B::MutateSlot(1 << 0), E::PURE)] => |c| {
            c.arity(1, 2)?;
            let mut e = env(c)?;
            if !c.has(1) {
                return Ok(sv(e.wchars));
            }
            e.wchars = c.str_bytes(1)?.as_bytes().to_vec();
            store(c, &e)?;
            Ok(MataValue::Void)
        },
        "tokenpchars" [M::mutate_from(2, B::MutateSlot(1 << 0), E::PURE)] => |c| {
            c.arity(1, 2)?;
            let mut e = env(c)?;
            if !c.has(1) {
                return Ok(strings_value(&e.pchars));
            }
            e.pchars = strings_of(&*c.value(1)?);
            store(c, &e)?;
            Ok(MataValue::Void)
        },
        "tokenqchars" [M::mutate_from(2, B::MutateSlot(1 << 0), E::PURE)] => |c| {
            c.arity(1, 2)?;
            let mut e = env(c)?;
            if !c.has(1) {
                return Ok(strings_value(&e.qchars));
            }
            e.qchars = strings_of(&*c.value(1)?);
            store(c, &e)?;
            Ok(MataValue::Void)
        },
        "tokenallownum" | "tokenallowhex" [M::mutate_from(2, B::MutateSlot(1 << 0), E::PURE)] => |c| {
            c.arity(1, 2)?;
            let mut e = env(c)?;
            let num = c.name == "tokenallownum";
            if !c.has(1) {
                return Ok(bool_value(if num { e.allownum } else { e.allowhex }));
            }
            let v = c.flag(1, false)?;
            if num {
                e.allownum = v;
            } else {
                e.allowhex = v;
            }
            store(c, &e)?;
            Ok(MataValue::Void)
        },
    );
}
