//! The command line of `irt`.

use std::collections::HashSet;

use crate::commands::{InRange, extract_if_in};
use crate::estimation::ml_common::abbrev;
use crate::estimation::result::parse_level_option;
use crate::estimation::sample::{WeightKind, extract_weight_clause};
use crate::estimation::zero_inflated::{DEFAULT_STOP, Stop, typed_number};
use crate::runtime::ado_loader::{
    OptionToken, VarlistRules, expand_varlist, resolve_var_abbrev, split_option_tokens,
};
use crate::session::{SessionError, StataSession};

use super::invalid;
use super::report::Display;

const DEFAULT_POINTS: usize = 7;

/// Black-box Stata 19.5: `intpoints()` takes these numbers, and 1 and 196 are errors.
const POINTS: std::ops::RangeInclusive<usize> = 2..=195;

/// What the command line says.
pub(super) struct Command {
    pub items: Vec<String>,
    pub if_expr: Option<String>,
    pub in_range: Option<InRange>,
    pub options: Options,
}

pub(super) struct Options {
    pub group: Option<String>,
    pub listwise: bool,
    pub points: usize,
    pub stop: Stop,
    pub no_log: bool,
    pub display: Display,
}

/// Options of Stata's `irt` that are not here yet, with the letters that they need.
const MISSING: [(&str, usize); 27] = [
    ("cns", 3),
    ("constraints", 4),
    ("sepguessing", 11),
    ("gsepguessing", 12),
    ("from", 4),
    ("startvalues", 5),
    ("noestimate", 5),
    ("estmetric", 4),
    ("dnumerical", 3),
    ("robust", 1),
    ("cluster", 2),
    ("technique", 4),
    ("coeflegend", 5),
    ("nonrtolerance", 5),
    ("noci", 4),
    ("nopvalues", 4),
    ("cformat", 7),
    ("pformat", 7),
    ("sformat", 7),
    ("nolstretch", 5),
    ("trace", 2),
    ("gradient", 4),
    ("showstep", 5),
    ("hessian", 4),
    ("showtolerance", 7),
    ("intmethod", 4),
    ("vce", 3),
];

/// For an option that `irt` does not take.
pub(super) fn refused(option: &OptionToken) -> SessionError {
    let name = option.name.as_str();
    let known = |(full, least): &(&str, usize)| abbrev(name, full, *least);
    if MISSING.iter().any(known) {
        return SessionError::not_implemented(match &option.arg {
            Some(arg) => format!("irt, {name}({})", arg.trim()),
            None => format!("irt, {name}"),
        });
    }
    SessionError::option_not_allowed(name)
}

pub(super) fn parse_replay(options: &str) -> Result<Display, SessionError> {
    let mut display = Display::default();
    for option in split_option_tokens(options) {
        if !take_display_option(&mut display, &option)? {
            return Err(refused(&option));
        }
    }
    Ok(display)
}

/// `false` for an option that is none of `level()`, `noheader` and `notable`.
pub(super) fn take_display_option(
    display: &mut Display,
    option: &OptionToken,
) -> Result<bool, SessionError> {
    let name = option.name.as_str();
    if abbrev(name, "level", 1) {
        display.level = Some(parse_level_option(option.arg.as_deref())?);
    } else if abbrev(name, "noheader", 6) {
        option.no_arg()?;
        display.no_header = true;
    } else if abbrev(name, "notable", 5) {
        option.no_arg()?;
        display.no_table = true;
    } else {
        return Ok(false);
    }
    Ok(true)
}

/// What stands in the parentheses that `text` starts with, and what comes after them.
fn parenthesized(text: &str) -> Result<Option<(&str, &str)>, SessionError> {
    let Some(after) = text.strip_prefix('(') else {
        return Ok(None);
    };
    let mut depth = 1;
    let end = after.find(|c| {
        depth += i32::from(c == '(') - i32::from(c == ')');
        depth == 0
    });
    let end = end.ok_or_else(|| invalid("parentheses unbalanced"))?;
    Ok(Some((&after[..end], after[end + 1..].trim_start())))
}

pub(super) fn parse(
    session: &StataSession,
    main: &str,
    options: &str,
) -> Result<Command, SessionError> {
    let main = main.trim();
    // [IRT] irt hybrid: `irt hybrid (...)` and `irt (...)` are the same, and may have one model.
    let after = main.strip_prefix("hybrid").map(str::trim_start);
    let rest = after.filter(|rest| rest.starts_with('(')).unwrap_or(main);
    let (text, rest) = match parenthesized(rest)? {
        None => (None, rest),
        Some((text, rest)) => (Some(text), rest),
    };
    if rest.starts_with('(') {
        return Err(SessionError::not_implemented("irt with several models"));
    }
    let (rest, weight) = extract_weight_clause(rest)?;
    if let Some(weight) = weight {
        // Black-box Stata 19.5.
        return Err(match weight.kind {
            WeightKind::Analytic => SessionError::runtime(101, "aweights not allowed"),
            _ => SessionError::not_implemented("irt with weights"),
        });
    }
    let (head, if_expr, in_range) = extract_if_in(&rest)?;
    if text.is_some() && !head.trim().is_empty() {
        return Err(invalid(format!("{} not allowed", head.trim())));
    }
    let items = parse_items(session, text.unwrap_or(&head))?;
    Ok(Command {
        items,
        if_expr,
        in_range,
        options: parse_options(session, options)?,
    })
}

/// `1pl items`
fn parse_items(session: &StataSession, text: &str) -> Result<Vec<String>, SessionError> {
    let text = text.trim();
    for (mark, what) in [
        (':', "a model for one group"),
        (',', "options of one model"),
    ] {
        if text.contains(mark) {
            return Err(SessionError::not_implemented(format!("irt with {what}")));
        }
    }
    let (word, items) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    if word != "1pl" {
        let others = ["2pl", "3pl", "grm", "nrm", "pcm", "gpcm", "rsm"];
        return Err(if others.contains(&word) {
            SessionError::not_implemented(format!("irt {word}"))
        } else {
            invalid(format!("{word} is not a valid IRT model"))
        });
    }
    let rules = VarlistRules {
        ts: false,
        fv: false,
    };
    let items = expand_varlist(session, items, rules)?;
    if items.is_empty() {
        return Err(SessionError::runtime(100, "varlist required"));
    }
    let mut seen = HashSet::new();
    if let Some(item) = items.iter().find(|item| !seen.insert(*item)) {
        return Err(invalid(format!("item {item} is specified more than once")));
    }
    Ok(items)
}

fn parse_options(session: &StataSession, text: &str) -> Result<Options, SessionError> {
    let mut options = Options {
        group: None,
        listwise: false,
        points: DEFAULT_POINTS,
        stop: DEFAULT_STOP,
        no_log: false,
        display: Display::default(),
    };
    for option in split_option_tokens(text) {
        if take_display_option(&mut options.display, &option)? {
            continue;
        }
        let name = option.name.as_str();
        let arg = option.arg.as_deref().map(str::trim).unwrap_or_default();
        let bad = || invalid(format!("{name}({arg}) invalid"));
        let tolerance = || {
            typed_number(arg)
                .filter(|value| *value >= 0.0)
                .ok_or_else(bad)
        };
        match name {
            _ if abbrev(name, "intpoints", 4) => {
                let points = arg.parse().ok().filter(|points| POINTS.contains(points));
                options.points = points.ok_or_else(bad)?;
            }
            // The defaults.
            _ if abbrev(name, "intmethod", 4) && abbrev(arg, "mvaghermite", 3) => {}
            "vce" if arg == "oim" => {}
            "group" => options.group = Some(resolve_var_abbrev(session, arg)?),
            _ if abbrev(name, "iterate", 4) => {
                options.stop.iterate = arg.parse().map_err(|_| bad())?
            }
            _ if abbrev(name, "tolerance", 3) => options.stop.tol = tolerance()?,
            _ if abbrev(name, "ltolerance", 4) => options.stop.ltol = tolerance()?,
            _ if abbrev(name, "nrtolerance", 5) => options.stop.nrtol = tolerance()?,
            _ if abbrev(name, "listwise", 5) => {
                option.no_arg()?;
                options.listwise = true;
            }
            "nolog" | "log" => {
                option.no_arg()?;
                options.no_log = name == "nolog";
            }
            _ if abbrev(name, "difficult", 4) => {
                option.no_arg()?;
                options.stop.hybrid = true;
            }
            _ => return Err(refused(&option)),
        }
    }
    Ok(options)
}
