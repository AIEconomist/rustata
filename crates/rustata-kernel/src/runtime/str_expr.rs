//! String expressions over many rows: pre-bound, infallible and without a value per step.
//!
//! [`BoundStrExpr`] and [`BoundStrNum`] are to strings what [`BoundNumExpr`] is to numbers.
//! `compile` resolves names and functions once and returns `None` for everything that could fail
//! or that is not covered (mixed types, a wrong number of arguments, subscripts, random draws,
//! `sum()`, regular expressions): the caller then evaluates row by row with
//! [`eval_expr`](super::expr::eval_expr), which reports the error. Both ways share the functions of
//! bytes at the top of this file.

use std::cell::Cell;
use std::cmp::Ordering;
use std::ops::Range;

use super::expr::{
    BinaryOp, BoundEvalCtx, BoundNumExpr, Expr, FLAT_BLOCK_LEN, abbreviated_variable_idx,
    col_str_bytes,
};
use super::expr_ext::{
    DisplayFormat, format_parsed, parse_date_with_mask, parse_display_format, parse_stata_real,
};
use crate::commands::RowSelection;
use crate::dataset::{
    ColumnData, FixedStrColumn, MAX_FIXED_STR_WIDTH, StataDataset, StataNum, StataStorageType,
};
use crate::parallel::CHUNK_SIZE;
#[cfg(not(target_arch = "wasm32"))]
use crate::parallel::{PARALLEL_EXPR_THRESHOLD, try_run_in_pool};
use crate::session::{SessionError, StataMissing, StataScalar, StataSession};

// ===========================================================================
// Functions of bytes
// ===========================================================================

/// An integer argument: the number without its fraction, `None` when it is missing.
pub(crate) fn whole_number(n: StataNum) -> Option<i64> {
    match n {
        StataNum::Finite(v) => Some(v.trunc().clamp(-1e15, 1e15) as i64),
        StataNum::Missing(_) => None,
    }
}

/// The bytes before the first zero byte: `substr()`, `lower()`, `upper()` and `trim()` end there.
pub(crate) fn before_nul(s: &[u8]) -> Range<usize> {
    0..s.iter().position(|&b| b == 0).unwrap_or(s.len())
}

/// `substr(s, from, count)`. Black-box Stata: position 0 is position 1, a negative one counts from
/// the end, and a missing count means the rest.
pub(crate) fn substr(s: &[u8], from: StataNum, count: StataNum) -> Range<usize> {
    let StataNum::Finite(from) = from else {
        return 0..0;
    };
    let from = from.trunc() as i64;
    let start = match from {
        0 => 0,
        1.. => from - 1,
        _ => s.len() as i64 + from,
    };
    if start < 0 || start >= s.len() as i64 {
        return 0..0;
    }
    let start = start as usize;
    let end = match count {
        StataNum::Missing(_) => s.len(),
        StataNum::Finite(count) => start
            .saturating_add(count.trunc().max(0.0) as usize)
            .min(s.len()),
    };
    start..end
}

/// `s` without its leading and/or trailing blanks (and nothing else than blanks).
pub(crate) fn trim(s: &[u8], leading: bool, trailing: bool) -> Range<usize> {
    let start = if leading {
        s.iter().position(|&b| b != b' ').unwrap_or(s.len())
    } else {
        0
    };
    let end = if trailing {
        s.iter().rposition(|&b| b != b' ').map_or(start, |i| i + 1)
    } else {
        s.len()
    };
    start..end
}

/// `stritrim(s)`: one blank for every run of them inside `s`; those at its ends stay. Returns the
/// new length.
pub(crate) fn squeeze_blanks(s: &mut [u8]) -> usize {
    let inside = trim(s, true, true);
    let mut to = inside.start;
    for from in inside.start..s.len() {
        if from >= inside.end || s[from] != b' ' || s[from - 1] != b' ' {
            s[to] = s[from];
            to += 1;
        }
    }
    to
}

/// The words of `s`, which blanks separate.
fn words(s: &[u8]) -> impl DoubleEndedIterator<Item = &[u8]> {
    s.split(|&b| b == b' ').filter(|word| !word.is_empty())
}

pub(crate) fn word_count(s: &[u8]) -> usize {
    words(s).count()
}

/// `word(s, n)`: a negative `n` counts from the last word.
pub(crate) fn word(s: &[u8], n: StataNum) -> Range<usize> {
    let found = match whole_number(n) {
        Some(n) if n > 0 => words(s).nth(n as usize - 1),
        Some(n) if n < 0 => words(s).nth_back(n.unsigned_abs() as usize - 1),
        _ => None,
    };
    found.map_or(0..0, |word| {
        let start = word.as_ptr() as usize - s.as_ptr() as usize;
        start..start + word.len()
    })
}

/// Where a nonempty `needle` first stands in `hay`.
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    let (&first, rest) = needle.split_first()?;
    let last_start = hay.len().checked_sub(needle.len())?;
    let mut from = 0;
    while let Some(skip) = hay[from..=last_start].iter().position(|&b| b == first) {
        let at = from + skip;
        if hay[at + 1..].starts_with(rest) {
            return Some(at);
        }
        from = at + 1;
        if from > last_start {
            break;
        }
    }
    None
}

/// `strpos(hay, needle)`.
pub(crate) fn strpos(hay: &[u8], needle: &[u8]) -> usize {
    if needle.is_empty() {
        return usize::from(!hay.is_empty());
    }
    find(hay, needle).map_or(0, |at| at + 1)
}

/// `strrpos(hay, needle)`.
pub(crate) fn strrpos(hay: &[u8], needle: &[u8]) -> usize {
    if hay.is_empty() || needle.is_empty() {
        return hay.len();
    }
    hay.windows(needle.len())
        .rposition(|w| w == needle)
        .map_or(0, |at| at + 1)
}

/// `indexnot(s, set)`.
pub(crate) fn index_not(s: &[u8], set: &[u8]) -> usize {
    s.iter()
        .position(|b| !set.contains(b))
        .map_or(0, |at| at + 1)
}

/// `strmatch(s, pattern)`: `*` any run of characters, `?` one character.
pub(crate) fn strmatch(s: &[u8], pattern: &[u8]) -> bool {
    use crate::commands::{glob_match, wildcard_match};
    // Every character of an ASCII text is one byte, and no byte of another character equals it.
    if s.is_ascii() {
        return glob_match(pattern, s);
    }
    wildcard_match(
        &String::from_utf8_lossy(pattern),
        &String::from_utf8_lossy(s),
    )
}

/// `usubstr(s, from, count)`: characters, and position 0 is none.
pub(crate) fn usubstr(s: &str, from: StataNum, count: StataNum) -> Range<usize> {
    let from = match whole_number(from) {
        None | Some(0) => return 0..0,
        Some(n) if n > 0 => n - 1,
        Some(n) => s.chars().count() as i64 + n,
    };
    let count = whole_number(count);
    if from < 0 || count.is_some_and(|n| n <= 0) {
        return 0..0;
    }
    let mut starts = s.char_indices().map(|(at, _)| at).skip(from as usize);
    let Some(start) = starts.next() else {
        return 0..0;
    };
    let end = count.and_then(|n| starts.nth(n as usize - 1));
    start..end.unwrap_or(s.len())
}

/// `strproper(s)`: a letter is uppercase unless another letter stands before it.
pub(crate) fn proper(s: &mut [u8]) {
    let mut after_letter = false;
    for b in s {
        if after_letter {
            b.make_ascii_lowercase();
        } else {
            b.make_ascii_uppercase();
        }
        after_letter = b.is_ascii_alphabetic();
    }
}

// ===========================================================================
// Bound string expressions
// ===========================================================================

/// The text of one row: bytes of a column or a literal, or a part of the stack the evaluation
/// writes new text to.
#[derive(Clone, Copy)]
enum Piece<'a> {
    Slice(&'a [u8]),
    Stack(usize, usize),
}

impl<'a> Piece<'a> {
    fn bytes<'s>(self, stack: &'s [u8]) -> &'s [u8]
    where
        'a: 's,
    {
        match self {
            Self::Slice(bytes) => bytes,
            Self::Stack(start, end) => &stack[start..end],
        }
    }

    fn part(self, range: Range<usize>) -> Self {
        match self {
            Self::Slice(bytes) => Self::Slice(&bytes[range]),
            Self::Stack(start, _) => Self::Stack(start + range.start, start + range.end),
        }
    }

    fn to_nul(self, stack: &[u8]) -> Self {
        self.part(before_nul(self.bytes(stack)))
    }

    fn push_to(self, stack: &mut Vec<u8>) {
        match self {
            Self::Slice(bytes) => stack.extend_from_slice(bytes),
            Self::Stack(start, end) => stack.extend_from_within(start..end),
        }
    }
}

/// A function whose text is a part of its argument.
#[derive(Debug, Clone)]
pub(crate) enum PartOf {
    Substr(BoundNumExpr, BoundNumExpr),
    /// `trim()`, which ends at a zero byte; its one-sided siblings do not.
    Trim,
    TrimSide {
        leading: bool,
    },
    Word(BoundNumExpr),
}

/// A function that changes its argument in place.
#[derive(Debug, Clone, Copy)]
pub(crate) enum MapTo {
    /// `lower()` and `upper()` end at a zero byte, `strlower()` and `strupper()` do not.
    Lower {
        to_nul: bool,
    },
    Upper {
        to_nul: bool,
    },
    Proper,
    SqueezeBlanks,
}

/// Pre-bound, infallible per-row string expression.
#[derive(Debug, Clone)]
pub(crate) enum BoundStrExpr {
    Const(Vec<u8>),
    Col(usize),
    Part(PartOf, Box<BoundStrExpr>),
    Map(MapTo, Box<BoundStrExpr>),
    Usubstr(Box<BoundStrExpr>, BoundNumExpr, BoundNumExpr),
    /// `subinstr(s, from, to, limit)`.
    Subinstr(Box<[BoundStrExpr; 3]>, BoundNumExpr),
    /// `string(x[, "format"])`.
    Number(BoundNumExpr, Option<DisplayFormat>),
    Concat(Vec<BoundStrExpr>),
    Cond {
        cond: BoundNumExpr,
        if_true: Box<BoundStrExpr>,
        if_false: Box<BoundStrExpr>,
        if_missing: Option<Box<BoundStrExpr>>,
    },
}

pub(super) fn string_column(name: &str, session: &StataSession) -> Option<usize> {
    if matches!(name, "_rc" | "_pi" | "_cons" | "_N" | "_n") {
        return None;
    }
    let ds = session.dataset();
    let col = abbreviated_variable_idx(ds, name).ok()??;
    ds.variables()[col]
        .storage_type()
        .is_string()
        .then_some(col)
}

fn string_scalar(name: &str, session: &StataSession) -> Option<Vec<u8>> {
    if matches!(name, "_rc" | "_pi" | "_cons" | "_N" | "_n")
        || abbreviated_variable_idx(session.dataset(), name)
            .ok()?
            .is_some()
    {
        return None;
    }
    match session.scalar(name)? {
        StataScalar::String(text) => Some(literal_bytes(text)),
        _ => None,
    }
}

fn literal_bytes(text: &str) -> Vec<u8> {
    crate::byte_text::text_to_bytes(text).into_owned()
}

/// Whether [`BoundStrExpr::compile`] is the one to ask about `expr`, told from its head alone.
pub(crate) fn is_string(expr: &Expr, session: &StataSession) -> bool {
    match expr {
        Expr::Str(_) => true,
        Expr::Ident(name) => {
            string_column(name, session).is_some() || string_scalar(name, session).is_some()
        }
        Expr::Binary {
            op: BinaryOp::Add,
            left,
            ..
        } => is_string(left, session),
        Expr::Call { name, args } => match name.to_ascii_lowercase().as_str() {
            "cond" => args.get(1).is_some_and(|arg| is_string(arg, session)),
            "substr" | "trim" | "strtrim" | "ltrim" | "strltrim" | "rtrim" | "strrtrim"
            | "itrim" | "stritrim" | "word" | "lower" | "upper" | "strlower" | "strupper"
            | "proper" | "strproper" | "usubstr" | "subinstr" | "string" | "strofreal" => true,
            _ => false,
        },
        _ => false,
    }
}

/// A numeric argument in a form whose columns [`BoundNumExpr::for_each_col`] can list.
fn number(expr: &Expr, session: &StataSession, forbid: Option<usize>) -> Option<BoundNumExpr> {
    BoundNumExpr::compile(expr, session, forbid, false).filter(|num| {
        matches!(
            num,
            BoundNumExpr::Const(_) | BoundNumExpr::Col(_) | BoundNumExpr::Flat(_)
        )
    })
}

impl BoundStrExpr {
    /// Bind `expr` against `session`. A subscript on column `forbid` gives `None`, as in
    /// [`BoundNumExpr::compile`].
    pub(crate) fn compile(
        expr: &Expr,
        session: &StataSession,
        forbid: Option<usize>,
    ) -> Option<Self> {
        let text = |arg: &Expr| Self::compile(arg, session, forbid);
        let boxed = |arg: &Expr| text(arg).map(Box::new);
        let num = |arg: &Expr| number(arg, session, forbid);
        match expr {
            Expr::Str(literal) => Some(Self::Const(literal_bytes(literal))),
            Expr::Ident(name) => match string_column(name, session) {
                Some(col) => Some(Self::Col(col)),
                None => string_scalar(name, session).map(Self::Const),
            },
            Expr::Binary {
                op: BinaryOp::Add,
                left,
                right,
            } => {
                let mut parts = match text(left)? {
                    Self::Concat(parts) => parts,
                    left => vec![left],
                };
                parts.push(text(right)?);
                Some(Self::Concat(parts))
            }
            Expr::Call { name, args } => {
                let map = |to: MapTo, s: &Expr| Some(Self::Map(to, boxed(s)?));
                let part = |of: PartOf, s: &Expr| Some(Self::Part(of, boxed(s)?));
                match (name.to_ascii_lowercase().as_str(), args.as_slice()) {
                    ("substr", [s, from, count]) => {
                        part(PartOf::Substr(num(from)?, num(count)?), s)
                    }
                    ("trim" | "strtrim", [s]) => part(PartOf::Trim, s),
                    ("ltrim" | "strltrim", [s]) => part(PartOf::TrimSide { leading: true }, s),
                    ("rtrim" | "strrtrim", [s]) => part(PartOf::TrimSide { leading: false }, s),
                    ("word", [s, n]) => part(PartOf::Word(num(n)?), s),
                    ("lower", [s]) => map(MapTo::Lower { to_nul: true }, s),
                    ("upper", [s]) => map(MapTo::Upper { to_nul: true }, s),
                    ("strlower", [s]) => map(MapTo::Lower { to_nul: false }, s),
                    ("strupper", [s]) => map(MapTo::Upper { to_nul: false }, s),
                    ("proper" | "strproper", [s]) => map(MapTo::Proper, s),
                    ("itrim" | "stritrim", [s]) => map(MapTo::SqueezeBlanks, s),
                    ("usubstr", [s, from, count]) => {
                        Some(Self::Usubstr(boxed(s)?, num(from)?, num(count)?))
                    }
                    ("subinstr", [s, from, to, limit]) => Some(Self::Subinstr(
                        Box::new([text(s)?, text(from)?, text(to)?]),
                        num(limit)?,
                    )),
                    ("string" | "strofreal", [x]) => {
                        Some(Self::Number(num(x)?, parse_display_format("%9.0g")))
                    }
                    ("string" | "strofreal", [x, format]) => {
                        let Self::Const(format) = text(format)? else {
                            return None;
                        };
                        let format = parse_display_format(&String::from_utf8_lossy(&format));
                        Some(Self::Number(num(x)?, format))
                    }
                    ("cond", [cond, a, b, rest @ ..]) if rest.len() <= 1 => Some(Self::Cond {
                        cond: num(cond)?,
                        if_true: boxed(a)?,
                        if_false: boxed(b)?,
                        if_missing: match rest {
                            [c] => Some(boxed(c)?),
                            _ => None,
                        },
                    }),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn eval<'a>(&'a self, ctx: &BoundEvalCtx<'a>, row: usize, stack: &mut Vec<u8>) -> Piece<'a> {
        match self {
            Self::Const(bytes) => Piece::Slice(bytes),
            Self::Col(col) => Piece::Slice(col_str_bytes(ctx.cols.col(*col), row)),
            Self::Part(of, s) => {
                let s = s.eval(ctx, row, stack);
                match of {
                    PartOf::Substr(from, count) => {
                        let (from, count) = (from.at(ctx, row), count.at(ctx, row));
                        s.part(substr(s.bytes(stack), from, count)).to_nul(stack)
                    }
                    PartOf::Trim => s.part(trim(s.bytes(stack), true, true)).to_nul(stack),
                    PartOf::TrimSide { leading } => {
                        s.part(trim(s.bytes(stack), *leading, !*leading))
                    }
                    PartOf::Word(n) => s.part(word(s.bytes(stack), n.at(ctx, row))),
                }
            }
            Self::Map(to, s) => {
                let start = stack.len();
                s.write(ctx, row, stack);
                let s = &mut stack[start..];
                let end = match to {
                    MapTo::Lower { to_nul: true } | MapTo::Upper { to_nul: true } => {
                        before_nul(s).end
                    }
                    _ => s.len(),
                };
                let end = match to {
                    MapTo::Lower { .. } => {
                        s.make_ascii_lowercase();
                        end
                    }
                    MapTo::Upper { .. } => {
                        s.make_ascii_uppercase();
                        end
                    }
                    MapTo::Proper => {
                        proper(s);
                        end
                    }
                    MapTo::SqueezeBlanks => squeeze_blanks(s),
                };
                Piece::Stack(start, start + end)
            }
            Self::Usubstr(s, from, count) => {
                let mut s = s.eval(ctx, row, stack);
                if let Err(_invalid) = std::str::from_utf8(s.bytes(stack)) {
                    let text = String::from_utf8_lossy(s.bytes(stack)).into_owned();
                    let start = stack.len();
                    stack.extend_from_slice(text.as_bytes());
                    s = Piece::Stack(start, stack.len());
                }
                let text = std::str::from_utf8(s.bytes(stack)).unwrap_or_default();
                s.part(usubstr(text, from.at(ctx, row), count.at(ctx, row)))
            }
            Self::Subinstr(args, limit) => {
                let [s, from, to] = args.as_ref();
                let s = s.eval(ctx, row, stack);
                let from = from.eval(ctx, row, stack);
                let to = to.eval(ctx, row, stack);
                subinstr(s, from, to, limit.at(ctx, row), stack)
            }
            Self::Number(x, format) => {
                let start = stack.len();
                if let Some(text) = format
                    .as_ref()
                    .and_then(|format| format_parsed(x.at(ctx, row), format))
                {
                    stack.extend_from_slice(text.as_bytes());
                }
                Piece::Stack(start, stack.len())
            }
            Self::Concat(parts) => {
                let start = stack.len();
                for part in parts {
                    part.write(ctx, row, stack);
                }
                Piece::Stack(start, stack.len())
            }
            Self::Cond {
                cond,
                if_true,
                if_false,
                if_missing,
            } => {
                let chosen = match cond.at(ctx, row) {
                    StataNum::Missing(_) => if_missing.as_ref().unwrap_or(if_true),
                    StataNum::Finite(0.0) => if_false,
                    StataNum::Finite(_) => if_true,
                };
                chosen.eval(ctx, row, stack)
            }
        }
    }

    /// Append the text of `row` to `stack`, and nothing else.
    fn write<'a>(&'a self, ctx: &BoundEvalCtx<'a>, row: usize, stack: &mut Vec<u8>) {
        let start = stack.len();
        match self.eval(ctx, row, stack) {
            Piece::Slice(bytes) => {
                stack.truncate(start);
                stack.extend_from_slice(bytes);
            }
            Piece::Stack(from, to) => {
                stack.copy_within(from..to, start);
                stack.truncate(start + to - from);
            }
        }
    }

    /// Call `found(column, whether other rows of it are read)` for every column in `self`.
    fn for_each_col(&self, found: &mut dyn FnMut(usize, bool)) {
        match self {
            Self::Const(_) => {}
            Self::Col(col) => found(*col, false),
            Self::Part(of, s) => {
                match of {
                    PartOf::Substr(from, count) => {
                        from.for_each_col(found);
                        count.for_each_col(found);
                    }
                    PartOf::Word(n) => n.for_each_col(found),
                    PartOf::Trim | PartOf::TrimSide { .. } => {}
                }
                s.for_each_col(found);
            }
            Self::Map(_, s) => s.for_each_col(found),
            Self::Usubstr(s, from, count) => {
                s.for_each_col(found);
                from.for_each_col(found);
                count.for_each_col(found);
            }
            Self::Subinstr(args, limit) => {
                args.iter().for_each(|arg| arg.for_each_col(found));
                limit.for_each_col(found);
            }
            Self::Number(x, _) => x.for_each_col(found),
            Self::Concat(parts) => parts.iter().for_each(|part| part.for_each_col(found)),
            Self::Cond {
                cond,
                if_true,
                if_false,
                if_missing,
            } => {
                cond.for_each_col(found);
                if_true.for_each_col(found);
                if_false.for_each_col(found);
                if let Some(if_missing) = if_missing {
                    if_missing.for_each_col(found);
                }
            }
        }
    }
}

/// `subinstr(s, from, to, limit)`: `s` itself when nothing is replaced.
fn subinstr<'a>(
    s: Piece<'a>,
    from: Piece<'a>,
    to: Piece<'a>,
    limit: StataNum,
    stack: &mut Vec<u8>,
) -> Piece<'a> {
    let limit = whole_number(limit).unwrap_or(i64::MAX);
    let (len, from_len) = (s.bytes(stack).len(), from.bytes(stack).len());
    let (start, mut done, mut replaced) = (stack.len(), 0, 0);
    while replaced < limit {
        let Some(skip) = find(&s.bytes(stack)[done..], from.bytes(stack)) else {
            break;
        };
        s.part(done..done + skip).push_to(stack);
        to.push_to(stack);
        done += skip + from_len;
        replaced += 1;
    }
    if replaced == 0 {
        return s;
    }
    s.part(done..len).push_to(stack);
    Piece::Stack(start, stack.len())
}

/// [`subinstr`] of plain texts.
pub(crate) fn subinstr_bytes(s: &[u8], from: &[u8], to: &[u8], limit: StataNum) -> Vec<u8> {
    let mut stack = Vec::new();
    let [s, from, to] = [s, from, to].map(Piece::Slice);
    let text = subinstr(s, from, to, limit, &mut stack);
    text.bytes(&stack).to_vec()
}

// ===========================================================================
// Numbers from strings
// ===========================================================================

/// Pre-bound, infallible number that is computed from strings.
#[derive(Debug, Clone)]
pub(crate) enum BoundStrNum {
    Len(BoundStrExpr),
    CharCount(BoundStrExpr),
    WordCount(BoundStrExpr),
    IsEmpty(BoundStrExpr),
    Real(BoundStrExpr),
    /// A function of two texts, such as `strpos()`.
    OfTwo(fn(&[u8], &[u8]) -> usize, BoundStrExpr, BoundStrExpr),
    Compare(BinaryOp, BoundStrExpr, BoundStrExpr),
    InList(BoundStrExpr, Vec<BoundStrExpr>),
    InRange(Box<[BoundStrExpr; 3]>),
    Date {
        text: BoundStrExpr,
        mask: BoundStrExpr,
        top_year: Option<BoundNumExpr>,
    },
}

thread_local! {
    /// The stack of the last evaluation, kept for its memory unless a long text made it large.
    static STACK: Cell<Vec<u8>> = const { Cell::new(Vec::new()) };
}

impl BoundStrNum {
    /// `left op right` for two strings.
    pub(crate) fn compile_comparison(
        op: BinaryOp,
        left: &Expr,
        right: &Expr,
        session: &StataSession,
        forbid: Option<usize>,
    ) -> Option<Self> {
        let left = BoundStrExpr::compile(left, session, forbid)?;
        let right = BoundStrExpr::compile(right, session, forbid)?;
        Some(Self::Compare(op, left, right))
    }

    /// The function called `lower` with at least one string among `args`.
    pub(crate) fn compile_call(
        lower: &str,
        args: &[Expr],
        session: &StataSession,
        forbid: Option<usize>,
    ) -> Option<Self> {
        let text = |arg: &Expr| BoundStrExpr::compile(arg, session, forbid);
        let of_two = |value: fn(&[u8], &[u8]) -> usize, a: &Expr, b: &Expr| {
            Some(Self::OfTwo(value, text(a)?, text(b)?))
        };
        match (lower, args) {
            ("strlen" | "length", [s]) => Some(Self::Len(text(s)?)),
            ("ustrlen", [s]) => Some(Self::CharCount(text(s)?)),
            ("wordcount", [s]) => Some(Self::WordCount(text(s)?)),
            ("real", [s]) => Some(Self::Real(text(s)?)),
            ("strpos" | "index", [a, b]) => of_two(strpos, a, b),
            ("strrpos", [a, b]) => of_two(strrpos, a, b),
            ("indexnot", [a, b]) => of_two(index_not, a, b),
            ("strmatch", [a, b]) => of_two(|s, pattern| usize::from(strmatch(s, pattern)), a, b),
            ("inlist", [s, items @ ..]) if !items.is_empty() => Some(Self::InList(
                text(s)?,
                items.iter().map(text).collect::<Option<_>>()?,
            )),
            ("inrange", [s, low, high]) => {
                Some(Self::InRange(Box::new([text(s)?, text(low)?, text(high)?])))
            }
            ("date" | "daily", [s, mask, rest @ ..]) if rest.len() <= 1 => Some(Self::Date {
                text: text(s)?,
                mask: text(mask)?,
                top_year: match rest {
                    [year] => Some(number(year, session, forbid)?),
                    _ => None,
                },
            }),
            _ => None,
        }
    }

    /// The value in every row of `rows`.
    pub(crate) fn eval_into<'a>(
        &'a self,
        ctx: &BoundEvalCtx<'a>,
        rows: impl Iterator<Item = usize>,
        out: &mut [f64],
    ) {
        let mut stack = STACK.take();
        for (value, row) in out.iter_mut().zip(rows) {
            stack.clear();
            *value = self.eval(ctx, row, &mut stack).to_packed_double().raw();
        }
        if stack.capacity() <= 1 << 16 {
            STACK.set(stack);
        }
    }

    /// The value in one row.
    pub(crate) fn at<'a>(&'a self, ctx: &BoundEvalCtx<'a>, row: usize) -> f64 {
        let mut value = [0.0];
        self.eval_into(ctx, std::iter::once(row), &mut value);
        value[0]
    }

    fn eval<'a>(&'a self, ctx: &BoundEvalCtx<'a>, row: usize, stack: &mut Vec<u8>) -> StataNum {
        let flag = |on: bool| StataNum::Finite(f64::from(u8::from(on)));
        match self {
            Self::Len(s) => {
                let s = s.eval(ctx, row, stack);
                StataNum::Finite(s.bytes(stack).len() as f64)
            }
            Self::CharCount(s) => {
                let s = s.eval(ctx, row, stack);
                let text = String::from_utf8_lossy(s.bytes(stack));
                StataNum::Finite(text.chars().count() as f64)
            }
            Self::WordCount(s) => {
                let s = s.eval(ctx, row, stack);
                StataNum::Finite(word_count(s.bytes(stack)) as f64)
            }
            Self::IsEmpty(s) => {
                let s = s.eval(ctx, row, stack);
                flag(s.bytes(stack).is_empty())
            }
            Self::Real(s) => {
                let s = s.eval(ctx, row, stack);
                parse_stata_real(s.bytes(stack))
            }
            Self::OfTwo(value, a, b) => {
                let (a, b) = (a.eval(ctx, row, stack), b.eval(ctx, row, stack));
                StataNum::Finite(value(a.bytes(stack), b.bytes(stack)) as f64)
            }
            Self::Compare(op, a, b) => {
                let (a, b) = (a.eval(ctx, row, stack), b.eval(ctx, row, stack));
                let (a, b) = (a.bytes(stack), b.bytes(stack));
                flag(match op {
                    BinaryOp::Eq => a == b,
                    BinaryOp::Ne => a != b,
                    BinaryOp::Lt => a.cmp(b) == Ordering::Less,
                    BinaryOp::Le => a.cmp(b) != Ordering::Greater,
                    BinaryOp::Gt => a.cmp(b) == Ordering::Greater,
                    BinaryOp::Ge => a.cmp(b) != Ordering::Less,
                    _ => unreachable!("not a comparison"),
                })
            }
            Self::InList(s, items) => {
                let s = s.eval(ctx, row, stack);
                flag(items.iter().any(|item| {
                    let item = item.eval(ctx, row, stack);
                    item.bytes(stack) == s.bytes(stack)
                }))
            }
            Self::InRange(args) => {
                let [s, low, high] = args.each_ref().map(|arg| arg.eval(ctx, row, stack));
                let s = s.bytes(stack);
                flag(s >= low.bytes(stack) && s <= high.bytes(stack))
            }
            Self::Date {
                text,
                mask,
                top_year,
            } => {
                let text = text.eval(ctx, row, stack);
                let mask = mask.eval(ctx, row, stack);
                let top_year = top_year.as_ref().and_then(|year| match year.at(ctx, row) {
                    StataNum::Finite(year) => Some(year),
                    StataNum::Missing(_) => None,
                });
                parse_date_with_mask(text.bytes(stack), mask.bytes(stack), top_year)
                    .map_or(StataNum::Missing(StataMissing::Dot), |days| {
                        StataNum::from_f64(days as f64)
                    })
            }
        }
    }

    /// Call `found(column, whether other rows of it are read)` for every column in `self`.
    pub(crate) fn for_each_col(&self, found: &mut dyn FnMut(usize, bool)) {
        match self {
            Self::Len(s)
            | Self::CharCount(s)
            | Self::WordCount(s)
            | Self::IsEmpty(s)
            | Self::Real(s) => s.for_each_col(found),
            Self::OfTwo(_, a, b) | Self::Compare(_, a, b) => {
                a.for_each_col(found);
                b.for_each_col(found);
            }
            Self::InList(s, items) => {
                s.for_each_col(found);
                items.iter().for_each(|item| item.for_each_col(found));
            }
            Self::InRange(args) => args.iter().for_each(|arg| arg.for_each_col(found)),
            Self::Date {
                text,
                mask,
                top_year,
            } => {
                text.for_each_col(found);
                mask.for_each_col(found);
                if let Some(top_year) = top_year {
                    top_year.for_each_col(found);
                }
            }
        }
    }
}

// ===========================================================================
// Whole string columns
// ===========================================================================

/// The texts of some rows, one after the other, in chunks of [`CHUNK_SIZE`] rows.
struct Texts {
    chunks: Vec<(Vec<u8>, Vec<u16>)>,
    longest: usize,
}

impl Texts {
    /// `None` when a text needs a `strL`: a zero byte, or more than [`MAX_FIXED_STR_WIDTH`] bytes.
    fn compute(
        text: &BoundStrExpr,
        ctx: &BoundEvalCtx<'_>,
        rows: &[usize],
        threads: usize,
    ) -> Option<Self> {
        let chunk_texts = |rows: &[usize]| {
            let mut bytes = Vec::with_capacity(rows.len() * 8);
            let mut lens = Vec::with_capacity(rows.len());
            for &row in rows {
                let start = bytes.len();
                text.write(ctx, row, &mut bytes);
                let text = &bytes[start..];
                if text.len() > usize::from(MAX_FIXED_STR_WIDTH) || text.contains(&0) {
                    return None;
                }
                lens.push(text.len() as u16);
            }
            Some((bytes, lens))
        };
        #[cfg(not(target_arch = "wasm32"))]
        let parallel: Option<Option<Vec<_>>> =
            if threads > 1 && rows.len() >= PARALLEL_EXPR_THRESHOLD {
                use rayon::prelude::*;
                try_run_in_pool(threads, || {
                    rows.par_chunks(CHUNK_SIZE).map(chunk_texts).collect()
                })
            } else {
                None
            };
        #[cfg(target_arch = "wasm32")]
        let parallel: Option<Option<Vec<_>>> = {
            let _ = threads;
            None
        };
        let chunks: Vec<(Vec<u8>, Vec<u16>)> = match parallel {
            Some(chunks) => chunks?,
            None => rows
                .chunks(CHUNK_SIZE)
                .map(chunk_texts)
                .collect::<Option<_>>()?,
        };
        let lens = chunks.iter().flat_map(|(_, lens)| lens);
        let longest = lens.copied().max().map_or(0, usize::from);
        Some(Self { chunks, longest })
    }

    fn iter(&self) -> impl Iterator<Item = &[u8]> {
        self.chunks.iter().flat_map(|(bytes, lens)| {
            let mut rest = bytes.as_slice();
            lens.iter().map(move |&len| {
                let (text, after) = rest.split_at(usize::from(len));
                rest = after;
                text
            })
        })
    }
}

/// `text` cut to `width` bytes.
fn cut(text: &[u8], width: u16) -> &[u8] {
    &text[..text.len().min(usize::from(width))]
}

/// The new `str#` variable of `generate [type] newvar = expr` in the rows of `selection`, and how
/// many of its values are missing. `None` leaves the command to the row evaluator.
pub(crate) fn generate_text(
    session: &StataSession,
    expr: &Expr,
    storage: Option<StataStorageType>,
    selection: &RowSelection,
) -> Option<(ColumnData, usize)> {
    let width = match storage {
        None => None,
        Some(StataStorageType::Str(width)) => Some(width),
        Some(_) => return None,
    };
    let text = BoundStrExpr::compile(expr, session, None)?;
    let n_obs = session.dataset().n_obs();
    let rows = selected_rows(selection);
    if rows.is_empty() {
        return None;
    }
    let ctx = BoundEvalCtx::from_session(session);
    let texts = Texts::compute(&text, &ctx, &rows, session.processors())?;
    let width = width.unwrap_or(texts.longest.max(1) as u16);
    let bytes = texts.chunks.iter().map(|(bytes, _)| bytes.len()).sum();
    let mut column = FixedStrColumn::with_capacity_and_bytes(width, n_obs, bytes);
    let mut missing = n_obs - rows.len();
    for (&row, text) in rows.iter().zip(texts.iter()) {
        column.extend_empty(row - column.len());
        column.push_clipped_bytes(cut(text, width));
        missing += usize::from(text.is_empty());
    }
    column.extend_empty(n_obs - column.len());
    Some((ColumnData::Str(column), missing))
}

/// The texts that `replace` puts into some rows of a `str#` variable.
pub(crate) struct NewTexts {
    rows: Vec<usize>,
    texts: Texts,
    /// The width the variable has to get first.
    pub(crate) wider: Option<u16>,
}

/// `replace oldvar = expr` for the `str#` variable `target`, in the rows of `selection` where
/// `condition` holds. `None` leaves the command to the row evaluator.
pub(crate) fn replace_text(
    session: &StataSession,
    target: usize,
    expr: &Expr,
    selection: &RowSelection,
    condition: Option<&Expr>,
    promote: bool,
) -> Option<NewTexts> {
    let ColumnData::Str(old) = session.dataset().variables()[target].data() else {
        return None;
    };
    // `target` is read in the row itself only, so that no row would see a new value of another.
    let text = BoundStrExpr::compile(expr, session, Some(target))?;
    let ctx = BoundEvalCtx::from_session(session);
    let mut rows = selected_rows(selection);
    if let Some(condition) = condition {
        let condition = BoundNumExpr::compile(condition, session, Some(target), false)?;
        rows = rows_where(&condition, &ctx, &rows);
    }
    let texts = Texts::compute(&text, &ctx, &rows, session.processors())?;
    let wider = promote && texts.longest > usize::from(old.width());
    Some(NewTexts {
        wider: wider.then_some(texts.longest as u16),
        rows,
        texts,
    })
}

impl NewTexts {
    /// Put the texts into the variable `target`: how many values changed, and how many of those
    /// to missing. Without a row the dataset stays as it is.
    pub(crate) fn store(
        &self,
        dataset: &mut StataDataset,
        target: usize,
    ) -> Result<(usize, usize), SessionError> {
        if self.rows.is_empty() {
            return Ok((0, 0));
        }
        let variable = &dataset.variables()[target];
        if let (Some(width), ColumnData::Str(old)) = (self.wider, variable.data()) {
            let (name, wide) = (variable.name.clone(), old.recast_width(width));
            dataset.replace_variable_data_unchecked_valid(&name, ColumnData::Str(wide))?;
        }
        let (mut changes, mut to_missing) = (0, 0);
        dataset.with_column_mut_and_refs(target, |_, column, _, _| {
            let ColumnData::Str(column) = column else {
                return;
            };
            for (&row, text) in self.rows.iter().zip(self.texts.iter()) {
                let text = cut(text, column.width());
                if text != column.bytes_at(row) {
                    column.set_bytes(row, text);
                    changes += 1;
                    to_missing += usize::from(text.is_empty());
                }
            }
        });
        dataset.finalize_column_mutation(target, true);
        Ok((changes, to_missing))
    }
}

/// The rows of `rows` where `condition` holds.
fn rows_where(condition: &BoundNumExpr, ctx: &BoundEvalCtx<'_>, rows: &[usize]) -> Vec<usize> {
    let prepared = condition.prepare_cols(ctx);
    let mut values = [0.0; FLAT_BLOCK_LEN];
    let mut found = Vec::new();
    for block in rows.chunks(FLAT_BLOCK_LEN) {
        let values = &mut values[..block.len()];
        condition.eval_rows_packed_prepared(&prepared, ctx, block, values);
        let holds = block.iter().zip(values).filter(|(_, value)| **value != 0.0);
        found.extend(holds.map(|(&row, _)| row));
    }
    found
}

fn selected_rows(selection: &RowSelection) -> Vec<usize> {
    let mut rows = Vec::with_capacity(selection.count());
    selection.for_each_row(|row| rows.push(row));
    rows
}

#[cfg(test)]
mod tests {
    use super::super::expr::{ByGroupContext, eval_expr, eval_numeric_bound, parse_expr};
    use super::*;

    /// Reproducible numbers below a bound.
    struct Random(u64);

    impl Random {
        fn below(&mut self, bound: usize) -> usize {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % bound as u64) as usize
        }

        fn pick<'t>(&mut self, from: &[&'t str]) -> &'t str {
            from[self.below(from.len())]
        }

        fn bytes(&mut self, alphabet: &[u8], longest: usize) -> Vec<u8> {
            (0..self.below(longest + 1))
                .map(|_| alphabet[self.below(alphabet.len())])
                .collect()
        }
    }

    /// Strings with blanks, accents, broken UTF-8 and numbers; a long column and a `strL` one with
    /// a zero byte; numbers with missing values and fractions; days in and out of range.
    fn session() -> StataSession {
        let mut session = StataSession::new(std::env::temp_dir());
        session
            .run_script(
                "clear\nset obs 90\n\
                 generate byte k = mod(_n, 7) - 3\nreplace k = .b in 12\n\
                 generate double x = (_n - 40) / 4\nreplace x = . in 5\nreplace x = .z in 6\n\
                 generate double day = (_n - 45) * 70000.3\n\
                 generate str1 a = char(96 + k)\n\
                 generate str20 s = \"id\" + string(_n)\n\
                 replace s = \"  two  Words \" + string(k) if mod(_n, 5) == 0\n\
                 replace s = \"\" if mod(_n, 11) == 0\n\
                 replace s = \"Zürich é\" if mod(_n, 13) == 0\n\
                 replace s = \"b\" + char(233) + \"d \" + char(195) if mod(_n, 17) == 0\n\
                 generate num = string(x)\nreplace num = \" -1.5d2 \" in 3\n\
                 generate when = string(mod(_n, 33)) + \"/\" + string(mod(_n, 14)) + \"/\" + string(1950 + _n)\n\
                 generate str60 lng = s + \" and \" + s + \" and more of it \" + num\n\
                 generate strL big = s + \"|\" + a\n\
                 mata: for (i = 1; i <= 90; i = i + 2) st_sstore(i, \"big\", \
                 st_sdata(i, \"a\") + st_sdata(i, \"s\") + char(0) + \"Zz 1\")\n\
                 scalar text = \"d1\"\n\
                 generate byte g = ceil(_n / 9)\n",
            )
            .expect("data");
        session
    }

    fn bits(n: StataNum) -> (u64, String) {
        let value = match n {
            StataNum::Finite(v) => v.to_bits(),
            StataNum::Missing(_) => 0,
        };
        (value, format!("{n:?}"))
    }

    /// Both ways to evaluate `source` give the same numbers; the fast one covers it.
    fn assert_same(session: &StataSession, source: &str) {
        let expr = parse_expr(source).unwrap_or_else(|err| panic!("{source}: {err:?}"));
        let fast = eval_numeric_bound(&expr, session)
            .unwrap_or_else(|| panic!("{source} is evaluated row by row"));
        let bound = BoundNumExpr::compile(&expr, session, None, false).expect("covered");
        let ctx = BoundEvalCtx::from_session(session);
        for (row, value) in fast.into_iter().enumerate() {
            let slow = eval_expr(&expr, session, Some(row))
                .and_then(|value| value.as_num())
                .unwrap_or_else(|err| panic!("{source}: {err:?}"));
            assert_eq!(bits(value), bits(slow), "{source} in row {row}");
            assert_eq!(bits(bound.at(&ctx, row)), bits(slow), "{source}, one row");
        }
    }

    const NUMBERS: &[&str] = &[
        "0",
        "1",
        "2",
        "3",
        "-1",
        "-2",
        "2.7",
        "-0.5",
        ".",
        ".a",
        "1e300",
        "-1e300",
        "5",
        "k",
        "x",
        "_n",
        "_N",
        "x[_n-1]",
        "k * 2 + 1",
        "strlen(s)",
        "strpos(s, \" \")",
        "cond(k > 0, 2, .)",
    ];

    fn string(random: &mut Random, depth: usize) -> String {
        let leaf = depth == 0 || random.below(4) == 0;
        if leaf {
            let leaves = [
                "s",
                "a",
                "num",
                "when",
                "lng",
                "big",
                "text",
                "\"\"",
                "\"id\"",
                "\"1\"",
                "\" \"",
                "\"é\"",
                "\"d\"",
                "\"Words\"",
            ];
            return random.pick(&leaves).to_string();
        }
        let [s, t, u] = [(); 3].map(|()| string(random, depth - 1));
        let [n, m] = [(); 2].map(|()| number(random, depth - 1));
        match random.below(12) {
            0 | 1 => format!("substr({s}, {n}, {m})"),
            2 => {
                let f = random.pick(&["lower", "upper", "strlower", "strupper", "proper"]);
                format!("{f}({s})")
            }
            3 => {
                let f = random.pick(&[
                    "trim", "strtrim", "ltrim", "strltrim", "rtrim", "strrtrim", "itrim",
                    "stritrim",
                ]);
                format!("{f}({s})")
            }
            4 => format!("word({s}, {n})"),
            5 => format!("subinstr({s}, {t}, {u}, {n})"),
            6 => format!("usubstr({s}, {n}, {m})"),
            7 => format!("string({n})"),
            8 => {
                let format = random.pick(&["%9.2f", "%-8.0g", "%td", "%05.0f", "%9s", "%12.0gc"]);
                format!("strofreal({n}, \"{format}\")")
            }
            9 => format!("cond({n}, {s}, {t})"),
            10 => format!("cond({n}, {s}, {t}, {u})"),
            _ => format!("({s} + {t} + {u})"),
        }
    }

    fn number(random: &mut Random, depth: usize) -> String {
        if depth == 0 || random.below(3) == 0 {
            return random.pick(NUMBERS).to_string();
        }
        let [s, t, u] = [(); 3].map(|()| string(random, depth - 1));
        let n = number(random, depth - 1);
        let op = random.pick(&["==", "!=", "<", "<=", ">", ">="]);
        match random.below(16) {
            0 => format!("strlen({s})"),
            1 => format!("ustrlen({s})"),
            2 => format!("wordcount({s})"),
            3 => format!("real({s})"),
            4 => {
                let f = random.pick(&["strpos", "index", "strrpos", "indexnot"]);
                format!("{f}({s}, {t})")
            }
            5 => {
                let pattern = random.pick(&["*", "?d*", "*1*", "*é", "??", "", "id1?", "*W?r*"]);
                format!("strmatch({s}, \"{pattern}\")")
            }
            6 => format!("strmatch({s}, {t})"),
            7 | 8 => format!("({s} {op} {t})"),
            9 => format!("inlist({s}, {t}, \"id1\", \"id2\", {u})"),
            10 => format!("inrange({s}, {t}, {u})"),
            11 => format!("missing({s}, {n}, {t}, s)"),
            12 => format!("date({s}, \"DMY\")"),
            13 => format!("cond({s} == {t}, {n}, 7)"),
            14 => format!("(strlen({s}) > {n} & {s} {op} {t})"),
            _ => format!("({n} + strlen({s}))"),
        }
    }

    #[test]
    fn numbers_from_strings_match_the_row_evaluator() {
        let mut session = session();
        for source in [
            "strlen(s)",
            "length(s) > 4",
            "substr(s, 1, 3) == \"id1\"",
            "substr(s, -2, 2) >= \"5\"",
            "\"id7\" == substr(s, 1, .)",
            "real(num)",
            "real(substr(s, 3, .))",
            "date(when, \"DMY\")",
            "daily(when, \"MDY\", 2020)",
            "date(when, \"DMY\", x)",
            "strmatch(s, \"id1*\")",
            "missing(substr(s, 3, 1))",
            "missing(x, lower(s), k, s)",
            "STRLEN(Lower(s))",
            "strlen(big)",
            "strlen(lower(big))",
            "strlen(strlower(big))",
            "strlen(trim(big)) + strlen(ltrim(big))",
            "strlen(s) + _n / _N",
        ] {
            assert_same(&session, source);
        }
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        for i in 0..1500 {
            if i == 1200 {
                // The last fifth in groups, where `_n`, `_N` and `x[_n-1]` are those of the group.
                let context = ByGroupContext::from_contiguous_keys(&session, &["g".to_string()])
                    .expect("groups");
                session.set_by_group_context(Some(context));
            }
            assert_same(&session, &number(&mut random, 3));
        }
    }

    #[test]
    fn functions_of_dates_match_the_row_evaluator() {
        let session = session();
        for f in [
            "year",
            "month",
            "day",
            "quarter",
            "week",
            "dow",
            "doy",
            "mofd",
            "qofd",
            "yofd",
            "wofd",
            "dofm",
            "dofq",
            "dofy",
            "dofc",
            "dofC",
            "dofw",
            "halfyear",
            "hh",
            "YEAR",
            "Mofd",
            "daysinmonth",
            "cofd",
            "isleapyear",
        ] {
            for x in [
                "day",
                "x",
                "x * 100",
                "day * 86400000",
                "_n",
                "k",
                "2936549 + k / 2",
                "-679350 + k / 2",
                "96479 + _n",
                "-22321 + k",
                "1e12 + k",
                "1e300",
                "real(num) + 1960",
            ] {
                assert_same(&session, &format!("{f}({x})"));
            }
        }
        for source in [
            "mdy(k + 3, x, 1990 + k)",
            "mdy(2, 29.5, 1890 + _n)",
            "mdy(k, 1, 1e300)",
            "ym(1960 + x, k + 3)",
            "yq(1960.5 + _n, k)",
            "yw(2000, _n)",
            "nextdow(day / 100, k)",
            "hms(k + 3, _n, x)",
            "mdyhms(k + 3, _n, 2000, 1, 2, x)",
            "year(date(when, \"DMY\")) == 1990 + k",
            "(dow(day) + 1) * month(day) + cond(year(day) > 2000, 1, k)",
        ] {
            assert_same(&session, source);
        }
    }

    #[test]
    fn everything_else_is_left_to_the_row_evaluator() {
        let session = session();
        for source in [
            "strlen(x)",
            "strlen(s, s)",
            "s == x",
            "x == s",
            "s + x == s",
            "inlist(s, \"a\", 1)",
            "inlist(s)",
            "inrange(s, \"a\", 1)",
            "real(x)",
            "strpos(s, 1)",
            "substr(s, 1) == \"a\"",
            "substr(s, \"1\", 1) == \"a\"",
            "cond(s, \"a\", \"b\") == \"a\"",
            "cond(x, \"a\", 1) == \"a\"",
            "strlen(s[_n - 1])",
            "strlen(nosuch)",
            "strlen(substr(s, runiform(), 1))",
            "strlen(substr(s, sum(x), 1))",
            "regexm(s, \"1\")",
            "string(x, s) == \"1\"",
            "year(s)",
            "year(x, x)",
            "mdy(1, 2)",
            "dofc(\"a\")",
            "DOFC(x)",
            "today()",
            "-s == s",
            "s * 2 == s",
        ] {
            let expr = parse_expr(source).unwrap_or_else(|err| panic!("{source}: {err:?}"));
            assert!(eval_numeric_bound(&expr, &session).is_none(), "{source}");
        }
        for source in ["s", "substr(s, 1, 2)", "s + a", "string(x)"] {
            let expr = parse_expr(source).expect("expression");
            assert!(eval_numeric_bound(&expr, &session).is_none(), "{source}");
            assert!(BoundStrExpr::compile(&expr, &session, None).is_some());
        }
    }

    #[test]
    fn columns_and_subscripts_are_listed() {
        let session = session();
        let col = |name: &str| session.dataset().variable_index(name).expect("column");
        let expr = parse_expr("strlen(substr(s, k[_n+1], x)) + mofd(day)").expect("expression");
        let bound = BoundNumExpr::compile(&expr, &session, None, false).expect("covered");
        for name in ["s", "k", "x", "day"] {
            assert!(bound.references_col(col(name)), "{name}");
            assert_eq!(bound.has_subscript_on(col(name)), name == "k", "{name}");
        }
        assert!(!bound.references_col(col("a")));
        assert!(BoundNumExpr::compile(&expr, &session, Some(col("k")), false).is_none());
        assert!(BoundNumExpr::compile(&expr, &session, Some(col("x")), false).is_some());
    }

    /// A condition is kept between the passes of a loop while its column becomes a `strL`, whose
    /// zero bytes `substr()` and `strlen()` treat differently.
    #[test]
    fn a_kept_condition_reads_a_column_that_became_strl() {
        let mut session = session();
        session
            .run_script(
                "clear\nset obs 5\ngenerate s = \"ab\" + string(_n)\n\
                 forvalues i = 1/3 {\n\
                 count if strlen(s) > 3\nlocal n`i' = r(N)\n\
                 count if strlen(substr(s, 2, 9)) > 2\nlocal m`i' = r(N)\n\
                 replace s = s + \"x\" * 2100 if _n > `i'\n\
                 mata: st_sstore(4, \"s\", \"ab\" + char(0) + \"xyz\")\n}\n",
            )
            .expect("loop");
        let counts = ["n1", "n2", "n3", "m1", "m2", "m3"].map(|n| session.local_macro(n));
        assert_eq!(counts, ["0", "4", "4", "0", "3", "3"].map(Some));
    }

    /// The functions of bytes against their plainest forms.
    #[test]
    fn functions_of_bytes_match_their_definitions() {
        use crate::commands::wildcard_match;
        let mut random = Random(0x2545_F491_4F6C_DD1D);
        let whole = |n: i64| StataNum::Finite(n as f64);
        for _ in 0..60_000 {
            let s = random.bytes(b" aAb \xc3\xa9\0", 9);
            let t = random.bytes(b"a b\xc3\xa9", 3);
            let u = random.bytes(b"xy", 3);
            let (n, m) = (random.below(9) as i64 - 4, random.below(7) as i64 - 1);

            let places = (0..=s.len()).filter(|&at| !t.is_empty() && s[at..].starts_with(&t));
            let places: Vec<usize> = places.collect();
            if t.is_empty() {
                assert_eq!(strpos(&s, &t), usize::from(!s.is_empty()));
                assert_eq!(strrpos(&s, &t), s.len());
            } else {
                assert_eq!(strpos(&s, &t), places.first().map_or(0, |at| at + 1));
                assert_eq!(strrpos(&s, &t), places.last().map_or(0, |at| at + 1));
            }

            let (mut out, mut at, mut replaced) = (Vec::new(), 0, 0);
            while at < s.len() {
                if replaced < m && places.contains(&at) {
                    out.extend_from_slice(&u);
                    at += t.len();
                    replaced += 1;
                } else {
                    out.push(s[at]);
                    at += 1;
                }
            }
            assert_eq!(subinstr_bytes(&s, &t, &u, whole(m)), out, "{s:?} {t:?} {m}");

            let words: Vec<&[u8]> = s.split(|&b| b == b' ').filter(|w| !w.is_empty()).collect();
            let index = if n > 0 { n - 1 } else { words.len() as i64 + n };
            let expected = match usize::try_from(index) {
                Ok(index) if n != 0 => words.get(index).copied().unwrap_or_default(),
                _ => &[],
            };
            assert_eq!(&s[word(&s, whole(n))], expected, "{s:?} {n}");
            assert_eq!(word_count(&s), words.len());

            let start = if n > 0 {
                n - 1
            } else if n < 0 {
                s.len() as i64 + n
            } else {
                0
            };
            let expected: Vec<u8> = (start..start + m.max(0))
                .filter(|_| start >= 0)
                .filter_map(|at| s.get(at as usize).copied())
                .collect();
            assert_eq!(s[substr(&s, whole(n), whole(m))], expected, "{s:?} {n} {m}");

            let text = String::from_utf8_lossy(&s);
            let chars: Vec<char> = text.chars().collect();
            let start = if n > 0 { n - 1 } else { chars.len() as i64 + n };
            let expected: String = (start..start + m.max(0))
                .filter(|_| n != 0 && start >= 0)
                .filter_map(|at| chars.get(at as usize))
                .collect();
            assert_eq!(text[usubstr(&text, whole(n), whole(m))], expected);

            let pattern = random.bytes(b"*?a b\xc3\xa9", 5);
            assert_eq!(
                strmatch(&s, &pattern),
                wildcard_match(&String::from_utf8_lossy(&pattern), &text),
                "{s:?} {pattern:?}"
            );

            let inner = trim(&s, true, true);
            let mut squeezed = s[..inner.start].to_vec();
            for at in inner.clone() {
                if s[at] != b' ' || s[at - 1] != b' ' {
                    squeezed.push(s[at]);
                }
            }
            squeezed.extend_from_slice(&s[inner.end..]);
            let mut in_place = s.clone();
            let len = squeeze_blanks(&mut in_place);
            assert_eq!(in_place[..len], squeezed, "{s:?}");
        }
        let missing = StataNum::Missing(StataMissing::Dot);
        assert_eq!(substr(b"abc", missing, whole(1)), 0..0);
        assert_eq!(substr(b"abc", whole(2), missing), 1..3);
        assert_eq!(subinstr_bytes(b"aaa", b"a", b"bb", missing), b"bbbbbb");
        assert_eq!(usubstr("aéb", whole(2), missing), 1..4);
        assert_eq!(word(b"a b", missing), 0..0);
        let mut text = *b"o'neil and mc-DONALD 2nd";
        proper(&mut text);
        assert_eq!(&text, b"O'Neil And Mc-Donald 2Nd");
    }

    fn row_text(session: &StataSession, expr: &Expr, row: usize) -> Vec<u8> {
        let value = eval_expr(expr, session, Some(row)).expect("text");
        value.as_bytes_if_string().expect("text").to_vec()
    }

    /// Whole columns against one row at a time.
    #[test]
    fn string_columns_match_the_row_evaluator() {
        let mut session = session();
        let mut random = Random(0xD1B5_4A32_D192_ED03);
        let n_obs = session.dataset().n_obs();
        let targets = ["s", "a", "num", "lng"]
            .map(|name| session.dataset().variable_index(name).expect("column"));
        let (mut generated, mut replaced) = (0, 0);
        for i in 0..1200 {
            if i == 900 {
                let context = ByGroupContext::from_contiguous_keys(&session, &["g".to_string()])
                    .expect("groups");
                session.set_by_group_context(Some(context));
            }
            let source = string(&mut random, 3);
            let expr = parse_expr(&source).expect("expression");
            let selection = match random.below(4) {
                0 => RowSelection::All(n_obs),
                1 => RowSelection::Range(random.below(40), 41 + random.below(50)),
                2 => RowSelection::Mask((0..n_obs).map(|_| random.below(3) == 0).collect()),
                _ => RowSelection::Vec((0..n_obs).filter(|_| random.below(5) == 0).collect()),
            };
            let rows = selected_rows(&selection);
            let expected: Vec<_> = rows.iter().map(|&r| row_text(&session, &expr, r)).collect();
            let needs_strl = expected.iter().any(|s| s.len() > 2045 || s.contains(&0));

            let explicit = match random.below(4) {
                0 => Some(StataStorageType::Str(1 + random.below(9) as u16)),
                1 => Some(StataStorageType::Str(200)),
                _ => None,
            };
            let made = generate_text(&session, &expr, explicit, &selection);
            assert_eq!(made.is_none(), needs_strl || rows.is_empty(), "{source}");
            if let Some((column, missing)) = made {
                generated += 1;
                let longest = expected.iter().map(Vec::len).max().unwrap_or(0).max(1);
                let storage = explicit.unwrap_or(StataStorageType::Str(longest as u16));
                assert_eq!(column.storage_type(), storage, "{source}");
                let mut want = vec![Vec::new(); n_obs];
                for (&row, text) in rows.iter().zip(&expected) {
                    want[row] = cut(text, column_width(&column)).to_vec();
                }
                for (row, want) in want.iter().enumerate() {
                    assert_eq!(col_str_bytes(&column, row), want, "{source} in row {row}");
                }
                let empty = want.iter().filter(|s| s.is_empty()).count();
                assert_eq!(missing, empty, "{source}");
                column.validate().expect("a valid column");
            }

            let target = targets[random.below(targets.len())];
            let promote = random.below(3) > 0;
            let (condition, active): (_, Vec<bool>) = if random.below(2) == 0 {
                (None, vec![true; rows.len()])
            } else {
                let condition = parse_expr(&number(&mut random, 1)).expect("condition");
                let truth = |&row: &usize| {
                    let value = eval_expr(&condition, &session, Some(row)).expect("condition");
                    value.as_num().expect("condition").is_truthy()
                };
                let active = rows.iter().map(truth).collect();
                (Some(condition), active)
            };
            let new = replace_text(
                &session,
                target,
                &expr,
                &selection,
                condition.as_ref(),
                promote,
            );
            let mut dataset = session.dataset().clone();
            let old = session.dataset().variables()[target].data();
            let changed: Vec<_> = rows
                .iter()
                .zip(&expected)
                .zip(active)
                .filter_map(|(row, active)| active.then_some(row))
                .collect();
            let needs_strl = changed
                .iter()
                .any(|(_, s)| s.len() > 2045 || s.contains(&0));
            assert_eq!(new.is_none(), needs_strl, "{source}");
            let Some(new) = new else { continue };
            replaced += 1;
            let longest = changed.iter().map(|(_, s)| s.len()).max().unwrap_or(0);
            let width = match promote {
                true => column_width(old).max(longest as u16),
                false => column_width(old),
            };
            let counts = new.store(&mut dataset, target).expect("stored");
            assert!(!changed.is_empty() || dataset == *session.dataset());
            let new = dataset.variables()[target].data();
            assert_eq!(column_width(new), width, "{source}");
            let mut want: Vec<_> = (0..n_obs).map(|r| col_str_bytes(old, r).to_vec()).collect();
            let (mut changes, mut to_missing) = (0, 0);
            for (&row, text) in changed {
                let text = cut(text, width).to_vec();
                changes += usize::from(text != want[row]);
                to_missing += usize::from(text != want[row] && text.is_empty());
                want[row] = text;
            }
            for (row, want) in want.iter().enumerate() {
                assert_eq!(col_str_bytes(new, row), want, "{source} in row {row}");
            }
            assert_eq!(counts, (changes, to_missing), "{source}");
            new.validate().expect("a valid column");
        }
        assert!(generated > 600 && replaced > 400, "{generated} {replaced}");
    }

    fn column_width(column: &ColumnData) -> u16 {
        match column.storage_type() {
            StataStorageType::Str(width) => width,
            other => panic!("{other} is not a str#"),
        }
    }

    /// `replace` reads other rows of its own variable one after the other, and a numeric type or
    /// a `strL` asked for by name is not a `str#`.
    #[test]
    fn some_string_columns_are_left_to_the_row_evaluator() {
        let session = session();
        let column = |name: &str| session.dataset().variable_index(name).expect("column");
        let all = RowSelection::All(session.dataset().n_obs());
        let parse = |source: &str| parse_expr(source).expect("expression");
        for storage in [StataStorageType::StrL, StataStorageType::Byte] {
            assert!(generate_text(&session, &parse("s"), Some(storage), &all).is_none());
        }
        for source in ["x", "s[_n-1]", "s + x", "regexr(s, \"1\", \"\")", "nosuch"] {
            assert!(generate_text(&session, &parse(source), None, &all).is_none());
            assert!(
                replace_text(&session, column("s"), &parse(source), &all, None, true).is_none()
            );
        }
        for target in ["big", "x"] {
            let target = column(target);
            assert!(replace_text(&session, target, &parse("s"), &all, None, true).is_none());
        }
        let condition = parse("s[_n-1] == \"id1\"");
        let new = replace_text(
            &session,
            column("s"),
            &parse("a"),
            &all,
            Some(&condition),
            true,
        );
        assert!(new.is_none());
    }

    /// Many rows in chunks, by one thread and by several.
    #[test]
    fn long_string_columns_do_not_depend_on_the_threads() {
        let mut session = StataSession::new(std::env::temp_dir());
        session
            .run_script(
                "set processors 1\nset obs 40000\ngenerate s = \"id\" + string(mod(_n * 7919, 5003))\n\
                 replace s = \"\" if mod(_n, 9) == 0",
            )
            .expect("data");
        let expr = parse_expr("upper(s) + substr(\"abcdefgh\", 1, mod(_n, 9))").expect("text");
        let all = RowSelection::All(40_000);
        let (one, missing) = generate_text(&session, &expr, None, &all).expect("covered");
        for row in (0..40_000).step_by(97) {
            assert_eq!(col_str_bytes(&one, row), row_text(&session, &expr, row));
        }
        session
            .run_script("capture set processors 4")
            .expect("threads");
        let four = generate_text(&session, &expr, None, &all).expect("covered");
        assert!(four == (one, missing));
    }
}
