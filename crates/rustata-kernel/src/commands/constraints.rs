//! Linear constraints: `constraint define|drop|dir|list|get|free`, `` `: constraint #' ``, and
//! `makecns`, which turns defined constraints into the `e(Cns)` matrix of the active estimation
//! results.
//!
//! Every observable (numbering rules, `r()` contents, constraint normal form, auto-constraint
//! rows for omitted / base coefficients, which malformed constraints are dropped from
//! `r(clist)`) was established by black-box differential execution against StataNow/SE 19.5
//! (`crates/rustata-stata-test/tests/mata_lang_parity/ado_spine_parity.rs`).

use crate::commands::{parse_options, split_options};
use crate::dataset::StataNum;
use crate::session::{MatrixCell, SessionError, StataMatrix, StataScalar, StataSession};

/// Highest constraint number `constraint define` accepts.
const MAX_CONSTRAINT: u32 = 2000;
/// `constraint free` searches downwards from here.
const MAX_FREE: u32 = 1999;

/// Whether `cmd_lower` is a constraint command implemented by [`exec`].
#[must_use]
pub(crate) fn handles(cmd_lower: &str) -> bool {
    is_constraint_word(cmd_lower) || cmd_lower == "makecns"
}

fn is_constraint_word(word: &str) -> bool {
    word.len() >= 4 && "constraint".starts_with(word)
}

/// Run `constraint ...` or `makecns ...`.
pub(crate) fn exec(
    session: &mut StataSession,
    cmd_lower: &str,
    rest: &str,
) -> Result<(), SessionError> {
    if cmd_lower == "makecns" {
        exec_makecns(session, rest)
    } else {
        exec_constraint(session, rest)
    }
}

fn opt_err(msg: impl Into<String>) -> SessionError {
    SessionError::runtime(198, msg)
}

fn constraints(session: &StataSession) -> &Vec<(u32, String)> {
    &session.ado_spine().constraints
}

fn constraint_text(session: &StataSession, n: u32) -> Option<&str> {
    constraints(session)
        .iter()
        .find(|(k, _)| *k == n)
        .map(|(_, t)| t.as_str())
}

/// Parse a constraint number (`1..=2000`).
fn parse_number(word: &str) -> Result<u32, SessionError> {
    word.parse::<u32>()
        .ok()
        .filter(|n| (1..=MAX_CONSTRAINT).contains(n))
        .ok_or_else(|| opt_err(format!("{word} invalid constraint number")))
}

/// Expand a constraint numlist (`1 3`, `1-3`, `1/2`) to numbers, in the order given.
fn parse_clist(text: &str) -> Result<Vec<u32>, SessionError> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    // `1-3` is a range in a constraint list.
    let text = regex::Regex::new(r"(\d+)\s*-\s*(\d+)")
        .expect("valid regex")
        .replace_all(text, "$1/$2");
    crate::runtime::ado_loader::expand_numlist(&text)?
        .into_iter()
        .map(|v| {
            if v.fract() == 0.0 && v >= 1.0 && v <= f64::from(MAX_CONSTRAINT) {
                Ok(v as u32)
            } else {
                Err(opt_err(format!("{v} invalid constraint number")))
            }
        })
        .collect()
}

fn exec_constraint(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let rest = rest.trim();
    let end = rest
        .find(|c: char| c.is_whitespace() || c == ',')
        .unwrap_or(rest.len());
    let (sub, args) = (&rest[..end], rest[end..].trim());
    let lower = sub.to_ascii_lowercase();
    match lower.as_str() {
        "def" | "defi" | "defin" | "define" => {
            let end = args.find(char::is_whitespace).unwrap_or(args.len());
            define(session, &args[..end], &args[end..])
        }
        "drop" => {
            if args == "_all" {
                session.ado_spine_mut().constraints.clear();
                return Ok(());
            }
            for n in parse_clist(args)? {
                session.ado_spine_mut().constraints.retain(|(k, _)| *k != n);
            }
            Ok(())
        }
        "dir" | "l" | "li" | "lis" | "list" => {
            let wanted = if args.is_empty() || args == "_all" {
                None
            } else {
                Some(parse_clist(args)?)
            };
            let mut list: Vec<(u32, String)> = constraints(session).clone();
            list.sort_by_key(|(k, _)| *k);
            for (k, text) in list {
                if wanted.as_ref().is_none_or(|w| w.contains(&k)) {
                    session.write_output_line(&format!("{k:>6}:  {text}"));
                }
            }
            Ok(())
        }
        "get" => {
            let n = parse_number(args)?;
            let text = constraint_text(session, n).map(str::to_string);
            let r = session.r_returns_mut();
            r.clear();
            r.set_scalar(
                "defined",
                StataScalar::from_f64(if text.is_some() { 1.0 } else { 0.0 }),
            );
            if let Some(text) = text {
                r.set_macro("contents", text);
            }
            Ok(())
        }
        "free" => {
            let used: Vec<u32> = constraints(session).iter().map(|(k, _)| *k).collect();
            let free = (1..=MAX_FREE).rev().find(|n| !used.contains(n));
            let Some(free) = free else {
                return Err(SessionError::runtime(412, "no free constraints"));
            };
            let r = session.r_returns_mut();
            r.clear();
            r.set_macro("free", free.to_string());
            Ok(())
        }
        _ => define(session, sub, args),
    }
}

/// `constraint [define] # text`: (re)define constraint `#` (most recently defined listed
/// first by `` `: constraint dir' ``).
fn define(session: &mut StataSession, number: &str, text: &str) -> Result<(), SessionError> {
    let n = parse_number(number.trim())?;
    let text = text.trim();
    if text.is_empty() {
        return Ok(());
    }
    let store = &mut session.ado_spine_mut().constraints;
    store.retain(|(k, _)| *k != n);
    store.push((n, text.to_string()));
    Ok(())
}

/// `` `: constraint #' `` (the text, empty when undefined) and `` `: constraint dir' `` (the
/// defined numbers, most recently defined first).
pub(crate) fn ext_constraint(session: &StataSession, rest: &str) -> Result<String, SessionError> {
    let arg = rest.trim();
    if arg == "dir" {
        return Ok(constraints(session)
            .iter()
            .rev()
            .map(|(k, _)| k.to_string())
            .collect::<Vec<_>>()
            .join(" "));
    }
    let n = parse_number(arg)?;
    Ok(constraint_text(session, n).unwrap_or_default().to_string())
}

// =============================================================================================
// makecns
// =============================================================================================

/// One coefficient column of `e(b)`.
struct Column {
    eq: String,
    /// The column name with factor-variable `b` / `o` / `n` flags removed (`0b.g` -> `0.g`,
    /// `o.x1` -> `x1`).
    plain: String,
    /// Omitted (`o.`) or base (`b.`) coefficient: constrained to zero automatically.
    auto_zero: bool,
}

/// The term without its `o.` and `b.` flags, and whether it is zero: that takes a flag on every part.
fn strip_flags(term: &str) -> (String, bool) {
    let mut auto = true;
    let parts: Vec<String> = term
        .split('#')
        .map(|part| match part.split_once('.') {
            Some((ops, var)) => {
                let digits: String = ops.chars().filter(char::is_ascii_digit).collect();
                let flags: String = ops.chars().filter(|c| !c.is_ascii_digit()).collect();
                auto &= flags.contains('o') || flags.contains('b') && !flags.contains("bn");
                let kept: String = flags
                    .chars()
                    .filter(|c| !matches!(c, 'o' | 'b' | 'n'))
                    .collect();
                let prefix = format!("{kept}{digits}");
                if prefix.is_empty() {
                    var.to_string()
                } else {
                    format!("{prefix}.{var}")
                }
            }
            None => {
                auto = false;
                part.to_string()
            }
        })
        .collect();
    (parts.join("#"), auto)
}

/// A linear form `sum coef_j * b_j + constant`.
#[derive(Clone)]
struct Linear {
    coefs: Vec<f64>,
    constant: f64,
}

impl Linear {
    fn constant(k: usize, c: f64) -> Self {
        Self {
            coefs: vec![0.0; k],
            constant: c,
        }
    }
    fn is_constant(&self) -> bool {
        self.coefs.iter().all(|c| *c == 0.0)
    }
    fn scale(mut self, s: f64) -> Self {
        for c in &mut self.coefs {
            *c *= s;
        }
        self.constant *= s;
        self
    }
    fn add(mut self, other: &Self, sign: f64) -> Self {
        for (c, o) in self.coefs.iter_mut().zip(&other.coefs) {
            *c += sign * o;
        }
        self.constant += sign * other.constant;
        self
    }
}

/// Why a constraint produced no row.
enum CnsFailure {
    /// Unknown coefficient or nonlinear: dropped from `r(clist)`.
    Dropped,
    /// Malformed: kept in `r(clist)` without a row.
    Kept,
}

/// How a name with a slash is read, by `c(version)` and `c(userversion)` (black-box Stata 19.5).
#[derive(Clone, Copy)]
pub(crate) struct SlashNames {
    /// `_b[/name]` and `/:name` find the free parameter `name`.
    free: bool,
    /// If there is none, they find the constant of equation `name`.
    constant: bool,
    /// `/name` does the same, and otherwise finds nothing.
    pub(crate) bare: bool,
}

impl SlashNames {
    pub(crate) fn of(session: &StataSession) -> Self {
        let is_old = session.version_num() < 15.0;
        let bare = session.user_version_num() >= 15.0;
        Self {
            free: !is_old || bare,
            constant: is_old || bare,
            bare,
        }
    }

    /// The position of `/name`, where `at` gives that of a coefficient by equation and name.
    pub(crate) fn find(
        self,
        name: &str,
        at: impl Fn(&str, &str) -> Option<usize>,
    ) -> Option<usize> {
        let free = self.free.then(|| at("/", name)).flatten();
        free.or_else(|| self.constant.then(|| at(name, "_cons")).flatten())
    }
}

struct CnsParser<'a> {
    text: &'a [u8],
    src: &'a str,
    pos: usize,
    columns: &'a [Column],
    slash: SlashNames,
}

impl CnsParser<'_> {
    fn skip_ws(&mut self) {
        while self.pos < self.text.len() && self.text[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }
    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.text.get(self.pos).copied()
    }

    fn expr(&mut self) -> Result<Linear, CnsFailure> {
        let mut acc = self.term()?;
        while let Some(op @ (b'+' | b'-')) = self.peek() {
            self.pos += 1;
            let rhs = self.term()?;
            acc = acc.add(&rhs, if op == b'+' { 1.0 } else { -1.0 });
        }
        Ok(acc)
    }

    fn term(&mut self) -> Result<Linear, CnsFailure> {
        let mut acc = self.unary()?;
        while let Some(op @ (b'*' | b'/')) = self.peek() {
            self.pos += 1;
            let rhs = self.unary()?;
            acc = if op == b'*' {
                if rhs.is_constant() {
                    acc.scale(rhs.constant)
                } else if acc.is_constant() {
                    rhs.scale(acc.constant)
                } else {
                    return Err(CnsFailure::Dropped);
                }
            } else if rhs.is_constant() && rhs.constant != 0.0 {
                acc.scale(1.0 / rhs.constant)
            } else {
                return Err(CnsFailure::Dropped);
            };
        }
        Ok(acc)
    }

    fn unary(&mut self) -> Result<Linear, CnsFailure> {
        match self.peek() {
            Some(b'-') => {
                self.pos += 1;
                Ok(self.unary()?.scale(-1.0))
            }
            Some(b'+') => {
                self.pos += 1;
                self.unary()
            }
            _ => self.primary(),
        }
    }

    fn primary(&mut self) -> Result<Linear, CnsFailure> {
        let k = self.columns.len();
        match self.peek() {
            None => Err(CnsFailure::Kept),
            Some(b'(') => {
                self.pos += 1;
                let inner = self.expr()?;
                if self.peek() != Some(b')') {
                    return Err(CnsFailure::Kept);
                }
                self.pos += 1;
                Ok(inner)
            }
            Some(c) if c.is_ascii_digit() || c == b'.' => {
                let start = self.pos;
                let mut end = start;
                while end < self.text.len()
                    && (self.text[end].is_ascii_alphanumeric()
                        || matches!(self.text[end], b'.' | b'_' | b'#'))
                {
                    if matches!(self.text[end], b'e' | b'E')
                        && end + 1 < self.text.len()
                        && matches!(self.text[end + 1], b'+' | b'-')
                    {
                        end += 1;
                    }
                    end += 1;
                }
                let token = &self.src[start..end];
                self.pos = end;
                if let Ok(v) = token.parse::<f64>() {
                    return Ok(Linear::constant(k, v));
                }
                // A factor-variable coefficient name (`2.g`, `1.g#c.x`).
                self.coef(None, token)
            }
            Some(b'[') => {
                let close = self.src[self.pos..].find(']').ok_or(CnsFailure::Kept)? + self.pos;
                let eq = self.src[self.pos + 1..close].trim().to_string();
                self.pos = close + 1;
                let name = self.name_token();
                let name = match name.strip_prefix("_b[") {
                    Some(_) => return Err(CnsFailure::Kept),
                    None => name,
                };
                if name == "_b" {
                    return Err(CnsFailure::Kept);
                }
                self.coef(Some(&eq), &name)
            }
            Some(b'/') => {
                self.pos += 1;
                let name = self.name_token();
                if name.is_empty() {
                    return Err(CnsFailure::Kept);
                }
                if !self.slash.bare {
                    return Err(CnsFailure::Dropped);
                }
                self.coef(None, &format!("/{name}"))
            }
            Some(c) if c.is_ascii_alphabetic() || c == b'_' => {
                let name = self.name_token();
                if name == "_b" && self.text.get(self.pos) == Some(&b'[') {
                    let close = self.src[self.pos..].find(']').ok_or(CnsFailure::Kept)? + self.pos;
                    let inner = self.src[self.pos + 1..close].trim().to_string();
                    self.pos = close + 1;
                    return match inner.split_once(':') {
                        Some((eq, n)) => self.coef(Some(eq.trim()), n.trim()),
                        None => self.coef(None, &inner),
                    };
                }
                self.coef(None, &name)
            }
            Some(_) => Err(CnsFailure::Kept),
        }
    }

    fn name_token(&mut self) -> String {
        self.skip_ws();
        let start = self.pos;
        while self.pos < self.text.len()
            && (self.text[self.pos].is_ascii_alphanumeric()
                || matches!(self.text[self.pos], b'_' | b'.' | b'#'))
        {
            self.pos += 1;
        }
        self.src[start..self.pos].to_string()
    }

    fn coef(&self, eq: Option<&str>, name: &str) -> Result<Linear, CnsFailure> {
        let at = |eq: &str, name: &str| {
            let mut columns = self.columns.iter();
            columns.position(|c| c.eq == eq && c.plain == name)
        };
        let (plain, _) = strip_flags(name);
        let idx = match (eq, plain.strip_prefix('/')) {
            (Some(eq), _) => at(eq, &plain),
            (None, Some(parm)) => self.slash.find(parm, at),
            (None, None) => at(self.columns.first().map_or("", |c| &c.eq), &plain),
        };
        let idx = idx.ok_or(CnsFailure::Dropped)?;
        let mut lin = Linear::constant(self.columns.len(), 0.0);
        lin.coefs[idx] = 1.0;
        Ok(lin)
    }
}

/// Parse one constraint `lhs = rhs` into a row `(coefs, rhs)`.
fn parse_constraint(
    text: &str,
    columns: &[Column],
    slash: SlashNames,
) -> Result<(Vec<f64>, f64), CnsFailure> {
    let mut sides: Vec<&str> = text.split('=').collect();
    // Black-box Stata 19.5: a constraint without `=` restricts its linear form to zero
    // (`constraint 1 x1` is `x1 = 0`, as boottest writes its null hypotheses).
    if sides.len() == 1 {
        sides.push("0");
    }
    if sides.len() != 2 {
        return Err(CnsFailure::Kept);
    }
    let side = |s: &str| -> Result<Linear, CnsFailure> {
        let mut p = CnsParser {
            text: s.as_bytes(),
            src: s,
            pos: 0,
            columns,
            slash,
        };
        let lin = p.expr()?;
        if p.peek().is_some() {
            return Err(CnsFailure::Kept);
        }
        Ok(lin)
    };
    let lhs = side(sides[0])?;
    let rhs = side(sides[1])?;
    let diff = lhs.add(&rhs, -1.0);
    if diff.is_constant() {
        return Err(CnsFailure::Kept);
    }
    // `+ 0.0` normalizes a negated zero constant to Stata's 0.
    Ok((diff.coefs.clone(), -diff.constant + 0.0))
}

/// A number as Stata writes it in a constraint's normal form (`%18.0g`, no leading zero).
fn cns_number(v: f64) -> String {
    let v = if v == 0.0 { 0.0 } else { v };
    crate::runtime::expr_ext::format_display(StataNum::Finite(v), "%18.0g")
        .map_or_else(|| v.to_string(), |s| s.trim().to_string())
}

/// The normal form of a constraint row (`2*x1 - .5*x2 = 3`).
fn cns_text(coefs: &[f64], rhs: f64, columns: &[Column], multi_eq: bool) -> String {
    let mut out = String::new();
    for (j, &c) in coefs.iter().enumerate() {
        if c == 0.0 {
            continue;
        }
        let col = &columns[j];
        let name = if multi_eq {
            format!("[{}]{}", col.eq, col.plain)
        } else {
            col.plain.clone()
        };
        let mag = c.abs();
        let term = if mag == 1.0 {
            name
        } else {
            format!("{}*{name}", cns_number(mag))
        };
        if out.is_empty() {
            if c < 0.0 {
                out.push_str("- ");
            }
        } else {
            out.push_str(if c < 0.0 { " - " } else { " + " });
        }
        out.push_str(&term);
    }
    format!("{out} = {}", cns_number(rhs))
}

/// `makecns [clist] [, r displaycns nocnsnotes]`: build `e(Cns)` from the listed constraints
/// (automatic zero rows for omitted / base coefficients first). Saves `r(clist)` (the usable
/// constraint numbers), `r(k_autoCns)`, and with `r` also `r(k)` and `r(cns#)`.
fn exec_makecns(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (main, opts) = split_options(rest);
    let mut want_r = false;
    let mut display = false;
    for opt in parse_options(opts)? {
        match opt.name.to_ascii_lowercase().as_str() {
            "r" => want_r = true,
            "displaycns" => display = true,
            "nocnsnotes" => {}
            other => return Err(opt_err(format!("option {other} not allowed"))),
        }
    }
    let clist = parse_clist(main)?;
    let Some(b) = session.e_returns().get_matrix("b").cloned() else {
        return Err(SessionError::runtime(301, "last estimates not found"));
    };
    let columns: Vec<Column> = b
        .col_stripes
        .iter()
        .map(|(eq, name)| {
            let (plain, auto_zero) = strip_flags(name);
            let eq = if eq == "_" { String::new() } else { eq.clone() };
            Column {
                eq,
                plain,
                auto_zero,
            }
        })
        .collect();
    let multi_eq = columns.iter().any(|c| !c.eq.is_empty());
    let k = columns.len();

    let mut kept: Vec<u32> = Vec::new();
    let mut user_rows: Vec<(Vec<f64>, f64, u32)> = Vec::new();
    let mut malformed = false;
    let requested = !clist.is_empty();
    for n in clist {
        let Some(text) = constraint_text(session, n).map(str::to_string) else {
            kept.push(n);
            continue;
        };
        match parse_constraint(&text, &columns, SlashNames::of(session)) {
            Ok((coefs, rhs)) => {
                kept.push(n);
                user_rows.push((coefs, rhs, n));
            }
            Err(CnsFailure::Kept) => {
                malformed = true;
                kept.push(n);
            }
            Err(CnsFailure::Dropped) => {
                session.write_output_line(&format!("note: constraint number {n} caused error"));
            }
        }
    }
    let auto_rows: Vec<usize> = columns
        .iter()
        .enumerate()
        .filter(|(_, c)| c.auto_zero)
        .map(|(j, _)| j)
        .collect();
    let k_auto = auto_rows.len();
    let texts: Vec<String> = user_rows
        .iter()
        .map(|(coefs, rhs, _)| cns_text(coefs, *rhs, &columns, multi_eq))
        .collect();

    if !user_rows.is_empty() {
        let n_rows = k_auto + user_rows.len();
        let mut values = Vec::with_capacity(n_rows * (k + 1));
        for &j in &auto_rows {
            for col in 0..k {
                values.push(MatrixCell::Finite(if col == j { 1.0 } else { 0.0 }));
            }
            values.push(MatrixCell::Finite(0.0));
        }
        for (coefs, rhs, _) in &user_rows {
            values.extend(coefs.iter().map(|c| MatrixCell::Finite(*c)));
            values.push(MatrixCell::Finite(*rhs));
        }
        let mut col_stripes = b.col_stripes.clone();
        col_stripes.push(if multi_eq {
            ("_Cns".to_string(), "_r".to_string())
        } else {
            (String::new(), "_r".to_string())
        });
        let cns = StataMatrix {
            rows: n_rows,
            cols: k + 1,
            row_stripes: (1..=n_rows)
                .map(|i| (String::new(), format!("r{i}")))
                .collect(),
            col_stripes,
            values,
        };
        let e = session.e_returns_mut();
        e.set_matrix("Cns", cns);
        if k_auto > 0 {
            e.set_scalar("k_autoCns", StataScalar::from_f64(k_auto as f64));
        }
    } else if requested && !malformed {
        // Black-box verified: a clist whose constraints are all undefined, nonlinear, or name
        // unknown coefficients removes a previously posted `e(Cns)`; an empty clist with no
        // constraints defined, or a malformed constraint, leaves it in place.
        session.e_returns_mut().matrices.remove("Cns");
    }
    if display {
        for ((_, _, n), text) in user_rows.iter().zip(&texts) {
            session.write_output_line(&format!(" ({n})  {text}"));
        }
    }
    let r = session.r_returns_mut();
    r.clear();
    r.set_macro(
        "clist",
        kept.iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(" "),
    );
    r.set_scalar("k_autoCns", StataScalar::from_f64(k_auto as f64));
    if want_r {
        r.set_scalar("k", StataScalar::from_f64(user_rows.len() as f64));
        for (i, text) in texts.into_iter().enumerate() {
            r.set_macro(format!("cns{}", i + 1), text);
        }
    }
    Ok(())
}

/// Build a Stata constraint matrix `Cns` (`n_rows x (k + 1)`) for the given constraint numlist
/// `clist_raw` against coefficient column stripes `col_stripes` (including automatic zero rows
/// for omitted/base coefficients when user constraints are present), along with diagnostic notes
/// for undefined or invalid constraints.
#[allow(clippy::type_complexity)]
pub(crate) fn build_cns_matrix(
    session: &StataSession,
    clist_raw: &str,
    col_stripes: &[(String, String)],
) -> Result<(Option<(StataMatrix, usize)>, Vec<String>), SessionError> {
    let clist = parse_clist(clist_raw)?;
    if clist.is_empty() {
        return Ok((None, Vec::new()));
    }
    let columns: Vec<Column> = col_stripes
        .iter()
        .map(|(eq, name)| {
            let (plain, auto_zero) = strip_flags(name);
            let eq = if eq == "_" { String::new() } else { eq.clone() };
            Column {
                eq,
                plain,
                auto_zero,
            }
        })
        .collect();
    let multi_eq = columns.iter().any(|c| !c.eq.is_empty());
    let k = columns.len();
    let mut user_rows: Vec<(Vec<f64>, f64)> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for n in clist {
        let Some(text) = constraint_text(session, n).map(str::to_string) else {
            notes.push(format!("(note: constraint number {n} not found)"));
            continue;
        };
        match parse_constraint(&text, &columns, SlashNames::of(session)) {
            Ok((coefs, rhs)) => user_rows.push((coefs, rhs)),
            Err(_) => {
                notes.push(format!("(note: constraint number {n} caused error r(131))"));
            }
        }
    }
    if user_rows.is_empty() {
        return Ok((None, notes));
    }
    let auto_rows: Vec<usize> = columns
        .iter()
        .enumerate()
        .filter(|(_, c)| c.auto_zero)
        .map(|(j, _)| j)
        .collect();
    let k_auto = auto_rows.len();
    let n_rows = k_auto + user_rows.len();
    let mut values = Vec::with_capacity(n_rows * (k + 1));
    for &j in &auto_rows {
        for col in 0..k {
            values.push(MatrixCell::Finite(if col == j { 1.0 } else { 0.0 }));
        }
        values.push(MatrixCell::Finite(0.0));
    }
    for (coefs, rhs) in &user_rows {
        values.extend(coefs.iter().map(|c| MatrixCell::Finite(*c)));
        values.push(MatrixCell::Finite(*rhs));
    }
    let mut out_stripes = col_stripes.to_vec();
    out_stripes.push(if multi_eq {
        ("_Cns".to_string(), "_r".to_string())
    } else {
        (String::new(), "_r".to_string())
    });
    Ok((
        Some((
            StataMatrix {
                rows: n_rows,
                cols: k + 1,
                row_stripes: (1..=n_rows)
                    .map(|i| (String::new(), format!("r{i}")))
                    .collect(),
                col_stripes: out_stripes,
                values,
            },
            k_auto,
        )),
        notes,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constraint_normal_form_numbers() {
        assert_eq!(cns_number(0.5), ".5");
        assert_eq!(cns_number(3.0), "3");
        assert_eq!(cns_number(1.25), "1.25");
        assert_eq!(cns_number(-2.0), "-2");
        assert_eq!(cns_number(1e10), "10000000000");
        assert_eq!(cns_number(0.000_001), "1.00000000000e-06");
    }
}
