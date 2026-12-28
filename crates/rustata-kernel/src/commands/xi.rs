//! `xi`: indicator (dummy) variables for categorical terms, standalone (`xi [, prefix(str)
//! noomit] terms`) and as a command prefix (`xi [, ...]: command ... i.var ...`).
//!
//! Supported terms are `i.var`, `i.var1*i.var2`, `i.var*contvar` and `i.var|contvar`. The rules
//! below were established by black-box differential execution against StataNow/SE 19.5:
//!
//! - the variables an earlier `xi` with the same prefix (default `_I`) created, as recorded in
//!   `_dta[__xi__Vars__To__Drop__]`, are dropped first; any other variable is kept, even one
//!   whose name starts with the prefix (`_Income`);
//! - the levels of a variable are its distinct non-missing values in ascending order; the
//!   omitted (base) level is the one `char var[omit]` names (value or exact string), else the
//!   most frequent level under a nonblank `char _dta[omit]` (such as `prevalent`), else the
//!   lowest (none: `noomit`);
//! - a level's suffix is the value itself when every level is a nonnegative integer, else the
//!   level's 1-based position (`nonint` with levels 0, .5, 1 makes `_Inonint_2` for `.5`);
//! - a main-effect stub is the variable name cut to `11 - len(prefix)` characters
//!   (`_Iaveryvery_2`); an interaction stub joins the first three characters of each name with
//!   `X` (`_IpooXsch_1_3`, `_IgroXx_1`), and every pair of non-omitted levels gets a dummy,
//!   even a pair that never occurs in the data;
//! - when a name of a dummy group is taken by an existing variable, the `_` after the stub
//!   becomes the first of `a`, `b`, ... that frees every name of the group (`_Igroupa1`);
//! - dummies are `byte` (`%8.0g`), missing where a source variable is missing, and labelled
//!   `var==value` (`poor==1 & schid==3` for an interaction; values as macro numbers, `nonint==.5`);
//!   a continuous interaction `(group==1)*x` has `x`'s storage type;
//! - main effects come first (`i.a*i.b`: `_Ia_*`, `_Ib_*`, then `_IaXb_*`), and a main effect
//!   shared by several terms (`i.a*i.b i.a*i.c`) is created once; in the prefix form every
//!   term still expands to its full list (`i.a|x` leaves `a`'s main effects out);
//! - `_dta[__xi__Vars__Prefix__]` and `_dta[__xi__Vars__To__Drop__]` hold parallel lists of
//!   (prefix, created variable); a call drops its own prefix's entries and appends its new
//!   variables after the other prefixes' entries (`_Z _Z _Z _I _I _I`). Lists of different
//!   lengths are first rebuilt from the variables that still exist and their labels.

use std::collections::HashSet;

use crate::dataset::{
    ColumnData, PackedByte, StataNum, StataStorageType, StataValue, StataVariable,
};
use crate::session::{SessionError, StataSession, format_macro_number};

/// Parsed `xi` invocation: options, and either the standalone terms or the prefixed command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XiInvocation {
    pub prefix: String,
    pub noomit: bool,
    /// Standalone form: raw tail after options (empty for bare `xi` / `xi, opts`).
    pub standalone_body: String,
    /// Prefix form: the command after `:`.
    pub command: Option<String>,
}

/// Parse one `xi` option (`noomit` or `pre|pref|prefi|prefix(...)`, exact lowercase) from the
/// front of `rest`. Committed `prefix(...)` options propagate unmatched-parenthesis and argument
/// validation errors unconditionally so invalid `prefix(...)` options after `noomit` are never
/// silently swallowed.
fn parse_one_xi_option<'a>(
    rest: &'a str,
    prefix: &mut String,
    saw_prefix: &mut bool,
    noomit: &mut bool,
    leading_comma_standalone: bool,
    parsed_any: bool,
) -> Result<Option<&'a str>, SessionError> {
    let rest = rest.trim_start();
    if rest.is_empty() {
        return Ok(None);
    }
    let word_end = rest
        .find(|c: char| c.is_whitespace() || matches!(c, '(' | ','))
        .unwrap_or(rest.len());
    let word = &rest[..word_end];
    if word.len() >= 3 && "prefix".starts_with(word) {
        let after_word = &rest[word_end..];
        let paren_slice = if leading_comma_standalone {
            if *saw_prefix {
                // Black-box StataNow/SE 19.5: in leading-comma standalone form (`xi, pre(_Z)
                // pre(_W) i.a`), a second `pre...` is not an option; first `prefix()` wins and
                // the remainder is treated as standalone body.
                return Ok(None);
            }
            if !after_word.starts_with('(') {
                if parsed_any {
                    // `xi, noomit pre i.a`: bare `pre` after `noomit` is a non-option body word.
                    return Ok(None);
                }
                return Err(SessionError::syntax("prefix() requires an argument"));
            }
            after_word
        } else {
            let trimmed_after = after_word.trim_start();
            if !trimmed_after.starts_with('(') {
                if *saw_prefix {
                    return Err(SessionError::syntax("option prefix() already specified"));
                }
                return Err(SessionError::syntax("prefix() requires an argument"));
            }
            trimmed_after
        };
        let open = paren_slice.strip_prefix('(').expect("checked '(' above");
        let close = find_matching_paren(open).ok_or_else(|| {
            let rc = if leading_comma_standalone && parsed_any {
                132
            } else {
                100
            };
            SessionError::runtime(rc, "unmatched parenthesis in prefix()")
        })?;
        if !leading_comma_standalone && *saw_prefix {
            return Err(SessionError::syntax("option prefix() already specified"));
        }
        let raw_arg = &open[..close];
        *prefix = parse_prefix_arg(raw_arg, leading_comma_standalone && !parsed_any)?;
        *saw_prefix = true;
        return Ok(Some(open[close + 1..].trim_start()));
    }
    if !leading_comma_standalone && !word.is_empty() {
        let after_ws = rest[word_end..].trim_start();
        if let Some(open) = after_ws.strip_prefix('(') {
            if find_matching_paren(open).is_none() {
                return Err(SessionError::runtime(100, "unmatched parenthesis"));
            }
            return Err(SessionError::syntax(format!("option {word}() not allowed")));
        }
    }
    if word == "noomit" && !rest[word_end..].starts_with('(') {
        *noomit = true;
        return Ok(Some(rest[word_end..].trim_start()));
    }
    if leading_comma_standalone && parsed_any && !rest.starts_with(',') {
        return Ok(None);
    }
    Err(SessionError::syntax(format!(
        "option {} not allowed",
        if word.is_empty() { rest } else { word }
    )))
}

fn find_matching_paren(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut i = 0usize;
    let mut in_quotes = false;
    let mut compound_depth = 0usize;
    let mut depth = 0usize;
    while i < bytes.len() {
        if !in_quotes && bytes[i..].starts_with(b"`\"") {
            compound_depth += 1;
            i += 2;
            continue;
        }
        if compound_depth > 0 {
            if bytes[i..].starts_with(b"\"'") {
                compound_depth -= 1;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        match bytes[i] {
            b'"' => in_quotes = !in_quotes,
            b'(' if !in_quotes => depth += 1,
            b')' if !in_quotes => {
                if depth == 0 {
                    return Some(i);
                }
                depth -= 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Validate and normalize the contents inside `prefix(...)` (black-box StataNow/SE 19.5):
/// - `prefix()`, `prefix("")`, `prefix(`""')`, and unquoted `prefix(   )` default to `"_I"`;
/// - quoted whitespace `prefix(" ")` yields the empty prefix `""`;
/// - quoted `prefix("_Z")` / `prefix(" _Z ")` / `` prefix(`"_Z"') `` strips quotes and spaces;
/// - in leading-comma standalone form (`xi, prefix( _Z ) i.a`), unquoted whitespace inside
///   `prefix(...)` returns `r(100)`;
/// - any non-empty prefix must be 1..=4 ASCII identifier chars starting with a letter or `_`.
fn parse_prefix_arg(raw: &str, leading_comma_standalone: bool) -> Result<String, SessionError> {
    let (inner, was_quoted) = if let Some(after_open) = raw.strip_prefix("`\"") {
        let inner = after_open
            .strip_suffix("\"'")
            .ok_or_else(|| SessionError::syntax(format!("prefix({raw}) invalid")))?;
        (inner, true)
    } else if let Some(after_open) = raw.strip_prefix('"') {
        let inner = after_open
            .strip_suffix('"')
            .ok_or_else(|| SessionError::syntax(format!("prefix({raw}) invalid")))?;
        (inner, true)
    } else {
        if leading_comma_standalone && raw.bytes().any(|b| b.is_ascii_whitespace()) {
            return Err(SessionError::runtime(100, format!("prefix({raw}) invalid")));
        }
        (raw, false)
    };
    if inner.is_empty() {
        return Ok("_I".to_string());
    }
    let trimmed = inner.trim();
    if trimmed.is_empty() {
        return Ok(if was_quoted {
            String::new()
        } else {
            "_I".to_string()
        });
    }
    // Beyond ASCII letters only. Stata also takes `a€`, but no estimation command reads such a
    // variable name here.
    if trimmed.len() > 4
        || trimmed.as_bytes()[0].is_ascii_digit()
        || !trimmed
            .chars()
            .all(|c| c.is_ascii_digit() || c == '_' || crate::runtime::macros::is_letter(c))
    {
        return Err(SessionError::syntax(format!("prefix({trimmed}) invalid")));
    }
    Ok(trimmed.to_string())
}

fn first_top_level_comma(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut compound_depth = 0usize;
    while i < bytes.len() {
        if !in_quotes && bytes[i..].starts_with(b"`\"") {
            compound_depth += 1;
            i += 2;
            continue;
        }
        if compound_depth > 0 {
            if bytes[i..].starts_with(b"\"'") {
                compound_depth -= 1;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        match bytes[i] {
            b'"' => in_quotes = !in_quotes,
            b'(' if !in_quotes => depth += 1,
            b')' if !in_quotes => depth = depth.saturating_sub(1),
            b',' if !in_quotes && depth == 0 => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

/// Whether standalone `xi` terms contain a top-level `if` or `in` keyword (Stata 19.5 rejects
/// both with `r(101)`).
fn contains_standalone_if_or_in(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut depth = 0usize;
    let mut in_quotes = false;
    let mut compound_depth = 0usize;
    while i < bytes.len() {
        if !in_quotes && bytes[i..].starts_with(b"`\"") {
            compound_depth += 1;
            i += 2;
            continue;
        }
        if compound_depth > 0 {
            if bytes[i..].starts_with(b"\"'") {
                compound_depth -= 1;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        match bytes[i] {
            b'"' => {
                in_quotes = !in_quotes;
                i += 1;
            }
            b'(' if !in_quotes => {
                depth += 1;
                i += 1;
            }
            b')' if !in_quotes => {
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b if !in_quotes && depth == 0 && !b.is_ascii_whitespace() => {
                let start = i;
                while i < bytes.len()
                    && !bytes[i].is_ascii_whitespace()
                    && !matches!(bytes[i], b'(' | b')' | b'"')
                    && !bytes[i..].starts_with(b"`\"")
                {
                    i += 1;
                }
                if matches!(&text[start..i], "if" | "in") {
                    return true;
                }
            }
            _ => i += 1,
        }
    }
    false
}

/// Parse the text after the `xi` command word (`, prefix(SIK) i.schid`, `: reg y i.x`, ...).
pub fn parse_xi(after: &str) -> Result<XiInvocation, SessionError> {
    let text = after.trim_start();
    let mut prefix = "_I".to_string();
    let mut saw_prefix = false;
    let mut noomit = false;

    // Prefix form: `xi [, options] : command`. Black-box StataNow/SE 19.5 splits on the first `:`
    // outside `"..."` / `` `"..."' `` quotes (ignoring `(...)` depth) and parses the pre-colon
    // `, ...` options before checking whether the post-colon command is empty.
    if let Some(colon) = xi_prefix_colon(text) {
        let cmd = text[colon + 1..].trim();
        let header = text[..colon].trim();
        if header.is_empty() {
            if cmd.is_empty() {
                return Err(SessionError::runtime(101, "xi: command required"));
            }
        } else {
            let Some(mut opt_rest) = header.strip_prefix(',') else {
                return Err(SessionError::runtime(
                    101,
                    "xi: terms must follow the command",
                ));
            };
            while let Some(next) = parse_one_xi_option(
                opt_rest,
                &mut prefix,
                &mut saw_prefix,
                &mut noomit,
                false,
                false,
            )? {
                opt_rest = next;
            }
        }
        return Ok(XiInvocation {
            prefix,
            noomit,
            standalone_body: String::new(),
            command: Some(cmd.to_string()),
        });
    }

    // Standalone form: `xi`, `xi, [opts [terms]]`, or `xi terms [, opts]`.
    let rest = text.trim();
    if let Some(after_comma) = rest.strip_prefix(',') {
        let mut opt_rest = after_comma.trim_start();
        if opt_rest.is_empty() {
            return Ok(XiInvocation {
                prefix,
                noomit,
                standalone_body: String::new(),
                command: None,
            });
        }
        // Leading-comma standalone form requires at least one valid option before any terms.
        let mut parsed_any = false;
        while let Some(next) = parse_one_xi_option(
            opt_rest,
            &mut prefix,
            &mut saw_prefix,
            &mut noomit,
            true,
            parsed_any,
        )? {
            parsed_any = true;
            opt_rest = next;
        }
        return Ok(XiInvocation {
            prefix,
            noomit,
            standalone_body: opt_rest.to_string(),
            command: None,
        });
    }

    let (body, opts_tail) = if let Some(comma) = first_top_level_comma(rest) {
        (rest[..comma].trim(), Some(rest[comma + 1..].trim()))
    } else {
        (rest, None)
    };
    if let Some(mut opt_rest) = opts_tail {
        while let Some(next) = parse_one_xi_option(
            opt_rest,
            &mut prefix,
            &mut saw_prefix,
            &mut noomit,
            false,
            false,
        )? {
            opt_rest = next;
        }
    }
    if contains_standalone_if_or_in(body) {
        return Err(SessionError::runtime(101, "if/in not allowed"));
    }
    Ok(XiInvocation {
        prefix,
        noomit,
        standalone_body: body.to_string(),
        command: None,
    })
}

/// Locate the first `:` outside `"..."` and `` `"..."' `` quotes (ignoring `(...)` depth),
/// matching black-box StataNow/SE 19.5 `xi` prefix splitting.
fn xi_prefix_colon(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    let mut in_quotes = false;
    let mut compound_depth = 0usize;
    while i < bytes.len() {
        if !in_quotes && bytes[i..].starts_with(b"`\"") {
            compound_depth += 1;
            i += 2;
            continue;
        }
        if compound_depth > 0 {
            if bytes[i..].starts_with(b"\"'") {
                compound_depth -= 1;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        match bytes[i] {
            b'"' => in_quotes = !in_quotes,
            b':' if !in_quotes => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

/// Whether a token is an `xi` term (`i.var`, `i.var1*i.var2`, `i.var*contvar`, or
/// `i.var|contvar`).
#[must_use]
pub fn is_xi_term(token: &str) -> bool {
    parse_term(token).is_some()
}

/// A parsed `xi` term.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Term<'a> {
    /// `i.a`
    Main(&'a str),
    /// `i.a*i.b`
    CatCat(&'a str, &'a str),
    /// `i.a*x` (`full`: main effects of `a` and `x` are part of the expansion) or `i.a|x`
    /// (`!full`: only `x` and the interactions are).
    CatCont {
        cat: &'a str,
        cont: &'a str,
        full: bool,
    },
}

/// Valid variable name or single-variable `?`/`~` abbreviation pattern inside a `xi` term.
fn is_xi_var_pattern(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || !c.is_ascii() || matches!(c, '_' | '?' | '~'))
}

fn cat_name(part: &str) -> Option<&str> {
    part.strip_prefix("i.")
        .or_else(|| part.strip_prefix("I."))
        .filter(|v| is_xi_var_pattern(v))
}

fn parse_term(token: &str) -> Option<Term<'_>> {
    if let Some((a, x)) = token.split_once('|') {
        return Some(Term::CatCont {
            cat: cat_name(a)?,
            cont: Some(x).filter(|x| is_xi_var_pattern(x))?,
            full: false,
        });
    }
    let parts: Vec<&str> = token.split('*').collect();
    match parts.as_slice() {
        [a] => Some(Term::Main(cat_name(a)?)),
        [a, b] => {
            let a = cat_name(a)?;
            match cat_name(b) {
                Some(b) => Some(Term::CatCat(a, b)),
                None => Some(Term::CatCont {
                    cat: a,
                    cont: Some(*b).filter(|x| is_xi_var_pattern(x))?,
                    full: true,
                }),
            }
        }
        _ => None,
    }
}

/// Whether `token` begins with the `xi` indicator prefix `i.` or `I.`.
fn starts_with_xi_prefix(token: &str) -> bool {
    token.starts_with("i.") || token.starts_with("I.")
}

/// Classify a token that starts with `i.`/`I.` but failed [`parse_term`] into the matching
/// black-box StataNow/SE 19.5 return code (`r(100)`, `r(101)`, or `r(198)`).
fn invalid_xi_term_error(token: &str) -> SessionError {
    if token == "i." || token == "I." {
        return SessionError::runtime(100, "varlist required");
    }
    if let Some((lhs, rhs)) = token.split_once('|') {
        if rhs.is_empty() {
            return SessionError::runtime(100, "varlist required");
        }
        if cat_name(lhs).is_some() && cat_name(rhs).is_some() {
            return SessionError::syntax(format!("{token}: invalid xi interaction"));
        }
        if rhs.contains('.') || rhs.contains('#') {
            return SessionError::runtime(
                101,
                format!("{token}: factor/time-series operators not allowed"),
            );
        }
        return SessionError::syntax(format!("{token}: invalid xi interaction"));
    }
    if token.contains('*') {
        let parts: Vec<&str> = token.split('*').collect();
        if parts.len() == 2 {
            if parts[1].is_empty() {
                return SessionError::runtime(100, "varlist required");
            }
            if parts[1].contains('.') || parts[1].contains('#') || parts[1].contains('-') {
                return SessionError::runtime(
                    101,
                    format!("{token}: factor/time-series operators not allowed"),
                );
            }
            return SessionError::syntax(format!("{token}: invalid xi interaction"));
        }
        return SessionError::runtime(101, format!("{token}: invalid xi interaction"));
    }
    if token.contains('#') {
        return SessionError::runtime(
            101,
            format!("{token}: factor-variable operators not allowed"),
        );
    }
    SessionError::syntax(format!("{token}: invalid xi term"))
}

/// Split a `xi` body into alternating verbatim slices and candidate `i.`/`I.` tokens outside
/// `"..."` / `` `"..."' `` quotes, breaking words at whitespace and Stata delimiter characters
/// (`(`, `)`, `,`, `=`, `[`, `]`, `:`) so terms inside parentheses (`ivregress 2sls y (x = i.a)`),
/// options (`opt(a:i.b)`), and standalone groups (`xi (i.a)`) are discovered and rewritten in place.
fn scan_xi_segments(command: &str, allow_colon_delim: bool) -> Vec<(&str, bool)> {
    let bytes = command.as_bytes();
    let mut out: Vec<(&str, bool)> = Vec::new();
    let mut i = 0usize;
    let mut in_quotes = false;
    let mut compound_depth = 0usize;
    let mut verbatim_start = 0usize;

    let is_delim = |b: u8| {
        b.is_ascii_whitespace()
            || matches!(b, b'(' | b')' | b',' | b'=' | b'[' | b']')
            || (allow_colon_delim && b == b':')
    };

    while i < bytes.len() {
        if !in_quotes && bytes[i..].starts_with(b"`\"") {
            compound_depth += 1;
            i += 2;
            continue;
        }
        if compound_depth > 0 {
            if bytes[i..].starts_with(b"\"'") {
                compound_depth -= 1;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'"' {
            in_quotes = !in_quotes;
            i += 1;
            continue;
        }
        if !in_quotes && !is_delim(bytes[i]) {
            let tok_start = i;
            while i < bytes.len()
                && !is_delim(bytes[i])
                && bytes[i] != b'"'
                && !bytes[i..].starts_with(b"`\"")
            {
                i += 1;
            }
            let tok = &command[tok_start..i];
            if starts_with_xi_prefix(tok) {
                if tok_start > verbatim_start {
                    out.push((&command[verbatim_start..tok_start], false));
                }
                out.push((tok, true));
                verbatim_start = i;
            }
            continue;
        }
        i += 1;
    }
    if verbatim_start < bytes.len() {
        out.push((&command[verbatim_start..], false));
    }
    out
}

/// Run `xi`: drop the variables an earlier `xi` with the same prefix created, create every
/// term's dummies, and (prefix form) return the command with each term replaced by its
/// expansion.
pub fn exec_xi(session: &mut StataSession, after: &str) -> Result<Option<String>, SessionError> {
    let inv = parse_xi(after)?;
    let segments = match inv.command.as_deref() {
        Some(cmd) => scan_xi_segments(cmd, true),
        None => scan_xi_segments(&inv.standalone_body, false),
    };
    let terms: Vec<String> = segments
        .iter()
        .filter(|&&(_, is_candidate)| is_candidate)
        .map(|&(text, _)| text.to_string())
        .collect();
    let kept = drop_recorded(session, &inv.prefix)?;
    let mut builder = XiBuilder {
        prefix: &inv.prefix,
        noomit: inv.noomit,
        created: Vec::new(),
        main_effects: Vec::new(),
        emitted_conts: Vec::new(),
    };
    let mut expansions: Vec<(String, Vec<String>)> = Vec::new();
    for term in &terms {
        let step = if is_xi_term(term) {
            builder.create_term(session, term)
        } else {
            Err(invalid_xi_term_error(term))
        };
        match step {
            Ok(expansion) => expansions.push((term.clone(), expansion)),
            Err(err) => {
                // Black-box Stata 19.5: the variables created before the failure stay and are
                // recorded as this call's (`capture xi i.g i.noexist` or `capture xi i.a i.b*`
                // leaves `_Ig_*` / `_Ia_*` listed in `_dta[__xi__Vars__To__Drop__]`).
                record_created(session, kept, &inv.prefix, builder.created);
                return Err(err);
            }
        }
    }
    record_created(session, kept, &inv.prefix, builder.created);
    if inv.command.as_deref().is_none_or(str::is_empty) {
        return Ok(None);
    }
    let mut exp_iter = expansions.into_iter();
    let mut rewritten = String::new();
    for (text, is_candidate) in segments {
        if is_candidate {
            if let Some((_, vars)) = exp_iter.next() {
                rewritten.push_str(&vars.join(" "));
            }
        } else {
            rewritten.push_str(text);
        }
    }
    Ok(Some(rewritten))
}

const XI_PREFIX_CHAR: &str = "__xi__Vars__Prefix__";
const XI_DROP_CHAR: &str = "__xi__Vars__To__Drop__";

/// The `_dta[__xi__Vars__Prefix__]` and `_dta[__xi__Vars__To__Drop__]` word lists. They are matched
/// by word position and can differ in length: a variable made under the empty prefix
/// (`prefix(" ")`) is recorded without a prefix word.
#[derive(Default)]
struct XiRecord {
    prefixes: Vec<String>,
    names: Vec<String>,
}

/// Read the bookkeeping lists earlier `xi` calls left. Black-box StataNow/SE 19.5: lists of
/// different lengths (a shipped `.dta` can carry hundreds of stale names beside a few prefix
/// words) are rebuilt first. Names that no longer resolve to a variable are forgotten, and each
/// survivor's prefix word is read back from its label (see [`prefix_from_label`]).
fn recorded_lists(session: &StataSession) -> XiRecord {
    let words = |name: &str| -> Vec<String> {
        session
            .dataset()
            .characteristic("_dta", name)
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_string)
            .collect()
    };
    let recorded = XiRecord {
        prefixes: words(XI_PREFIX_CHAR),
        names: words(XI_DROP_CHAR),
    };
    if recorded.prefixes.len() == recorded.names.len() {
        return recorded;
    }
    let mut rebuilt = XiRecord::default();
    for name in recorded.names {
        let Some(var) = resolve_recorded(session, &name) else {
            continue;
        };
        let label = session
            .dataset()
            .variable(&var)
            .and_then(|v| v.label.as_deref())
            .unwrap_or_default();
        rebuilt
            .prefixes
            .extend(prefix_from_label(&name, label).map(str::to_string));
        rebuilt.names.push(name);
    }
    rebuilt
}

/// The variable a recorded name refers to: itself, or its unique abbreviation under
/// `set varabbrev on` (black-box Stata 19.5: a recorded `_Iab_2` drops `_Iab_25` when that is the
/// only match). A [`is_varlist_keyword`] never abbreviates a variable.
fn resolve_recorded(session: &StataSession, name: &str) -> Option<String> {
    if is_varlist_keyword(name) {
        return None;
    }
    crate::runtime::ado_loader::resolve_var_abbrev(session, name).ok()
}

/// Whether a recorded word reads as a keyword, not as (an abbreviation of) a variable name.
/// Black-box StataNow/SE 19.5: a hand-written `in` leaves `income` alone, and so do the other
/// qualifier words, the storage types (`str1`..`str2045`, leading zeros included) and `_skip`;
/// `_b`, `_n`, `_cons`, `str0` and `str2046` do abbreviate, though they may not name a variable.
fn is_varlist_keyword(word: &str) -> bool {
    match word {
        "if" | "in" | "using" | "with" | "byte" | "int" | "long" | "float" | "double" | "strL"
        | "_skip" => true,
        _ => word.strip_prefix("str").is_some_and(|width| {
            width.bytes().all(|b| b.is_ascii_digit())
                && width.parse::<u32>().is_ok_and(|w| (1..=2045).contains(&w))
        }),
    }
}

/// The `xi` prefix of dummy `name`, read back from its label (`_Ia_2` labelled `a==2` or
/// `(a==2)*x`: `_I`). Black-box StataNow/SE 19.5: the text before the first `=` or `"`, less one
/// leading `(`, cut to three bytes like the names of interactions ([`truncate`]: `_IréXx_2` for
/// `région`), names the source variable; whatever precedes its first occurrence in `name` is the
/// prefix (`_Zaba_2` labelled `a==2`: `_Z`, not `_Zab`). `None` when it does not occur or nothing
/// precedes it, as for a relabelled or a user's own variable.
fn prefix_from_label<'n>(name: &'n str, label: &str) -> Option<&'n str> {
    let source = label.split(['=', '"']).next().unwrap_or_default();
    let source = match source.strip_prefix('(') {
        Some(inner) => inner.trim_start_matches(' '),
        None => source,
    };
    let stem = truncate(source, 3);
    let bytes = source.as_bytes()[..source.len().min(3)].trim_ascii_start();
    let stem = stem.trim_start_matches(' ');
    if stem.is_empty() {
        return None;
    }
    // Where the third byte cuts a letter in two (`niño`), Stata looks for the half letter too: the
    // name goes on with that letter, or with the `X` of an interaction, which has lost it here.
    name.match_indices(stem)
        .map(|(at, _)| name.split_at(at))
        .find(|(_, rest)| rest.as_bytes().starts_with(bytes) || rest[stem.len()..].starts_with('X'))
        .map(|(prefix, _)| prefix)
        .filter(|p| !p.is_empty())
}

/// Drop the variables earlier `xi` calls recorded under `prefix` and return the entries that
/// stay recorded (black-box Stata 19.5: only those recorded; an unrelated user variable that
/// merely starts with the prefix, such as `_Income` under `_I`, is kept with its values; the
/// empty prefix `prefix(" ")` drops nothing). A name recorded twice is looked up once: after
/// `_Iab_2` is gone, its second entry does not reach `_Iab_25` as an abbreviation.
fn drop_recorded(session: &mut StataSession, prefix: &str) -> Result<XiRecord, SessionError> {
    let recorded = recorded_lists(session);
    if prefix.is_empty() {
        return Ok(recorded);
    }
    let mut kept = XiRecord::default();
    let mut looked_up = HashSet::new();
    let mut prefixes = recorded.prefixes.into_iter();
    for name in recorded.names {
        let word = prefixes.next();
        if word.as_deref() == Some(prefix) {
            if !looked_up.contains(&name) {
                if let Some(var) = resolve_recorded(session, &name) {
                    session.dataset_mut().remove_variable(&var)?;
                }
                looked_up.insert(name);
            }
        } else {
            kept.prefixes.extend(word);
            kept.names.push(name);
        }
    }
    Ok(kept)
}

/// Write the bookkeeping: the entries [`drop_recorded`] kept, then this call's created variables
/// (without prefix words when `prefix` is empty).
fn record_created(
    session: &mut StataSession,
    mut record: XiRecord,
    prefix: &str,
    created: Vec<String>,
) {
    if !prefix.is_empty() {
        record
            .prefixes
            .extend(created.iter().map(|_| prefix.to_string()));
    }
    record.names.extend(created);
    let dataset = session.dataset_mut();
    dataset.set_characteristic("_dta", XI_PREFIX_CHAR, record.prefixes.join(" "));
    dataset.set_characteristic("_dta", XI_DROP_CHAR, record.names.join(" "));
}

/// One categorical variable: its levels (ascending), per-row level index, and the omitted
/// (base) level.
struct Categorical {
    name: String,
    labels: Vec<Vec<u8>>,
    suffixes: Vec<String>,
    codes: Vec<Option<usize>>,
    omitted: Option<usize>,
}

impl Categorical {
    /// The retained levels, ascending.
    fn retained(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.labels.len()).filter(move |l| Some(*l) != self.omitted)
    }
}

/// The omitted level of a categorical variable (black-box Stata 19.5): none with `noomit`;
/// else the level named by `char var[omit]` when it is one of the levels (see
/// [`omit_value_matcher`] for numeric variables; the exact string for string variables); else,
/// when `char _dta[omit]` asks for it ([`is_prevalent_request`]), the most frequent level (the
/// lowest among ties); else the lowest level. A non-numeric `char var[omit]` on a numeric
/// variable is `r(198)` (`matches` reports it).
fn omitted_level(
    session: &StataSession,
    name: &str,
    noomit: bool,
    matches: impl Fn(&[u8]) -> Result<Option<usize>, SessionError>,
    codes: &[Option<usize>],
    n_levels: usize,
) -> Result<Option<usize>, SessionError> {
    if noomit || n_levels == 0 {
        return Ok(None);
    }
    if let Some(text) = session
        .dataset()
        .characteristic_raw_bytes(name, "omit")
        .map(<[u8]>::trim_ascii)
        .filter(|v| !v.is_empty())
        && let Some(level) = matches(text)?
    {
        return Ok(Some(level));
    }
    let prevalent = session
        .dataset()
        .characteristic("_dta", "omit")
        .is_some_and(is_prevalent_request);
    if prevalent {
        let mut counts = vec![0usize; n_levels];
        for code in codes.iter().flatten() {
            counts[*code] += 1;
        }
        let best = counts.iter().copied().max().unwrap_or(0);
        return Ok(counts.iter().position(|&c| c == best));
    }
    Ok(Some(0))
}

/// Whether `char _dta[omit]` asks `xi` for the most prevalent level as the base. Black-box
/// Stata 19.5: any nonblank value does (`prevalent`, `PREVALENT`, `p`, `xprev`, `other`).
fn is_prevalent_request(value: &str) -> bool {
    !value.trim().is_empty()
}

/// The level a numeric `char var[omit]` names. Black-box Stata 19.5: the text must be a plain
/// number (`2`, `+2`, `2.0`, `3.`, `2e0`, `.5e1`, `-0`; otherwise -- `.`, `.a`, `abc`, `2 3`,
/// `0x2`, `1+1` -- `r(198)`), and it is compared with each level in `float` precision, the last
/// matching level winning (`char group[omit] 0.1` names the `float` level `0.1`; on a byte
/// variable `2.9999999` names `3`; on a double variable with levels `1` and `1.00000001`,
/// `1` names `1.00000001`). No match falls back to the default base.
fn omit_value_matcher(levels: &[f64], text: &str) -> Result<Option<usize>, SessionError> {
    let numeric_chars = text
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E'));
    let value = text
        .parse::<f64>()
        .ok()
        .filter(|v| numeric_chars && v.is_finite())
        .ok_or_else(|| SessionError::runtime(198, format!("{text} invalid omit value")))?;
    let target = value as f32;
    Ok(levels.iter().rposition(|l| (*l as f32) == target))
}

/// Match a Stata variable wildcard/abbreviation byte pattern against a candidate variable name
/// (`?` matches one letter; `~` always matches zero or more bytes; `*` also matches zero or more
/// bytes when `star_matches_any` is true).
pub(crate) fn byte_glob_matches(pattern: &[u8], candidate: &[u8], star_matches_any: bool) -> bool {
    let is_multi = |b: u8| b == b'~' || (star_matches_any && b == b'*');
    let (mut pi, mut ci) = (0usize, 0usize);
    let mut star_p: Option<usize> = None;
    let mut star_c = 0usize;
    while ci < candidate.len() {
        if pi < pattern.len() && (pattern[pi] == b'?' || pattern[pi] == candidate[ci]) {
            ci += 1;
            while pattern[pi] == b'?' && candidate.get(ci).is_some_and(|b| b & 0xC0 == 0x80) {
                ci += 1;
            }
            pi += 1;
        } else if pi < pattern.len() && is_multi(pattern[pi]) {
            star_p = Some(pi);
            star_c = ci;
            pi += 1;
        } else if let Some(sp) = star_p {
            star_c += 1;
            ci = star_c;
            pi = sp + 1;
        } else {
            return false;
        }
    }
    while pi < pattern.len() && is_multi(pattern[pi]) {
        pi += 1;
    }
    pi == pattern.len()
}

/// Resolve a single variable reference inside a `xi` term (exact name, `?` single-character
/// wildcard, `~` abbreviation, or prefix abbreviation under `set varabbrev on`).
fn resolve_xi_var(session: &StataSession, raw: &str) -> Result<String, SessionError> {
    let ds = session.dataset();
    if ds.variable(raw).is_some() {
        return Ok(raw.to_string());
    }
    if raw.contains('~') && raw.contains('?') {
        // Black-box StataNow/SE 19.5: mixing `~` and `?` in the same variable name is `r(198)`.
        return Err(SessionError::syntax(format!("{raw}: invalid name")));
    }
    if raw.contains(['?', '~']) {
        let has_qmark = raw.contains('?');
        let matches: Vec<&str> = ds
            .variables()
            .iter()
            .map(|v| v.name.as_str())
            .filter(|name| byte_glob_matches(raw.as_bytes(), name.as_bytes(), false))
            .collect();
        return match matches.len() {
            1 => Ok(matches[0].to_string()),
            0 => Err(SessionError::runtime(
                111,
                format!("variable {raw} not found"),
            )),
            _ if has_qmark => Err(SessionError::syntax(format!(
                "{raw}: ambiguous wildcard in xi term"
            ))),
            _ => Err(SessionError::runtime(
                111,
                format!("{raw} ambiguous abbreviation"),
            )),
        };
    }
    crate::runtime::ado_loader::resolve_var_abbrev(session, raw)
}

fn categorical(
    session: &StataSession,
    raw: &str,
    noomit: bool,
) -> Result<Categorical, SessionError> {
    let name = resolve_xi_var(session, raw)?;
    let var = session
        .dataset()
        .variable(&name)
        .expect("resolved variable");
    if var.storage_type() == StataStorageType::StrL {
        return Err(SessionError::type_mismatch("type mismatch"));
    }
    let data = var.data();
    let n = data.len();
    if var.storage_type().is_string() {
        let mut levels: Vec<Vec<u8>> = Vec::new();
        let mut values: Vec<Option<Vec<u8>>> = Vec::with_capacity(n);
        for row in 0..n {
            let text = data
                .get(row)
                .and_then(|v| v.as_bytes_if_string().map(<[u8]>::to_vec))
                .unwrap_or_default();
            if text.is_empty() {
                values.push(None);
            } else {
                if let Err(pos) = levels.binary_search(&text) {
                    levels.insert(pos, text.clone());
                }
                values.push(Some(text));
            }
        }
        let codes: Vec<Option<usize>> = values
            .iter()
            .map(|v| v.as_ref().map(|t| levels.binary_search(t).expect("level")))
            .collect();
        let omitted = omitted_level(
            session,
            &name,
            noomit,
            |v| Ok(levels.iter().position(|l| l == v)),
            &codes,
            levels.len(),
        )?;
        return Ok(Categorical {
            suffixes: (1..=levels.len()).map(|i| i.to_string()).collect(),
            labels: levels,
            name,
            codes,
            omitted,
        });
    }
    let mut levels: Vec<f64> = Vec::new();
    for row in 0..n {
        if let Some(StataNum::Finite(v)) = data.get_num(row)
            && let Err(pos) = levels.binary_search_by(|l| l.total_cmp(&v))
        {
            levels.insert(pos, v);
        }
    }
    let codes: Vec<Option<usize>> = (0..n)
        .map(|row| match data.get_num(row) {
            Some(StataNum::Finite(v)) => levels.binary_search_by(|l| l.total_cmp(&v)).ok(),
            _ => None,
        })
        .collect();
    // Black-box StataNow/SE 19.5: nonnegative integer values use literal suffixes up to
    // 999,999,999 (9 digits); 1,000,000,000 (`1e9`) switches to 1-based ordinal suffixes.
    let integral = levels
        .iter()
        .all(|v| *v >= 0.0 && v.fract() == 0.0 && *v < 1_000_000_000.0);
    let suffixes = if integral {
        levels.iter().map(|v| format!("{}", *v as i64)).collect()
    } else {
        (1..=levels.len()).map(|i| i.to_string()).collect()
    };
    let omitted = omitted_level(
        session,
        &name,
        noomit,
        |v| omit_value_matcher(&levels, &String::from_utf8_lossy(v)),
        &codes,
        levels.len(),
    )?;
    Ok(Categorical {
        labels: levels
            .iter()
            .map(|v| format_macro_number(*v).into_bytes())
            .collect(),
        suffixes,
        name,
        codes,
        omitted,
    })
}

/// The first `n` bytes of `name`, as Stata 19.5 counts. Where Stata cuts a letter in two and names
/// the dummy with half of it, that letter is left out here.
fn truncate(name: &str, n: usize) -> String {
    let cut = (0..=n.min(name.len())).rfind(|&at| name.is_char_boundary(at) && at > 0);
    let first = name.chars().next().map_or(0, char::len_utf8);
    name[..cut.unwrap_or(first)].to_string()
}

/// The separator between a dummy group's stub and its first level suffix: `_`, or (black-box
/// Stata 19.5) when any existing variable shares `{prefix}{stub}{sep}` (so `{prefix}{stub}{sep}*`
/// would match an unrelated variable such as `_Ia_extra`, or `_Igroup_1` is taken), the first of
/// `a`, `b`, ... that makes the prefix free (`_Igroup_1` taken: `_Igroupa1`; `_Ia_extra` taken:
/// `_Iaa1 _Iaa2`).
fn free_separator(session: &StataSession, prefix: &str, stub: &str) -> Result<char, SessionError> {
    for sep in std::iter::once('_').chain('a'..='z') {
        let stem = format!("{prefix}{stub}{sep}");
        if !session
            .dataset()
            .variables()
            .iter()
            .any(|v| v.name.starts_with(&stem))
        {
            return Ok(sep);
        }
    }
    Err(SessionError::runtime(110, "xi: no free variable names"))
}

fn add_column(
    session: &mut StataSession,
    name: &str,
    label: Vec<u8>,
    data: ColumnData,
) -> Result<(), SessionError> {
    if session.dataset().variable(name).is_some() {
        return Err(SessionError::runtime(
            110,
            format!("{name} already defined"),
        ));
    }
    let mut var = StataVariable::new(name.to_string(), data);
    var.set_label_bytes(Some(label));
    session.dataset_mut().add_variable(var)
}

/// Per-call state: every variable created so far (in order), the main-effect dummies already
/// made for a categorical variable (shared across terms), and continuous variables already
/// emitted by an earlier `i.cat*cont` / `i.cat|cont` term (deduplicated per call).
struct XiBuilder<'p> {
    prefix: &'p str,
    noomit: bool,
    created: Vec<String>,
    main_effects: Vec<(String, Vec<String>)>,
    emitted_conts: Vec<String>,
}

impl XiBuilder<'_> {
    fn main_effect(
        &mut self,
        session: &mut StataSession,
        cat: &Categorical,
    ) -> Result<Vec<String>, SessionError> {
        if let Some((_, vars)) = self.main_effects.iter().find(|(n, _)| *n == cat.name) {
            return Ok(vars.clone());
        }
        let stub = truncate(&cat.name, 11usize.saturating_sub(self.prefix.len()));
        let prefix = self.prefix;
        let retained: Vec<usize> = cat.retained().collect();
        if retained.is_empty() {
            self.main_effects.push((cat.name.clone(), Vec::new()));
            return Ok(Vec::new());
        }
        let sep = free_separator(session, prefix, &stub)?;
        for level in retained {
            let name = format!("{prefix}{stub}{sep}{}", cat.suffixes[level]);
            let values = cat
                .codes
                .iter()
                .map(|c| match c {
                    Some(c) => PackedByte::finite(i8::from(*c == level)),
                    None => PackedByte::MISSING_DOT,
                })
                .collect();
            add_column(
                session,
                &name,
                [cat.name.as_bytes(), b"==", &cat.labels[level]].concat(),
                ColumnData::Byte(values),
            )?;
            self.created.push(name);
        }
        let wildcard = vec![format!("{prefix}{stub}{sep}*")];
        self.main_effects.push((cat.name.clone(), wildcard.clone()));
        Ok(wildcard)
    }

    /// Create one term's variables and return its expansion (`i.a*i.b`: main effects of `a`
    /// and `b`, then the interactions; `i.a*x`: `a`'s main effects, `x`, the interactions;
    /// `i.a|x`: `x` and the interactions, `a`'s main effects being created all the same).
    /// Black-box Stata 19.5 works through a term in order, so a failure leaves the variables
    /// made so far: `i.g*i.noexist` creates `g`'s main effects before failing on `noexist`, while
    /// `i.g*noexist` and `i.g|noexist` check the continuous variable before creating anything.
    fn create_term(
        &mut self,
        session: &mut StataSession,
        term: &str,
    ) -> Result<Vec<String>, SessionError> {
        let parsed = parse_term(term).expect("validated xi term");
        let noomit = self.noomit;
        let load = |session: &StataSession, var: &str| -> Result<Categorical, SessionError> {
            let cat = categorical(session, var, noomit)?;
            session.inner_sort_by_names(std::slice::from_ref(&cat.name));
            if cat.labels.is_empty() {
                return Err(SessionError::runtime(
                    198,
                    format!("no observations on {var}"),
                ));
            }
            Ok(cat)
        };
        let mut expansion = Vec::new();
        let prefix = self.prefix;
        match parsed {
            Term::Main(a) => {
                let a = load(session, a)?;
                expansion.extend(self.main_effect(session, &a)?);
            }
            Term::CatCat(a, b) => {
                let a = load(session, a)?;
                let a_mains = self.main_effect(session, &a)?;
                let b = load(session, b)?;
                let b_mains = self.main_effect(session, &b)?;
                // Black-box StataNow/SE 19.5: when the left categorical variable has 0 retained
                // levels (single level without `noomit`), `i.one*i.b` still creates `b`'s main
                // effects in the dataset but expands the term to `one` rather than `_Ib_*`.
                if a_mains.is_empty() {
                    expansion.push(a.name.clone());
                } else {
                    expansion.extend(a_mains);
                    expansion.extend(b_mains);
                }
                let (a, b) = (&a, &b);
                let stub = format!("{}X{}", truncate(&a.name, 3), truncate(&b.name, 3));
                let pairs: Vec<(usize, usize)> = a
                    .retained()
                    .flat_map(|la| b.retained().map(move |lb| (la, lb)))
                    .collect();
                if !pairs.is_empty() {
                    let sep = free_separator(session, prefix, &stub)?;
                    for &(la, lb) in &pairs {
                        let name =
                            format!("{prefix}{stub}{sep}{}_{}", a.suffixes[la], b.suffixes[lb]);
                        let values = a
                            .codes
                            .iter()
                            .zip(&b.codes)
                            .map(|(ca, cb)| match (ca, cb) {
                                (Some(ca), Some(cb)) => {
                                    PackedByte::finite(i8::from(*ca == la && *cb == lb))
                                }
                                _ => PackedByte::MISSING_DOT,
                            })
                            .collect();
                        add_column(
                            session,
                            &name,
                            [
                                a.name.as_bytes(),
                                b"==",
                                &a.labels[la],
                                b" & ",
                                b.name.as_bytes(),
                                b"==",
                                &b.labels[lb],
                            ]
                            .concat(),
                            ColumnData::Byte(values),
                        )?;
                        self.created.push(name);
                    }
                    expansion.push(format!("{prefix}{stub}{sep}*"));
                }
            }
            Term::CatCont { cat, cont, full } => {
                let a = &load(session, cat)?;
                let cont = resolve_xi_var(session, cont)?;
                let mains = self.main_effect(session, a)?;
                if full {
                    expansion.extend(mains);
                }
                let (storage, data) = {
                    let var = session
                        .dataset()
                        .variable(&cont)
                        .expect("resolved variable");
                    if var.storage_type().is_string() {
                        return Err(SessionError::type_mismatch("type mismatch"));
                    }
                    (var.storage_type(), var.data().clone())
                };
                if !self.emitted_conts.contains(&cont) {
                    self.emitted_conts.push(cont.clone());
                    expansion.push(cont.clone());
                }
                // Black-box Stata 19.5: `i.cat*cont` / `i.cat|cont` truncates `cat` to 3 chars
                // and `cont` to 5 chars (`_It2Xinter_1`, `_IabcXlongv_1`), unlike `i.a*i.b` (3+3).
                let stub = format!("{}X{}", truncate(&a.name, 3), truncate(&cont, 5));
                let levels: Vec<usize> = a.retained().collect();
                if !levels.is_empty() {
                    let sep = free_separator(session, prefix, &stub)?;
                    for &la in &levels {
                        let name = format!("{prefix}{stub}{sep}{}", a.suffixes[la]);
                        // `(a==level)*x`, stored in x's type; missing when either is missing.
                        let mut column = ColumnData::empty_of_type(storage, a.codes.len());
                        for (row, code) in a.codes.iter().enumerate() {
                            if let (Some(code), Some(StataNum::Finite(x))) =
                                (code, data.get_num(row))
                            {
                                let value = if *code == la { x } else { 0.0 };
                                column
                                    .set_value(row, StataValue::Numeric(StataNum::Finite(value)))?;
                            }
                        }
                        add_column(
                            session,
                            &name,
                            [
                                b"(",
                                a.name.as_bytes(),
                                b"==",
                                &a.labels[la],
                                b")*",
                                cont.as_bytes(),
                            ]
                            .concat(),
                            column,
                        )?;
                        self.created.push(name);
                    }
                    expansion.push(format!("{prefix}{stub}{sep}*"));
                }
            }
        }
        Ok(expansion)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standalone_prefix_and_options() {
        let inv = parse_xi(" i.poor*i.schid").unwrap();
        assert_eq!(inv.standalone_body, "i.poor*i.schid");
        assert_eq!(inv.prefix, "_I");
        assert!(inv.command.is_none());
        let inv = parse_xi(", pre(SIK) i.schid").unwrap();
        assert_eq!(
            (inv.prefix.as_str(), inv.standalone_body.as_str()),
            ("SIK", "i.schid")
        );
        let inv = parse_xi(":  reg y treatment , vce(r)").unwrap();
        assert_eq!(inv.command.as_deref(), Some("reg y treatment , vce(r)"));
        assert!(is_xi_term("i.a*i.b") && is_xi_term("I.a") && !is_xi_term("a*b"));
        assert!(is_xi_term("i.dist~7") && is_xi_term("i.distcode?"));
    }

    #[test]
    fn reads_prefix_back_from_dummy_label() {
        for (name, label, want) in [
            ("_Ia_2", "a==2", Some("_I")),
            ("SIKaXb_2_2", "a==2 & b==2", Some("SIK")),
            ("_IaXx_1", "(a==1)*x", Some("_I")),
            ("_Iaveryvery_2", "averyverylongname==2", Some("_I")),
            ("_Zaba_2", "a==2", Some("_Z")),
            ("_Ia_2", "Treated", None),
            ("_Ia_2", "", None),
            ("a_2", "a==2", None),
            ("ZpoX_1", "(poor==1)*x", None),
        ] {
            assert_eq!(prefix_from_label(name, label), want, "{name} <{label}>");
        }
    }
}
