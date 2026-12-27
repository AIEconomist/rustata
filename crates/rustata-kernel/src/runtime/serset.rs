//! `serset`: numbered copies of some variables, kept in memory beside the data.
//!
//! Numbers, results, errors and messages follow black-box Stata 19.5. Stata also makes a serset
//! for every graph; Rustata's graphs keep their data themselves, so theirs do not appear here.

use std::collections::BTreeMap;

use crate::commands::vars_egen::exec_summarize_extended;
use crate::commands::{
    eval_row_mask, extract_if_in, parse_options, resolve_varlist, resolve_varlist_repeats,
    split_options,
};
use crate::dataset::{ColumnData, PackedByte, StataDataset, StataVariable};
use crate::session::{SessionError, StataScalar, StataSession};

/// The sersets in memory and the number of the current one.
#[derive(Debug, Clone, Default)]
pub(crate) struct Sersets {
    kept: BTreeMap<usize, StataDataset>,
    current: Option<usize>,
}

impl Sersets {
    /// The current serset and its number.
    fn current(&self) -> Result<(usize, &StataDataset), SessionError> {
        let found = self.current.and_then(|id| Some((id, self.kept.get(&id)?)));
        found.ok_or_else(|| invalid("no serset in use"))
    }
}

fn invalid(message: &str) -> SessionError {
    SessionError::runtime(198, message)
}

fn not_allowed(option: &str) -> SessionError {
    invalid(&format!("option {option} not allowed"))
}

/// A variable name that `taken` is false for.
fn free_name(taken: impl Fn(&str) -> bool) -> String {
    let mut number = 0;
    loop {
        let name = format!("__serset_{number}");
        if !taken(&name) {
            return name;
        }
        number += 1;
    }
}

/// `serset [subcommand]`. `r()` keeps its values in the subcommands that return nothing.
pub(crate) fn exec(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (line, options) = split_options(rest);
    let (line, options) = (line.trim(), options.trim());
    let (word, body) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let body = body.trim();
    let numbered = !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_digit());
    let creates = word.len() > 1 && "create".starts_with(word);
    if numbered || creates || matches!(word, "set" | "use") {
        session.r_returns_mut().clear();
    }
    match word {
        "" if options.is_empty() => {}
        _ if numbered || word == "set" => {
            let (number, extra) = if numbered { (word, body) } else { (body, "") };
            let id = number.parse().ok();
            let id = id.filter(|_| extra.is_empty() && options.is_empty());
            let id = id.ok_or_else(|| invalid("invalid syntax"))?;
            let sersets = &mut session.ado_spine_mut().sersets;
            if !sersets.kept.contains_key(&id) {
                let message = format!("series {id} not found");
                return Err(SessionError::runtime(111, message));
            }
            sersets.current = Some(id);
        }
        _ if creates => create(session, body, options)?,
        _ => return exec_other(session, word, body, options),
    }

    // The commands that choose the current serset, and `serset` alone, describe it.
    let found = session.ado_spine().sersets.current().ok();
    let sizes = found.map(|(id, data)| [("N", data.n_obs()), ("k", data.n_vars()), ("id", id)]);
    let results = session.r_returns_mut();
    results.clear();
    if sizes.is_none() {
        results.set_scalar("id", StataScalar::from_f64(-1.0));
    }
    for (name, size) in sizes.into_iter().flatten() {
        results.set_scalar(name, StataScalar::from_f64(size as f64));
    }
    Ok(())
}

/// The subcommands that do not describe the current serset.
fn exec_other(
    session: &mut StataSession,
    word: &str,
    body: &str,
    options: &str,
) -> Result<(), SessionError> {
    match word {
        "use" => return exec_use(session, body, options),
        _ if word.len() > 1 && "summarize".starts_with(word) => {
            return summarize(session, body, options);
        }
        "sort" => {
            let keys = numbered_names(session, body)?;
            return with_current(session, |session| match (keys.as_str(), options) {
                ("", "") => Ok(()),
                _ => crate::commands::data::exec_sort(session, &format!("{keys}, {options}")),
            });
        }
        "create_xmedians" | "create_cspline" => {
            return Err(SessionError::not_implemented(format!("serset {word}")));
        }
        "dir" | "clear" | "drop" | "reset_id" if !options.is_empty() => {
            return Err(not_allowed(options));
        }
        "dir" if body.is_empty() => {
            list(session);
            return Ok(());
        }
        _ => {}
    }
    let sersets = &mut session.ado_spine_mut().sersets;
    match (word, body) {
        ("clear", "") | ("drop", "_all") => *sersets = Sersets::default(),
        // Numbers without a serset are fine.
        ("drop", _) => {
            let numbers = super::ado_loader::expand_numlist(body);
            let mut numbers = numbers.map_err(|_| invalid("invalid syntax"))?;
            if body.is_empty() {
                numbers.push(sersets.current()?.0 as f64);
            }
            let kept = &mut sersets.kept;
            kept.retain(|id, _| !numbers.contains(&(*id as f64)));
            sersets.current = sersets.current.filter(|id| kept.contains_key(id));
        }
        ("dir" | "clear" | "reset_id", _) => {
            let id: Option<usize> = body.parse().ok().filter(|_| word == "reset_id");
            let id = id.ok_or_else(|| invalid("invalid syntax"))?;
            let current = sersets.current()?.0;
            if id != current && sersets.kept.contains_key(&id) {
                let message = format!("series {id} already exists");
                return Err(SessionError::runtime(111, message));
            }
            let data = sersets.kept.remove(&current).unwrap_or_default();
            sersets.kept.insert(id, data);
            sersets.current = Some(id);
        }
        _ => {
            let message = format!("serset subcommand {word} not recognized");
            return Err(SessionError::runtime(199, message));
        }
    }
    Ok(())
}

/// `serset create varlist [if] [in] [, omit… sort(varlist)]`.
fn create(session: &mut StataSession, line: &str, options: &str) -> Result<(), SessionError> {
    let mut omit = None;
    let mut sort = None;
    for option in parse_options(options)? {
        match (option.raw_name.as_str(), option.arg) {
            (name @ ("omitanymiss" | "omitallmiss" | "omitdupmiss" | "omitnothing"), None) => {
                if omit.replace(name.to_string()).is_some() {
                    return Err(invalid("may only specify one of the omit options"));
                }
            }
            ("sort", Some(keys)) if sort.is_none() => sort = Some(keys),
            (name, _) => return Err(not_allowed(name)),
        }
    }
    let omit = omit.as_deref().unwrap_or("omitdupmiss");
    let (names, condition, range) = extract_if_in(line)?;
    if names.contains(['[', '=']) {
        return Err(SessionError::runtime(101, "weights not allowed"));
    }
    if names.trim().is_empty() {
        return Err(SessionError::runtime(100, "varlist required"));
    }
    let data = session.dataset();
    let names = resolve_varlist_repeats(data, &names)?;
    let columns: Vec<&StataVariable> = names.iter().filter_map(|n| data.variable(n)).collect();
    // Stata cuts strings to 244 characters here.
    let long = |column: &&StataVariable| match column.data() {
        ColumnData::StrL(_) => true,
        ColumnData::Str(text) => text.width() > 244,
        _ => false,
    };
    if columns.iter().any(long) {
        let refused = "serset create with a long string variable";
        return Err(SessionError::not_implemented(refused));
    }

    // A row counts as empty when all its numeric values are missing, whatever its strings. The
    // default leaves one of the empty rows that follow each other.
    let mut keep = eval_row_mask(session, condition.as_deref(), range.as_ref())?;
    let numeric = columns.iter().map(|column| column.data());
    let numeric: Vec<&ColumnData> = numeric.filter(|column| column.is_numeric()).collect();
    let missing = |column: &&&ColumnData, row| column.get(row).is_some_and(|v| v.is_missing());
    let mut after_empty = false;
    for (row, keep) in keep.iter_mut().enumerate().filter(|(_, keep)| **keep) {
        let empty = numeric.iter().all(|column| missing(&column, row));
        *keep = match omit {
            "omitanymiss" => !numeric.iter().any(|column| missing(&column, row)),
            "omitallmiss" => !empty,
            "omitdupmiss" => !(empty && after_empty),
            _ => true,
        };
        after_empty = empty;
    }

    let mut order = None;
    if let Some(keys) = sort.filter(|keys| !keys.is_empty()) {
        let keys = resolve_varlist(data, &keys, false).map_err(|_| invalid("invalid sort()"))?;
        let keys: Vec<usize> = keys.iter().filter_map(|n| data.variable_index(n)).collect();
        order = data.sort_order_for_keys(&keys, 0, data.n_obs());
    }
    let mut rows = order.unwrap_or_else(|| (0..data.n_obs()).collect());
    rows.retain(|&row| keep[row]);

    let mut made = StataDataset::with_obs(rows.len());
    for column in columns {
        // Names may repeat in a serset. A repeated variable can only be meant by its number, so it
        // gets a name of its own here, and the label keeps the name that it has in Stata.
        let name = match made.variable(&column.name) {
            Some(_) => free_name(|name| {
                made.variable(name).is_some() || names.iter().any(|other| other == name)
            }),
            None => column.name.clone(),
        };
        let mut copy = StataVariable::new(name, column.data().gather_rows(&rows));
        copy.label = Some(column.name.clone());
        copy.display_format.clone_from(&column.display_format);
        made.add_variable(copy)?;
    }
    // The lowest number that is free, also after `serset drop`.
    let sersets = &mut session.ado_spine_mut().sersets;
    let id = (0..=sersets.kept.len()).find(|id| !sersets.kept.contains_key(id));
    sersets.kept.insert(id.unwrap_or_default(), made);
    sersets.current = id;
    Ok(())
}

/// `serset use [, clear]`: the current serset replaces the data.
fn exec_use(session: &mut StataSession, body: &str, options: &str) -> Result<(), SessionError> {
    let mut clear = false;
    for option in parse_options(options)? {
        if option.raw_name != "clear" || option.arg.is_some() {
            return Err(not_allowed(&option.raw_name));
        }
        clear = true;
    }
    if !body.is_empty() {
        return Err(SessionError::runtime(101, "varlist not allowed"));
    }
    let kept = session.ado_spine().sersets.current()?.1;
    if session.dataset().is_dirty() && !clear {
        let message = "no; dataset in memory has changed since last saved";
        return Err(SessionError::runtime(4, message));
    }
    let mut data = StataDataset::with_obs(kept.n_obs());
    for variable in kept.variables() {
        let mut copy = variable.clone();
        let name = copy.label.take().unwrap_or_default();
        copy.name.clone_from(&name);
        // A repeated name gets the first free number.
        let mut number = 0;
        while data.variable(&copy.name).is_some() {
            number += 1;
            copy.name = format!("{name}{number}");
        }
        if copy.name.chars().count() > 32 {
            return Err(invalid("name too long"));
        }
        data.add_variable(copy)?;
    }
    let names: Vec<&str> = data.variables().iter().map(|v| v.name.as_str()).collect();
    let names = names.join(" ");
    data.mark_clean();
    session.set_dataset(data);
    let macros = &mut session.r_returns_mut().macros;
    macros.insert("varnames".to_string(), names);
    Ok(())
}

/// Run `work` with the current serset in place of the data and without output.
fn with_current(
    session: &mut StataSession,
    work: impl FnOnce(&mut StataSession) -> Result<(), SessionError>,
) -> Result<(), SessionError> {
    let sersets = &mut session.ado_spine_mut().sersets;
    let id = sersets.current()?.0;
    let mut data = sersets.kept.remove(&id).unwrap_or_default();
    std::mem::swap(session.dataset_mut(), &mut data);
    let shown = session.output_enabled();
    session.set_output_enabled(false);
    let result = work(session);
    session.set_output_enabled(shown);
    std::mem::swap(session.dataset_mut(), &mut data);
    session.ado_spine_mut().sersets.kept.insert(id, data);
    result
}

/// `names` with a number `#` replaced by the name of the `#`th variable of the current serset.
fn numbered_names(session: &StataSession, names: &str) -> Result<String, SessionError> {
    let data = session.ado_spine().sersets.current()?.1;
    let name = |word| {
        let index = str::parse::<usize>(word).ok()?.checked_sub(1)?;
        Some(data.variables().get(index)?.name.as_str())
    };
    let words = names.split_whitespace();
    let words: Vec<&str> = words.map(|word| name(word).unwrap_or(word)).collect();
    Ok(words.join(" "))
}

/// `serset summarize varname [if] [, detail]`.
fn summarize(session: &mut StataSession, line: &str, options: &str) -> Result<(), SessionError> {
    let (typed, condition, range) = extract_if_in(line)?;
    let name = numbered_names(session, &typed)?;
    let mut detail = false;
    for option in parse_options(options)? {
        if !"detail".starts_with(&option.raw_name) || option.arg.is_some() {
            return Err(not_allowed(&option.raw_name));
        }
        detail = true;
    }
    if range.is_some() || name.contains([' ', '-', '[']) {
        return Err(SessionError::runtime(101, "one variable name expected"));
    }
    // Names must be complete, and the names that repeated variables got here do not count.
    let named = session.ado_spine().sersets.current()?.1.variable(&name);
    let named = named.and_then(|variable| variable.label.as_ref());
    if name == typed.trim() && named != Some(&name) {
        return Err(SessionError::runtime(111, "variable not found"));
    }
    // As in Stata, `if` is true or false for a row of the data in memory, not of the serset.
    let rows = session.ado_spine().sersets.current()?.1.n_obs();
    let mask = eval_row_mask(session, condition.as_deref(), None)?;
    if condition.is_some() && mask.len() < rows {
        let refused = "serset summarize with if and fewer observations in the data";
        return Err(SessionError::not_implemented(refused));
    }
    with_current(session, |session| {
        let mut line = name;
        let flags = free_name(|name| session.dataset().variable(name).is_some());
        if condition.is_some() {
            let flag = |&row: &bool| PackedByte::finite(row.into());
            let kept = mask[..rows].iter().map(flag).collect();
            let kept = StataVariable::new(flags.as_str(), ColumnData::Byte(kept));
            session.dataset_mut().add_variable(kept)?;
            line.push_str(&format!(" if {flags}"));
        }
        let result = if detail {
            exec_summarize_extended(session, &format!("{line}, detail"))
        } else {
            crate::commands::inspect::exec_summarize(session, &line)
        };
        if condition.is_some() {
            let _ = session.dataset_mut().remove_variable(&flags);
        }
        result
    })
}

/// `serset dir`.
fn list(session: &mut StataSession) {
    let width = session.linesize();
    let count = |n, one| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    let mut lines = Vec::new();
    for (id, data) in &session.ado_spine().sersets.kept {
        lines.push(String::new());
        let n = count(data.n_obs(), "observation");
        let k = count(data.n_vars(), "variable");
        lines.push(format!("{id:>3}.  {n} on {k}"));
        let mut line = "     ".to_string();
        for name in data.variables().iter().filter_map(|v| v.label.as_ref()) {
            if !line.trim().is_empty() && line.len() + 1 + name.len() > width {
                lines.push(std::mem::replace(&mut line, "     ".to_string()));
            }
            line = format!("{line} {name}");
        }
        lines.push(line);
    }
    for line in lines {
        session.write_output_line(&line);
    }
}
