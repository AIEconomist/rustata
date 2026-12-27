use std::collections::HashSet;
use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::commands::vars_egen::storage_bytes;
use crate::commands::{
    eval_row_mask, extract_if_in, parse_options, resolve_varlist, split_options,
    split_quoted_tokens, unquote_stata_string,
};
use crate::dataset::dta_io::{DtaSelector, DtaSubset};
use crate::dataset::{
    ColumnData, FixedStrColumn, MAX_FIXED_STR_WIDTH, MAX_STATA_BYTE, MAX_STATA_DOUBLE,
    MAX_STATA_FLOAT, MAX_STATA_INT, MAX_STATA_LONG, MIN_STATA_BYTE, MIN_STATA_DOUBLE,
    MIN_STATA_FLOAT, MIN_STATA_INT, MIN_STATA_LONG, PackedByte, PackedDouble, PackedFloat,
    PackedInt, PackedLong, StataDataset, StataNum, StataStorageType, StataValue, StataVariable,
    StrLValue,
};
use crate::session::{CancelToken, PathAccess, SessionError, StataMissing, StataSession};

static EXPORT_TMP_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Execute `use [varlist] [if] [in] using <file> [if] [in] [, clear nolabel]` or
/// `use <file> [if] [in] [, clear nolabel]`.
///
/// Black-box Stata 19.5:
/// - the qualifiers may stand before or after `using <file>`; a repeated `if` / `in`, a
///   malformed `in` range, a negative or zero bound or a reversed numeric range is r(198)
///   before anything is read, leaving the data in memory untouched (as do a file that cannot be
///   opened and an `if` without expression before `using`, r(100));
/// - once the file is open the data in memory are gone, before the new ones are read: a damaged
///   file, an unknown or invalid name in the varlist, an empty or failing `if` expression and an
///   `in` range past the file's end leave memory empty. Only with a varlist is the head of the
///   file checked first;
/// - the `if` expression sees the caller's whole environment (scalars, matrices, `r()`, `e()`,
///   `_b[]`); variables of the incoming dataset take precedence over same-named scalars.
pub fn exec_use(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (main, opts_raw) = split_options(rest);
    let opts = parse_options(opts_raw)?;
    let mut has_clear = false;
    let mut nolabel = false;
    for opt in opts {
        // Stata also accepts `replace` (unabbreviated) as a synonym for `clear` here.
        if (opt.name == "clear" || opt.name == "replace") && opt.arg.is_none() {
            has_clear = true;
        } else if opt.name == "nolabel" && opt.arg.is_none() {
            nolabel = true;
        } else {
            return Err(SessionError::option_not_allowed(&opt.name));
        }
    }

    // Black-box: a malformed qualifier (`in -1`, a repeated `if`) is reported before the
    // unsaved-changes check.
    let line = parse_use_line(main)?;
    if session.dataset().is_dirty() && !has_clear {
        return Err(SessionError::runtime(
            4,
            "no; dataset in memory has changed since last saved",
        ));
    }
    if line.path.is_empty() {
        return Err(SessionError::syntax("use requires a file path"));
    }

    let (disk_path, recorded_path) = resolve_classic_default_ext(&line.path, ".dta");
    // Workspace confinement applies to the final path, after extension inference.
    let resolved = session.resolve_read_path(&disk_path)?;

    let (source, loaded_file_date) = session.fs_open_dta(&resolved)?;
    let threads = session.processors();
    let mut selected = None;
    let mut loaded = if let Some(subset) = &line.subset {
        let mut selector = UseSelector {
            session: &mut *session,
            subset,
            result: None,
            old: None,
        };
        if subset.varlist.trim().is_empty() {
            selector.head_is_sound();
        }
        let loaded = source.read(&resolved, threads, Some(&mut selector))?;
        selected = selector.result;
        loaded
    } else {
        let _old = empty_memory(session);
        source.read(&resolved, threads, None)?
    };
    loaded.set_file_date(loaded_file_date.clone());
    loaded.set_source_path(Some(recorded_path.clone()));
    if nolabel {
        // Variables keep their value-label names; only the definitions are not loaded.
        loaded.clear_value_labels();
        loaded.mark_clean();
    }
    let Some(subset) = line.subset else {
        session.set_dataset(loaded);
        return Ok(());
    };

    // From here on the incoming data have replaced memory: a failure leaves memory empty.
    let result = match selected {
        Some(result) => result.map(|()| session.set_dataset(loaded)),
        None => apply_use_subset(session, loaded, &subset),
    };
    if result.is_err() {
        session.set_dataset(StataDataset::new());
    } else {
        session.dataset_mut().set_source_path(Some(recorded_path));
        session.dataset_mut().set_file_date(loaded_file_date);
    }
    result
}

/// Drop the data in memory, which `use` does before it reads the new ones. What is returned are
/// data too small to matter: to be freed after the read, as the allocator then keeps their memory
/// for the next `use` instead of asking the system for it again, which takes as long as the read.
fn empty_memory(session: &mut StataSession) -> Option<StataDataset> {
    const FREED_FIRST: usize = 256 * 1024 * 1024;
    let old = std::mem::replace(session.dataset_mut(), StataDataset::new());
    let row: usize = (old.variables().iter())
        .map(|var| storage_bytes(var.storage_type()))
        .sum();
    (row.saturating_mul(old.n_obs()) < FREED_FIRST).then_some(old)
}

/// The `[varlist] [if] [in]` part of a `use ... using` / `use <file> if|in` line.
#[derive(Debug, Default)]
struct UseSubset {
    varlist: String,
    if_expr: Option<String>,
    in_range: Option<crate::commands::InRange>,
}

/// A top-level `if` / `in` keyword and the qualifier text after it.
type UseQualifier = (&'static str, String);

#[derive(Debug)]
struct UseLine {
    path: String,
    subset: Option<UseSubset>,
}

/// Reads only what `use ... using` keeps, with the outcome [`apply_use_subset`] has on the whole
/// file.
struct UseSelector<'a> {
    session: &'a mut StataSession,
    subset: &'a UseSubset,
    /// What came of the selection; `None`: observations are left for [`apply_use_subset`].
    result: Option<Result<(), SessionError>>,
    /// See [`empty_memory`].
    old: Option<StataDataset>,
}

impl UseSelector<'_> {
    fn plan(&mut self, file: &StataDataset, n_obs: usize) -> Result<DtaSubset, SessionError> {
        let vars = resolve_use_varlist(file, &self.subset.varlist)?;
        let condition = match self.subset.if_expr.as_deref() {
            Some(cond) if cond.trim().is_empty() => {
                return Err(SessionError::syntax("if qualifier requires an expression"));
            }
            Some(cond) => Some(crate::runtime::expr::parse_expr(cond)?),
            None => None,
        };
        let rows = match &self.subset.in_range {
            Some(range) => {
                let rows = range.resolve(n_obs)?;
                *rows.start()..*rows.end() + 1
            }
            None => 0..n_obs,
        };
        let test_vars = condition
            .as_ref()
            .and_then(|condition| row_test_vars(condition, file, vars.as_ref()));
        let is_testable = condition.is_none() || test_vars.is_some();
        if is_testable && self.session.row_restriction().is_none() {
            self.result = Some(Ok(()));
            return Ok(DtaSubset {
                vars,
                rows,
                test_vars,
            });
        }
        Ok(DtaSubset {
            vars,
            rows: 0..n_obs,
            test_vars: None,
        })
    }
}

impl DtaSelector for UseSelector<'_> {
    fn head_is_sound(&mut self) {
        // Without a varlist this is the second call.
        if self.old.is_none() {
            self.old = empty_memory(self.session);
        }
    }

    fn choose(&mut self, file: &StataDataset, n_obs: usize) -> DtaSubset {
        self.plan(file, n_obs).unwrap_or_else(|err| {
            // Read nothing, but still find out whether this is a sound file: that comes first.
            self.result = Some(Err(err));
            DtaSubset {
                vars: Some(HashSet::new()),
                ..DtaSubset::default()
            }
        })
    }

    fn test_rows(&mut self, chunk: StataDataset) -> Option<Vec<bool>> {
        // The condition is evaluated on the data in memory, which are empty by now.
        *self.session.dataset_mut() = chunk;
        let mask = eval_row_mask(self.session, self.subset.if_expr.as_deref(), None);
        *self.session.dataset_mut() = StataDataset::new();
        mask.map_err(|err| self.result = Some(Err(err))).ok()
    }
}

/// The kept variables the `if` condition may refer to, when it can be tested while the file is
/// read: each observation passes or fails by its own values, none of them a `strL` (those come
/// after the observations).
fn row_test_vars(
    condition: &crate::runtime::expr::Expr,
    file: &StataDataset,
    kept: Option<&HashSet<String>>,
) -> Option<HashSet<String>> {
    let mut names = Vec::new();
    if file.n_vars() == 0 || !tests_one_row(condition, &mut names) {
        return None;
    }
    let is_kept = |name: &str| kept.is_none_or(|kept| kept.contains(name));
    // An abbreviation brings every variable it fits, so that it stays ambiguous.
    let (exact, short): (Vec<&str>, Vec<&str>) = names
        .into_iter()
        .partition(|name| file.variable(name).is_some() && is_kept(name));
    let used = file.variables().iter().filter(|v| {
        is_kept(&v.name)
            && (exact.contains(&v.name.as_str())
                || short.iter().any(|name| v.name.starts_with(name)))
    });
    used.map(|v| (v.storage_type() != StataStorageType::StrL).then(|| v.name.clone()))
        .collect()
}

/// Whether `expr` is decided for each observation by its own values alone; collects the names
/// it mentions.
fn tests_one_row<'e>(expr: &'e crate::runtime::expr::Expr, names: &mut Vec<&'e str>) -> bool {
    use crate::runtime::expr::Expr;
    match expr {
        Expr::Num(_) | Expr::Str(_) => true,
        Expr::Ident(name) => {
            names.push(name);
            name != "_n" && name != "_N"
        }
        Expr::Unary { expr, .. } => tests_one_row(expr, names),
        Expr::Binary { left, right, .. } => {
            tests_one_row(left, names) && tests_one_row(right, names)
        }
        Expr::Call { name, args } => {
            is_row_function(name) && args.iter().all(|arg| tests_one_row(arg, names))
        }
        Expr::Subscript { .. } | Expr::TsVar { .. } | Expr::Coef(_) => false,
    }
}

/// A function of nothing but its arguments and stored results.
fn is_row_function(name: &str) -> bool {
    matches!(
        name,
        "abs"
            | "ceil"
            | "cond"
            | "date"
            | "day"
            | "dofm"
            | "dofq"
            | "dow"
            | "exp"
            | "floor"
            | "inlist"
            | "inrange"
            | "int"
            | "length"
            | "ln"
            | "log"
            | "lower"
            | "ltrim"
            | "max"
            | "mdy"
            | "mi"
            | "min"
            | "missing"
            | "mod"
            | "mofd"
            | "month"
            | "qofd"
            | "quarter"
            | "r"
            | "real"
            | "round"
            | "rtrim"
            | "scalar"
            | "sqrt"
            | "string"
            | "strlen"
            | "strlower"
            | "strofreal"
            | "strpos"
            | "strtrim"
            | "strupper"
            | "substr"
            | "td"
            | "tm"
            | "tq"
            | "trim"
            | "trunc"
            | "upper"
            | "ustrlen"
            | "year"
            | "ym"
            | "yofd"
            | "yq"
    )
}

/// The variables the varlist of `use` keeps; `None`: all.
fn resolve_use_varlist(
    file: &StataDataset,
    varlist: &str,
) -> Result<Option<HashSet<String>>, SessionError> {
    if varlist.trim().is_empty() {
        return Ok(None);
    }
    if let Some(bad) = varlist
        .split(|c: char| c.is_ascii_whitespace() || c == '-')
        .find(|t| t.starts_with(|c: char| c.is_ascii_digit()))
    {
        return Err(SessionError::runtime(198, format!("{bad} invalid name")));
    }
    let names = resolve_varlist(file, varlist, false)?;
    Ok(Some(names.into_iter().collect()))
}

/// Install `loaded` restricted to `subset`: the varlist first (`if` then sees only the kept
/// variables: black-box Stata 19.5 `use v if arm==2 using f` is r(111) when `arm` is not in the
/// varlist), then the qualifiers evaluated on the installed data in the caller's session.
fn apply_use_subset(
    session: &mut StataSession,
    mut loaded: StataDataset,
    subset: &UseSubset,
) -> Result<(), SessionError> {
    if let Some(keep_vars) = resolve_use_varlist(&loaded, &subset.varlist)? {
        let to_remove: Vec<String> = loaded
            .variables()
            .iter()
            .filter(|v| !keep_vars.contains(&v.name))
            .map(|v| v.name.clone())
            .collect();
        loaded.remove_variables(&to_remove)?;
    }
    loaded.mark_clean();
    session.set_dataset(loaded);
    if let Some(cond) = &subset.if_expr
        && cond.trim().is_empty()
    {
        return Err(SessionError::syntax("if qualifier requires an expression"));
    }
    if subset.if_expr.is_none() && subset.in_range.is_none() {
        return Ok(());
    }
    let sort_keys = session.dataset().sort_keys().to_vec();
    // Black-box Stata 19.5: the value labels of the file come after its observations, so
    // `"text":label` is missing here.
    let labels = std::mem::take(session.dataset_mut().value_labels_mut());
    session.dataset_mut().mark_clean();
    let mask = use_if_mask(session, subset);
    *session.dataset_mut().value_labels_mut() = labels;
    let mask = mask?;
    let mut data = std::mem::replace(session.dataset_mut(), StataDataset::new());
    data.retain_rows(&mask)?;
    // The kept observations keep the file's order, so its sort order still holds.
    data.set_sort_keys(sort_keys);
    data.mark_clean();
    session.set_dataset(data);
    Ok(())
}

/// The observations `use ... if ... in` keeps, as a mask over the installed file data.
///
/// Black-box Stata 19.5: the file's observations in the `in`
/// range are read in order and each is tested by the `if` condition as the next observation of
/// the data kept so far: `_n` is one more than the number kept, `_N` the number of observations
/// in the file, `x[k]` for `k < _n` the value of the `k`th kept observation and a bare `x` (or
/// `x[_n]`) the candidate's. `use f if _n <= 3 in 6/15` keeps observations 6-8, `use f if _n > 3`
/// none, `use f if id == _n + 5 in 6/15` all ten. (Stata reads a subscript past `_n` from
/// whatever its buffer holds; here it is an unread or rejected observation.)
///
/// A running `sum(exp)` adds `exp` of every tested
/// observation, kept or not, and restarts at zero whenever the candidate's `_n` equals the first
/// observation of the `in` range (1 without one): `use f if sum(event) <= 2 & _n <= 10` keeps
/// ids 1-8, `use f if sum(1) <= 7 in 6/30` ids 6-17 (the sum restarts at the sixth kept
/// observation), `use f if sum(1) >= 3` none (every candidate is the first). A condition without
/// `_n`, a subscript, a time-series operator or `sum()` is tested on all observations at once.
fn use_if_mask(session: &mut StataSession, subset: &UseSubset) -> Result<Vec<bool>, SessionError> {
    let Some(cond) = subset.if_expr.as_deref() else {
        return eval_row_mask(session, None, subset.in_range.as_ref());
    };
    let ast = crate::runtime::expr::parse_expr(cond)?;
    let (uses_n, row_refs) = observation_dependence(&ast);
    let mut running = RunningSums::default();
    if !uses_n && !row_refs && !calls_running_sum(&ast) {
        return eval_row_mask(session, Some(cond), subset.in_range.as_ref());
    }
    let n = session.dataset().n_obs();
    let candidates: Vec<usize> = match &subset.in_range {
        Some(range) => range.resolve(n)?.collect(),
        None => (0..n).collect(),
    };
    // `_n` of the candidate at which every running sum restarts.
    let restart_at = candidates.first().map_or(1, |&first| first + 1);
    let truthy =
        |value: StataValue| -> Result<bool, SessionError> { Ok(value.as_num()?.is_truthy()) };
    let mut kept = 0usize;
    if !row_refs {
        // Only `_n` (and the running sums) depend on the position: test each candidate where it
        // lies.
        let mut mask = vec![false; n];
        for j in candidates {
            let at_n = substitute_obs_index(&ast, kept + 1);
            let test = running.resolve(&at_n, session, j, kept + 1 == restart_at)?;
            if truthy(crate::runtime::expr::eval_expr(&test, session, Some(j))?)? {
                mask[j] = true;
                kept += 1;
            }
        }
        return Ok(mask);
    }
    // Subscripts see the kept observations: move each candidate right after them (in place;
    // a candidate never lies before its slot), then keep the first `kept` observations.
    let names: Vec<String> = session
        .dataset()
        .variables()
        .iter()
        .map(|v| v.name.clone())
        .collect();
    for j in candidates {
        if j != kept {
            for name in &names {
                let value = session
                    .dataset()
                    .variable(name)
                    .and_then(|v| v.data().get(j))
                    .ok_or_else(|| SessionError::runtime(198, "row index out of range"))?;
                session.dataset_mut().set_cell(name, kept, value)?;
            }
        }
        let test = running.resolve(&ast, session, kept, kept + 1 == restart_at)?;
        if truthy(crate::runtime::expr::eval_expr(&test, session, Some(kept))?)? {
            kept += 1;
        }
    }
    Ok((0..n).map(|i| i < kept).collect())
}

/// The running `sum()` totals of one `use ... if` pass, one per call site (numbered in
/// evaluation order: a call before the calls inside its argument).
#[derive(Debug, Default)]
struct RunningSums {
    totals: Vec<f64>,
}

impl RunningSums {
    /// `expr` with every running `sum(arg)` replaced by its total after adding `arg` at `row`
    /// (missing counting as 0); `restart`: every total starts again from zero first.
    fn resolve(
        &mut self,
        expr: &crate::runtime::expr::Expr,
        session: &StataSession,
        row: usize,
        restart: bool,
    ) -> Result<crate::runtime::expr::Expr, SessionError> {
        if restart {
            self.totals.iter_mut().for_each(|t| *t = 0.0);
        }
        let mut site = 0usize;
        self.resolve_at(expr, session, row, &mut site)
    }

    fn resolve_at(
        &mut self,
        expr: &crate::runtime::expr::Expr,
        session: &StataSession,
        row: usize,
        site: &mut usize,
    ) -> Result<crate::runtime::expr::Expr, SessionError> {
        use crate::runtime::expr::Expr;
        Ok(match expr {
            Expr::Call { name, args } if is_running_sum(name, args) => {
                let this = *site;
                *site += 1;
                let arg = self.resolve_at(&args[0], session, row, site)?;
                let x = match crate::runtime::expr::eval_expr(&arg, session, Some(row))?.as_num()? {
                    crate::dataset::StataNum::Finite(v) => v,
                    crate::dataset::StataNum::Missing(_) => 0.0,
                };
                if self.totals.len() <= this {
                    self.totals.resize(this + 1, 0.0);
                }
                self.totals[this] += x;
                Expr::Num(crate::dataset::StataNum::Finite(self.totals[this]))
            }
            Expr::Call { name, args } => Expr::Call {
                name: name.clone(),
                args: args
                    .iter()
                    .map(|a| self.resolve_at(a, session, row, site))
                    .collect::<Result<_, _>>()?,
            },
            Expr::Subscript { name, index } => Expr::Subscript {
                name: name.clone(),
                index: Box::new(self.resolve_at(index, session, row, site)?),
            },
            Expr::Unary { op, expr } => Expr::Unary {
                op: *op,
                expr: Box::new(self.resolve_at(expr, session, row, site)?),
            },
            Expr::Binary { op, left, right } => Expr::Binary {
                op: *op,
                left: Box::new(self.resolve_at(left, session, row, site)?),
                right: Box::new(self.resolve_at(right, session, row, site)?),
            },
            other => other.clone(),
        })
    }
}

/// Whether `expr` calls the running `sum()`.
fn calls_running_sum(expr: &crate::runtime::expr::Expr) -> bool {
    use crate::runtime::expr::Expr;
    match expr {
        Expr::Call { name, args } => {
            is_running_sum(name, args) || args.iter().any(calls_running_sum)
        }
        Expr::Subscript { index, .. } => calls_running_sum(index),
        Expr::Unary { expr, .. } => calls_running_sum(expr),
        Expr::Binary { left, right, .. } => calls_running_sum(left) || calls_running_sum(right),
        Expr::Num(_) | Expr::Str(_) | Expr::Ident(_) | Expr::TsVar { .. } | Expr::Coef(_) => false,
    }
}

/// A one-argument `sum()` call (another arity is left for the evaluator to reject).
fn is_running_sum(name: &str, args: &[crate::runtime::expr::Expr]) -> bool {
    name.eq_ignore_ascii_case("sum") && args.len() == 1
}

/// `(uses _n, uses another observation)` of a parsed `if` condition: `_n` anywhere, and an
/// explicit subscript `x[...]` or a time-series operator.
fn observation_dependence(expr: &crate::runtime::expr::Expr) -> (bool, bool) {
    use crate::runtime::expr::Expr;
    match expr {
        Expr::Ident(name) => (name == "_n", false),
        Expr::Subscript { .. } | Expr::TsVar { .. } => (true, true),
        Expr::Num(_) | Expr::Str(_) | Expr::Coef(_) => (false, false),
        Expr::Unary { expr, .. } => observation_dependence(expr),
        Expr::Binary { left, right, .. } => {
            let (a, b) = observation_dependence(left);
            let (c, d) = observation_dependence(right);
            (a || c, b || d)
        }
        Expr::Call { args, .. } => args.iter().fold((false, false), |(a, b), arg| {
            let (c, d) = observation_dependence(arg);
            (a || c, b || d)
        }),
    }
}

/// `expr` with every `_n` replaced by the observation number `n`.
fn substitute_obs_index(expr: &crate::runtime::expr::Expr, n: usize) -> crate::runtime::expr::Expr {
    use crate::runtime::expr::Expr;
    match expr {
        Expr::Ident(name) if name == "_n" => Expr::Num(crate::dataset::StataNum::Finite(n as f64)),
        Expr::Unary { op, expr } => Expr::Unary {
            op: *op,
            expr: Box::new(substitute_obs_index(expr, n)),
        },
        Expr::Binary { op, left, right } => Expr::Binary {
            op: *op,
            left: Box::new(substitute_obs_index(left, n)),
            right: Box::new(substitute_obs_index(right, n)),
        },
        Expr::Call { name, args } => Expr::Call {
            name: name.clone(),
            args: args.iter().map(|a| substitute_obs_index(a, n)).collect(),
        },
        other => other.clone(),
    }
}

/// Split a `use` line (options removed) into the file name and its optional subset, checking
/// the qualifier syntax that Stata rejects before reading the file (r(198)).
fn parse_use_line(main: &str) -> Result<UseLine, SessionError> {
    let text = main.trim();
    if text.is_empty() {
        return Err(SessionError::syntax("use requires a file path"));
    }
    let words = top_level_words(text);
    let using_idx = words
        .iter()
        .position(|&(s, e)| text[s..e].eq_ignore_ascii_case("using"));
    let (head, path_token, tail) = match using_idx {
        Some(i) => {
            let (us, ue) = words[i];
            let after = text[ue..].trim_start();
            if after.is_empty() {
                return Err(SessionError::syntax("invalid `use ... using` syntax"));
            }
            let len = first_token_len(after);
            (&text[..us], &after[..len], &after[len..])
        }
        None => {
            let len = first_token_len(text);
            ("", &text[..len], &text[len..])
        }
    };
    let path = unquote_stata_string(path_token.trim())?;
    let (varlist, mut quals) = split_use_qualifiers(head);
    let (tail_prefix, tail_quals) = split_use_qualifiers(tail);
    if !tail_prefix.trim().is_empty() {
        return Err(SessionError::syntax("invalid `use` syntax"));
    }
    if using_idx.is_none() && !varlist.trim().is_empty() {
        return Err(SessionError::syntax("invalid `use` syntax"));
    }
    let before_using = quals.len();
    quals.extend(tail_quals);
    let mut subset = UseSubset {
        varlist,
        ..UseSubset::default()
    };
    let mut seen_if = false;
    for (i, (keyword, body)) in quals.into_iter().enumerate() {
        if keyword == "if" {
            if seen_if {
                return Err(SessionError::syntax("if qualifier specified twice"));
            }
            if body.is_empty() && i < before_using {
                return Err(SessionError::runtime(100, "using required"));
            }
            seen_if = true;
            subset.if_expr = Some(body);
        } else {
            if subset.in_range.is_some() {
                return Err(SessionError::syntax("in qualifier specified twice"));
            }
            subset.in_range = Some(parse_use_in_range(&body)?);
        }
    }
    let has_subset = using_idx.is_some() || subset.if_expr.is_some() || subset.in_range.is_some();
    Ok(UseLine {
        path,
        subset: has_subset.then_some(subset),
    })
}

/// `(text before the first qualifier, [(keyword, body)])` for the top-level `if` / `in` words
/// of `text`; a word `if(...` / `in(...` opens a qualifier too (black-box Stata 19.5: `use id
/// if(id>5) using f` is `use id if (id>5) using f`, and `in(6/8)` an invalid range, r(198)).
fn split_use_qualifiers(text: &str) -> (String, Vec<UseQualifier>) {
    let words = top_level_words(text);
    let marks: Vec<(usize, usize, &'static str)> = words
        .iter()
        .filter_map(|&(s, e)| match &text[s..e] {
            "if" => Some((s, e, "if")),
            "in" => Some((s, e, "in")),
            w if w.starts_with("if(") => Some((s, s + 2, "if")),
            w if w.starts_with("in(") => Some((s, s + 2, "in")),
            _ => None,
        })
        .collect();
    let Some(&(first, _, _)) = marks.first() else {
        return (text.to_string(), Vec::new());
    };
    let mut quals = Vec::with_capacity(marks.len());
    for (k, &(_, end, keyword)) in marks.iter().enumerate() {
        let stop = marks.get(k + 1).map_or(text.len(), |m| m.0);
        quals.push((keyword, text[end..stop].trim().to_string()));
    }
    (text[..first].to_string(), quals)
}

/// Byte spans of the whitespace-separated words of `text` outside quotes, compound quotes,
/// parentheses and brackets (a word containing such a group is kept whole).
fn top_level_words(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut words = Vec::new();
    let mut start: Option<usize> = None;
    let mut in_quotes = false;
    let mut compound = 0usize;
    let mut depth = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if !in_quotes && b == b'`' && bytes.get(i + 1) == Some(&b'"') {
            compound += 1;
            start.get_or_insert(i);
            i += 2;
            continue;
        }
        if compound > 0 && b == b'"' && bytes.get(i + 1) == Some(&b'\'') {
            compound -= 1;
            i += 2;
            continue;
        }
        if compound == 0 && b == b'"' {
            in_quotes = !in_quotes;
            start.get_or_insert(i);
            i += 1;
            continue;
        }
        if !in_quotes && compound == 0 {
            match b {
                b'(' | b'[' => depth += 1,
                b')' | b']' => depth = depth.saturating_sub(1),
                _ if b.is_ascii_whitespace() && depth == 0 => {
                    if let Some(s) = start.take() {
                        words.push((s, i));
                    }
                    i += 1;
                    continue;
                }
                _ => {}
            }
        }
        start.get_or_insert(i);
        i += 1;
    }
    if let Some(s) = start {
        words.push((s, bytes.len()));
    }
    words
}

/// `use`'s `in` range, checked before the file is read (black-box Stata 19.5): `f`, `l` or a
/// positive observation number, optionally `a/b` with a numeric `a <= b`; negative or zero
/// bounds and anything else are r(198). A range past the file's end fails only once it is read.
fn parse_use_in_range(raw: &str) -> Result<crate::commands::InRange, SessionError> {
    use crate::commands::{InBound, InRange};
    let bad = || SessionError::runtime(198, format!("invalid in range: {}", raw.trim()));
    let bound = |tok: &str| -> Result<InBound, SessionError> {
        let tok = tok.trim();
        if tok.eq_ignore_ascii_case("f") {
            Ok(InBound::First)
        } else if tok.eq_ignore_ascii_case("l") {
            Ok(InBound::Last)
        } else if !tok.is_empty() && tok.bytes().all(|c| c.is_ascii_digit()) {
            match tok.parse::<isize>() {
                Ok(n) if n >= 1 => Ok(InBound::Index(n)),
                _ => Err(bad()),
            }
        } else {
            Err(bad())
        }
    };
    let parts: Vec<&str> = raw.trim().split('/').collect();
    let range = match parts.as_slice() {
        [one] => {
            let b = bound(one)?;
            InRange { start: b, end: b }
        }
        [a, b] => InRange {
            start: bound(a)?,
            end: bound(b)?,
        },
        _ => return Err(bad()),
    };
    if let (InBound::Index(a), InBound::Index(b)) = (range.start, range.end)
        && a > b
    {
        return Err(bad());
    }
    Ok(range)
}

/// Byte length of the first (possibly `"..."` or compound-quoted) token of `text`.
pub(crate) fn first_token_len(text: &str) -> usize {
    if let Some(rest) = text.strip_prefix("`\"") {
        let mut depth = 1usize;
        let bytes = rest.as_bytes();
        let mut i = 0usize;
        while i < bytes.len() {
            if bytes[i..].starts_with(b"`\"") {
                depth += 1;
                i += 2;
            } else if bytes[i..].starts_with(b"\"'") {
                depth -= 1;
                i += 2;
                if depth == 0 {
                    return 2 + i;
                }
            } else {
                i += 1;
            }
        }
        return text.len();
    }
    if let Some(rest) = text.strip_prefix('"') {
        return rest.find('"').map_or(text.len(), |end| end + 2);
    }
    text.find(char::is_whitespace).unwrap_or(text.len())
}

/// Execute `save [<file>] [, replace emptyok orphans]`.
pub fn exec_save(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (main, opts_raw) = split_options(rest);
    let main_trimmed = main.trim();
    let had_path_arg = !main_trimmed.is_empty();
    let raw_path_arg = unquote_stata_string(main_trimmed)?;

    let opts = parse_options(opts_raw)?;
    let had_any_opt = !opts.is_empty();
    let mut has_replace = false;
    let mut has_emptyok = false;
    let mut has_orphans = false;
    for opt in opts {
        if opt.arg.is_some() {
            return Err(SessionError::syntax(format!(
                "option {}() not allowed",
                opt.name
            )));
        }
        match opt.name.as_str() {
            "replace" => has_replace = true,
            "emptyok" => has_emptyok = true,
            "orphans" => has_orphans = true,
            "all" => {}
            other => {
                return Err(SessionError::option_not_allowed(other));
            }
        }
    }

    let raw_path = if !had_path_arg {
        // Black-box Stata 19.5: truly omitted filename (`save, replace` / `save, emptyok` /
        // unquoted `save `undef', replace`) requires at least one option and an active `.dta`
        // filename (set by `use` / `save` / `saveold`); bare `save` or no active filename returns
        // `r(198)`, while `save, emptyok` without `replace` falls through to `r(602)` if the file
        // exists on disk.
        if !had_any_opt {
            return Err(SessionError::syntax("save requires a file path"));
        }
        session
            .dataset()
            .source_path()
            .map(str::to_string)
            .ok_or_else(|| SessionError::syntax("save requires a file path"))?
    } else if raw_path_arg.is_empty() {
        // Black-box Stata 19.5: a quoted empty filename (`save "", replace` or
        // `save "`undef'", replace`) NEVER falls back to `source_path`; always `r(198)`.
        return Err(SessionError::syntax("invalid file specification"));
    } else {
        raw_path_arg
    };

    if !has_emptyok && session.dataset().n_vars() == 0 {
        return Err(SessionError::runtime(111, "no variables defined"));
    }

    let (disk_path, recorded_path) = resolve_classic_default_ext(&raw_path, ".dta");
    let resolved = session.resolve_write_path(&disk_path)?;
    if session.fs_is_dir(&resolved) {
        return Err(SessionError::IoError {
            message: format!("file {} could not be opened", resolved.display()),
            rc: 603,
        });
    }

    // Without `orphans`, Stata drops unattached value-label tables when saving, while preserving
    // any label table attached in the active language OR in another `label language`
    // (`<var>[_lang_l_<lang>]`).
    if has_orphans || session.dataset().value_labels().is_empty() {
        session.fs_write_dta(session.dataset(), &resolved, has_replace)?;
    } else {
        let attached = attached_value_label_names(session.dataset());
        let has_orphan = session
            .dataset()
            .value_labels()
            .keys()
            .any(|name| !attached.contains(name.as_str()));
        if has_orphan {
            let mut to_write = session.dataset().clone();
            to_write.retain_value_labels(|name| attached.contains(name));
            session.fs_write_dta(&to_write, &resolved, has_replace)?;
        } else {
            session.fs_write_dta(session.dataset(), &resolved, has_replace)?;
        }
    }
    let file_date = crate::runtime::ado_spine::current_filedate();
    session.record_saved_dta_filedate(&resolved, file_date.clone());
    session.dataset_mut().set_source_path(Some(recorded_path));
    session.dataset_mut().set_file_date(Some(file_date));
    session.dataset_mut().mark_clean();
    Ok(())
}

/// Collect every value-label table name currently attached to a variable in `ds`, either in the
/// active language (`v.value_label_name`) or in any stored `label language`
/// (`<var>[_lang_l_<lang>]`).
pub(crate) fn attached_value_label_names(ds: &StataDataset) -> HashSet<&str> {
    let mut attached: HashSet<&str> = HashSet::new();
    let mut var_names: HashSet<&str> = HashSet::with_capacity(ds.variables().len());
    for var in ds.variables() {
        var_names.insert(var.name.as_str());
        if let Some(lbl) = var.value_label_name.as_deref() {
            attached.insert(lbl);
        }
    }
    for ((target, char_name), val) in ds.characteristics() {
        if target != "_dta"
            && char_name.starts_with("_lang_l_")
            && var_names.contains(target.as_str())
        {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                attached.insert(trimmed);
            }
        }
    }
    attached
}

/// Execute `import delimited [using] "<file>" [, varnames(1|nonames|#) delimiter(...) case(...) bindquotes(...) asdouble asfloat clear]`.
pub fn exec_import_delimited(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (main, opts_raw) = split_options(rest);
    let opts = parse_options(opts_raw)?;

    let mut has_clear = false;
    let mut varnames_opt: Option<VarnamesMode> = None;
    let mut delimiter_opt: Option<(u8, bool)> = None;
    let mut header_case = HeaderCase::Lower;
    let mut bind_quotes = BindQuotesMode::Loose;
    let mut strip_quotes = StripQuotesMode::Default;
    let mut as_double = false;
    let mut string_cols = ColumnSelection::None;
    let mut numeric_cols = ColumnSelection::None;
    let mut encoding = ImportEncoding::Auto;
    let mut row_range: Option<(Option<usize>, Option<usize>)> = None;
    let mut col_range: Option<(Option<usize>, Option<usize>)> = None;

    for opt in opts {
        match opt.name.as_str() {
            "clear" if opt.arg.is_none() => has_clear = true,
            name if name.len() >= 6 && "asdouble".starts_with(name) && opt.arg.is_none() => {
                as_double = true;
            }
            name if name.len() >= 5 && "asfloat".starts_with(name) && opt.arg.is_none() => {
                as_double = false;
            }
            name if name.len() >= 3 && "encoding".starts_with(name) => {
                let raw_arg = opt
                    .arg
                    .ok_or_else(|| SessionError::syntax("encoding() requires an argument"))?;
                encoding = parse_import_encoding(&raw_arg)?;
            }
            name if name.len() >= 4 && "rowrange".starts_with(name) => {
                let raw_arg = opt
                    .arg
                    .ok_or_else(|| SessionError::syntax("rowrange() requires an argument"))?;
                row_range = Some(parse_import_range(&raw_arg, "rowrange")?);
            }
            name if name.len() >= 4 && "colrange".starts_with(name) => {
                let raw_arg = opt
                    .arg
                    .ok_or_else(|| SessionError::syntax("colrange() requires an argument"))?;
                col_range = Some(parse_import_range(&raw_arg, "colrange")?);
            }
            name if name.len() >= 7 && "stringcols".starts_with(name) => {
                let raw_arg = opt
                    .arg
                    .ok_or_else(|| SessionError::syntax("stringcols() requires an argument"))?;
                string_cols = parse_column_selection(&raw_arg, "stringcols")?;
            }
            name if name.len() >= 8 && "numericcols".starts_with(name) => {
                let raw_arg = opt
                    .arg
                    .ok_or_else(|| SessionError::syntax("numericcols() requires an argument"))?;
                numeric_cols = parse_column_selection(&raw_arg, "numericcols")?;
            }
            "case" => {
                let raw_arg = opt
                    .arg
                    .ok_or_else(|| SessionError::syntax("case() requires an argument"))?;
                header_case = match raw_arg.trim().to_ascii_lowercase().as_str() {
                    "lower" | "l" => HeaderCase::Lower,
                    "upper" | "u" => HeaderCase::Upper,
                    "preserve" | "p" => HeaderCase::Preserve,
                    _ => return Err(SessionError::syntax(format!("invalid case({raw_arg})"))),
                };
            }
            name if name.len() >= 5 && "bindquotes".starts_with(name) => {
                let raw_arg = opt
                    .arg
                    .ok_or_else(|| SessionError::syntax("bindquotes() requires an argument"))?;
                bind_quotes = match raw_arg.trim().to_ascii_lowercase().as_str() {
                    "loose" => BindQuotesMode::Loose,
                    "strict" => BindQuotesMode::Strict,
                    "nobind" => BindQuotesMode::NoBind,
                    _ => {
                        return Err(SessionError::syntax(format!(
                            "invalid bindquotes({raw_arg})"
                        )));
                    }
                };
            }
            name if name.len() >= 5 && "stripquotes".starts_with(name) => {
                let raw_arg = opt
                    .arg
                    .ok_or_else(|| SessionError::syntax("stripquotes() requires an argument"))?;
                strip_quotes = match raw_arg.trim().to_ascii_lowercase().as_str() {
                    "default" => StripQuotesMode::Default,
                    "yes" => StripQuotesMode::Yes,
                    "no" => StripQuotesMode::No,
                    _ => {
                        return Err(SessionError::syntax(format!(
                            "invalid stripquotes({raw_arg})"
                        )));
                    }
                };
            }
            name if name.len() >= 4 && "varnames".starts_with(name) => {
                let raw_arg = opt
                    .arg
                    .ok_or_else(|| SessionError::syntax("varnames() requires an argument"))?;
                let lower = raw_arg.trim().to_ascii_lowercase();
                if lower == "nonames" {
                    varnames_opt = Some(VarnamesMode::NoNames);
                } else {
                    let row_num = lower.parse::<usize>().map_err(|_| {
                        SessionError::syntax(format!("invalid varnames({raw_arg})"))
                    })?;
                    if row_num == 0 {
                        return Err(SessionError::syntax("varnames() row number must be >= 1"));
                    }
                    varnames_opt = Some(VarnamesMode::Row(row_num));
                }
            }
            name if name.len() >= 5 && "delimiters".starts_with(name) => {
                let raw_arg = opt
                    .arg
                    .ok_or_else(|| SessionError::syntax("delimiter() requires an argument"))?;
                delimiter_opt = Some(parse_import_delimiter_arg(&raw_arg)?);
            }
            other => {
                return Err(SessionError::option_not_allowed(other));
            }
        }
    }

    let (explicit_vars, raw_path) = parse_import_delimited_main(main)?;
    if raw_path.ends_with(['/', '\\']) {
        return Err(SessionError::syntax("invalid file specification"));
    }

    let resolved = resolve_import_delimited_path(session, &raw_path)?;
    if !session.fs_exists(&resolved) || session.fs_is_dir(&resolved) {
        return Err(SessionError::IoError {
            message: format!("file {} not found", resolved.display()),
            rc: 601,
        });
    }

    // Black-box Stata 19.5: `import delimited` checks file existence (`r(601)`) before
    // checking whether data are already in memory (`r(4)`), and requires `clear` whenever
    // any variable or observation is in memory (even if the dataset is clean).
    if !has_clear && (session.dataset().n_vars() > 0 || session.dataset().n_obs() > 0) {
        return Err(SessionError::runtime(
            4,
            "no; dataset in memory has changed since last saved",
        ));
    }

    // Black-box Stata 19.5: overlapping `stringcols()` and `numericcols()` is accepted;
    // `numericcols()` takes precedence over `stringcols()`.
    import_delimited_resolved(
        session,
        &resolved,
        &explicit_vars,
        has_clear,
        varnames_opt,
        delimiter_opt,
        header_case,
        bind_quotes,
        strip_quotes,
        as_double,
        &string_cols,
        &numeric_cols,
        &encoding,
        row_range,
        col_range,
    )
}

/// Apply Stata's classic filename default-extension and trailing-dot rule (verified black-box
/// against Stata 19.5 for `use`, `save`, `saveold`, `insheet`, `outfile`, `postfile`).
///
/// Returns `(disk_path, recorded_path)`:
/// - Splits basename on both `/` and `\` (even on Unix).
/// - If the basename ends with `.` (and is not `.` or `..`), strips exactly one trailing `.` for
///   `disk_path` while preserving `raw` verbatim as `recorded_path` (so `c(filename)` retains
///   the trailing `.` and a subsequent bare `save, replace` writes to the same file).
/// - Else if `raw` is non-empty and the basename is not `.` or `..` and contains no `.` (including
///   trailing-slash directory paths like `dir.v1/` -> `dir.v1/.dta`), appends `ext` (e.g.
///   `".dta"` or `".raw"`) to both `disk_path` and `recorded_path`.
/// - Else (basename already contains `.`, including dotfiles like `.hidden`, or is `.`/`..`, or
///   `raw` is empty), keeps `raw` verbatim for both.
pub(crate) fn resolve_classic_default_ext(raw: &str, ext: &str) -> (String, String) {
    let fname = raw.rsplit(['/', '\\']).next().unwrap_or("");
    if fname.ends_with('.') && fname != "." && fname != ".." {
        return (raw[..raw.len() - 1].to_string(), raw.to_string());
    }
    if !raw.is_empty() && fname != "." && fname != ".." && !fname.contains('.') {
        let with_ext = format!("{raw}{ext}");
        return (with_ext.clone(), with_ext);
    }
    (raw.to_string(), raw.to_string())
}

/// Parse `import delimited` main arguments: either `<filename>` or `[extvarlist] using <filename>`
/// (verified black-box against Stata 19.5).
fn parse_import_delimited_main(main: &str) -> Result<(Vec<String>, String), SessionError> {
    let tokens = split_quoted_tokens(main)?;
    match tokens.as_slice() {
        [] => Err(SessionError::runtime(100, "varlist or using required")),
        [single] => {
            let path = unquote_stata_string(single)?;
            if path.is_empty() {
                return Err(SessionError::runtime(100, "varlist or using required"));
            }
            Ok((Vec::new(), path))
        }
        _ => {
            // Black-box Stata 19.5: `using` is matched case-sensitively and only when unquoted
            // (a quoted token retains its quotes in `split_quoted_tokens`).
            let using_pos = tokens.iter().position(|t| t == "using");
            let check_if_in = |slice: &[String]| -> Result<(), SessionError> {
                for tok in slice {
                    if tok == "if" || tok.starts_with("if(") {
                        return Err(SessionError::runtime(101, "if not allowed"));
                    }
                    if tok == "in" || tok.starts_with("in(") {
                        return Err(SessionError::runtime(101, "in not allowed"));
                    }
                }
                Ok(())
            };
            let Some(using_pos) = using_pos else {
                check_if_in(&tokens)?;
                return Err(SessionError::runtime(100, "using required"));
            };
            let after = &tokens[using_pos + 1..];
            if after.is_empty() {
                return Err(SessionError::syntax("invalid file specification"));
            }
            if after.len() > 1 {
                check_if_in(&after[1..])?;
                return Err(SessionError::syntax("invalid file specification"));
            }
            check_if_in(&tokens[..using_pos])?;
            let mut explicit_vars = Vec::with_capacity(using_pos);
            for tok in &tokens[..using_pos] {
                let name = unquote_stata_string(tok)?;
                if !crate::commands::is_valid_stata_varname(&name) {
                    return Err(SessionError::syntax(format!("{name} invalid name")));
                }
                explicit_vars.push(name);
            }
            let path = unquote_stata_string(&after[0])?;
            if path.is_empty() {
                return Err(SessionError::syntax("invalid file specification"));
            }
            Ok((explicit_vars, path))
        }
    }
}

/// Resolve Stata 19.5's default `.csv` and trailing-dot rules for `import delimited` (including
/// workspace confinement via `resolve_read_path`):
/// - Splits basename on `/` and `\` (even on Unix).
/// - Two or more trailing dots on a non-`..` basename check existence of `raw` minus 2 dots first,
///   then open `raw` minus 1 dot.
/// - A single trailing dot on a non-`.` basename strips the trailing dot (no literal fallback).
/// - Otherwise, if the basename has no extension (`Path::extension().is_none()`, including
///   extensionless names and dotfiles like `.hidden`), appends `.csv` (no extensionless fallback).
/// - Otherwise keeps `raw` verbatim.
fn resolve_import_delimited_path(
    session: &StataSession,
    raw: &str,
) -> Result<PathBuf, SessionError> {
    let fname = raw.rsplit(['/', '\\']).next().unwrap_or("");
    if fname == ".." {
        return session.resolve_read_path(raw);
    }
    if fname.ends_with("..") {
        let target_path = session.resolve_read_path(&raw[..raw.len() - 1])?;
        let check_path = session.resolve_read_path(&raw[..raw.len() - 2])?;
        if !session.fs_exists(&check_path) || session.fs_is_dir(&check_path) {
            return Err(SessionError::IoError {
                message: format!("file {} not found", check_path.display()),
                rc: 601,
            });
        }
        return Ok(target_path);
    }
    if fname.ends_with('.') && fname != "." {
        return session.resolve_read_path(&raw[..raw.len() - 1]);
    }
    if !fname.is_empty() && fname != "." && Path::new(fname).extension().is_none() {
        return session.resolve_read_path(format!("{raw}.csv"));
    }
    session.resolve_read_path(raw)
}

/// Apply Stata 19.5's default `.csv` and trailing-dot rule for `export delimited`:
/// - Bare `"."` resolves to `"..csv"` (while `"./."` and `"dir/."` resolve to `"./.csv"` and
///   `"dir/.csv"`).
/// - Splits basename on `/` and `\` (even on Unix); keeps `".."` basenames verbatim so path
///   confinement rejects `".."` / `"../.."` directly instead of rewriting to `"."`.
/// - Two or more trailing dots on a non-`..` basename strip two trailing dots (`a..` -> `a`,
///   `a...` -> `a.`, `a.b..` -> `a.b`, `.h..` -> `.h`).
/// - A single trailing dot on a non-`..` basename strips the dot when an earlier `.` exists in
///   the basename (`a.b.` -> `a.b`, `.h.` -> `.h`), and appends `csv` otherwise (`a.` -> `a.csv`,
///   `dir.v1/sub.` -> `dir.v1/sub.csv`, `dir.v1/.` -> `dir.v1/.csv`).
/// - Otherwise, if the basename has no extension (`Path::extension().is_none()`, including
///   extensionless names and dotfiles like `.hidden`), appends `.csv`.
/// - Otherwise keeps `raw` verbatim.
fn apply_export_delimited_extension(raw: &str) -> String {
    if raw == "." {
        return "..csv".to_string();
    }
    let fname = raw.rsplit(['/', '\\']).next().unwrap_or("");
    if fname == ".." {
        return raw.to_string();
    }
    if fname.ends_with("..") {
        return raw[..raw.len() - 2].to_string();
    }
    if let Some(stem) = fname.strip_suffix('.') {
        if stem.contains('.') {
            return raw[..raw.len() - 1].to_string();
        }
        return format!("{raw}csv");
    }
    if !fname.is_empty() && Path::new(fname).extension().is_none() {
        return format!("{raw}.csv");
    }
    raw.to_string()
}

/// Override the leading imported column names with an explicit `import delimited extvarlist`
/// (verified black-box against Stata 19.5):
/// - First checks `explicit_vars.len() <= var_specs.len()`, returning `r(103)` otherwise.
/// - Then renames columns left-to-right (`0..explicit_vars.len()`), rejecting any rename to a
///   name already held by a different column (`r(198)`): e.g. renaming `[x, y]` to `z x`
///   succeeds (`x->z`, then `y->x`), whereas `y x` or `a a` fails with `r(198)`.
/// - Preserves exact user-typed case on explicit names and keeps any variable labels produced
///   by header sanitization untouched.
fn apply_explicit_varnames(
    var_specs: &mut [(String, Option<String>)],
    explicit_vars: &[String],
) -> Result<(), SessionError> {
    if explicit_vars.len() > var_specs.len() {
        return Err(SessionError::runtime(103, "too many variables specified"));
    }
    for (idx, explicit_name) in explicit_vars.iter().enumerate() {
        if var_specs
            .iter()
            .enumerate()
            .any(|(j, (existing, _))| j != idx && existing == explicit_name)
        {
            return Err(SessionError::syntax(format!(
                "variable {explicit_name} already defined"
            )));
        }
        var_specs[idx].0 = explicit_name.clone();
    }
    Ok(())
}

/// Import a delimited file from a literal, already-resolved path (bypassing command-line quoting
/// and `cd`-relative lookup; still enforces workspace confinement).
pub(crate) fn import_delimited_path(
    session: &mut StataSession,
    path: &Path,
    clear: bool,
) -> Result<(), SessionError> {
    if session.dataset().is_dirty() && !clear {
        return Err(SessionError::runtime(
            4,
            "no; dataset in memory has changed since last saved",
        ));
    }
    let resolved = session.authorize_path(path, crate::session::PathAccess::Read)?;
    import_delimited_resolved(
        session,
        &resolved,
        &[],
        clear,
        None,
        None,
        HeaderCase::Lower,
        BindQuotesMode::Loose,
        StripQuotesMode::Default,
        false,
        &ColumnSelection::None,
        &ColumnSelection::None,
        &ImportEncoding::Auto,
        None,
        None,
    )
}

/// Parse Stata `rowrange([start][:end])` / `colrange([start][:end])` (1-based inclusive bounds).
fn parse_import_range(
    raw: &str,
    opt_name: &str,
) -> Result<(Option<usize>, Option<usize>), SessionError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(SessionError::syntax(format!("{opt_name}() invalid")));
    }
    let parse_pos = |s: &str| -> Result<Option<usize>, SessionError> {
        let t = s.trim();
        if t.is_empty() {
            return Ok(None);
        }
        let n = t
            .parse::<usize>()
            .map_err(|_| SessionError::syntax(format!("invalid {opt_name}({raw})")))?;
        if n == 0 {
            return Err(SessionError::syntax(format!(
                "{opt_name}() index must be >= 1"
            )));
        }
        Ok(Some(n))
    };
    let (start, end) = match trimmed.split_once(':') {
        Some((a, b)) => (parse_pos(a)?, parse_pos(b)?),
        None => (parse_pos(trimmed)?, None),
    };
    if let (Some(a), Some(b)) = (start, end)
        && a > b
    {
        return Err(SessionError::syntax(format!("invalid {opt_name}({raw})")));
    }
    Ok((start, end))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ImportEncoding {
    Auto,
    Utf8(String),
    Iso8859_1,
    Iso8859_2,
    Windows1252,
    Iso8859_9,
    Iso8859_15,
    Ascii,
    Utf16Le,
    Utf16Be,
}

fn parse_import_encoding(raw: &str) -> Result<ImportEncoding, SessionError> {
    let trimmed = unquote_stata_string(raw.trim())?;
    let trimmed = trimmed.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "" | "default" => Ok(ImportEncoding::Auto),
        "utf-8" | "utf8" => Ok(ImportEncoding::Utf8(trimmed.to_string())),
        "iso-8859-1" | "iso8859-1" | "latin1" | "latin-1" => Ok(ImportEncoding::Iso8859_1),
        "iso-8859-2" | "iso8859-2" | "latin2" | "latin-2" => Ok(ImportEncoding::Iso8859_2),
        "windows-1252" | "cp1252" | "win1252" => Ok(ImportEncoding::Windows1252),
        "iso-8859-9" | "iso8859-9" | "latin5" | "latin-5" => Ok(ImportEncoding::Iso8859_9),
        "iso-8859-15" | "iso8859-15" | "latin9" | "latin-9" => Ok(ImportEncoding::Iso8859_15),
        "ascii" | "us-ascii" => Ok(ImportEncoding::Ascii),
        "utf-16le" | "utf16le" => Ok(ImportEncoding::Utf16Le),
        "utf-16be" | "utf16be" => Ok(ImportEncoding::Utf16Be),
        _ => Err(SessionError::runtime(
            198,
            format!("encoding({raw}) invalid"),
        )),
    }
}

const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

/// Lossless single-byte Windows-1252 lookup table for `0x80..=0x9F` (unassigned slots keep their
/// Latin-1 scalar `0x81, 0x8D, 0x8F, 0x90, 0x9D` so every byte `0x00..=0xFF` maps bijectively).
const WIN1252_C1: [char; 32] = [
    '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}', '\u{017D}', '\u{008F}',
    '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
];

fn decode_windows1252(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        if (0x80..=0x9F).contains(&b) {
            out.push(WIN1252_C1[(b - 0x80) as usize]);
        } else {
            out.push(b as char);
        }
    }
    out
}

const ISO8859_2_HI: [char; 96] = [
    '\u{00A0}', '\u{0104}', '\u{02D8}', '\u{0141}', '\u{00A4}', '\u{013D}', '\u{015A}', '\u{00A7}',
    '\u{00A8}', '\u{0160}', '\u{015E}', '\u{0164}', '\u{0179}', '\u{00AD}', '\u{017D}', '\u{017B}',
    '\u{00B0}', '\u{0105}', '\u{02DB}', '\u{0142}', '\u{00B4}', '\u{013E}', '\u{015B}', '\u{02C7}',
    '\u{00B8}', '\u{0161}', '\u{015F}', '\u{0165}', '\u{017A}', '\u{02DD}', '\u{017E}', '\u{017C}',
    '\u{0154}', '\u{00C1}', '\u{00C2}', '\u{0102}', '\u{00C4}', '\u{0139}', '\u{0106}', '\u{00C7}',
    '\u{010C}', '\u{00C9}', '\u{0118}', '\u{00CB}', '\u{011A}', '\u{00CD}', '\u{00CE}', '\u{010E}',
    '\u{0110}', '\u{0143}', '\u{0147}', '\u{00D3}', '\u{00D4}', '\u{0150}', '\u{00D6}', '\u{00D7}',
    '\u{0158}', '\u{016E}', '\u{00DA}', '\u{0170}', '\u{00DC}', '\u{00DD}', '\u{0162}', '\u{00DF}',
    '\u{0155}', '\u{00E1}', '\u{00E2}', '\u{0103}', '\u{00E4}', '\u{013A}', '\u{0107}', '\u{00E7}',
    '\u{010D}', '\u{00E9}', '\u{0119}', '\u{00EB}', '\u{011B}', '\u{00ED}', '\u{00EE}', '\u{010F}',
    '\u{0111}', '\u{0144}', '\u{0148}', '\u{00F3}', '\u{00F4}', '\u{0151}', '\u{00F6}', '\u{00F7}',
    '\u{0159}', '\u{016F}', '\u{00FA}', '\u{0171}', '\u{00FC}', '\u{00FD}', '\u{0163}', '\u{02D9}',
];

fn decode_iso8859_2(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        let ch = if b >= 0xA0 {
            ISO8859_2_HI[(b - 0xA0) as usize]
        } else {
            b as char
        };
        out.push(ch);
    }
    out
}

fn decode_iso8859_15(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        let ch = match b {
            0xA4 => '\u{20AC}',
            0xA6 => '\u{0160}',
            0xA8 => '\u{0161}',
            0xB4 => '\u{017D}',
            0xB8 => '\u{017E}',
            0xBC => '\u{0152}',
            0xBD => '\u{0153}',
            0xBE => '\u{0178}',
            _ => b as char,
        };
        out.push(ch);
    }
    out
}

fn decode_iso8859_9(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &b in bytes {
        let ch = match b {
            0x80..=0x9F => WIN1252_C1[(b - 0x80) as usize],
            0xD0 => '\u{011E}',
            0xDD => '\u{0130}',
            0xDE => '\u{015E}',
            0xF0 => '\u{011F}',
            0xFD => '\u{0131}',
            0xFE => '\u{015F}',
            _ => b as char,
        };
        out.push(ch);
    }
    out
}

fn decode_utf16(bytes: &[u8], little_endian: bool) -> String {
    let units = bytes.chunks_exact(2).map(|c| {
        if little_endian {
            u16::from_le_bytes([c[0], c[1]])
        } else {
            u16::from_be_bytes([c[0], c[1]])
        }
    });
    char::decode_utf16(units)
        .map(|r| r.unwrap_or('\u{FFFD}'))
        .collect()
}

/// Strip invalid UTF-8 byte sequences when explicit `encoding(utf8)` is requested on non-UTF-8
/// input (matching black-box Stata 19.5 `import delimited ..., encoding(UTF-8)`).
fn decode_explicit_utf8(bytes: Vec<u8>) -> String {
    let bytes = match String::from_utf8(bytes) {
        Ok(text) => return text,
        Err(err) => err.into_bytes(),
    };
    let mut out = String::with_capacity(bytes.len());
    let mut rest = bytes.as_slice();
    while !rest.is_empty() {
        match std::str::from_utf8(rest) {
            Ok(valid) => {
                out.push_str(valid);
                break;
            }
            Err(err) => {
                let valid_len = err.valid_up_to();
                out.push_str(
                    std::str::from_utf8(&rest[..valid_len]).expect("prefix verified as UTF-8"),
                );
                let skip = err.error_len().unwrap_or(rest.len() - valid_len);
                rest = &rest[valid_len + skip..];
            }
        }
    }
    out
}

/// Decode a single-byte encoding. All of them agree with ASCII below `0x80`, so a plain ASCII file
/// keeps its buffer.
fn decode_single_byte(raw_bytes: Vec<u8>, decode: impl Fn(&[u8]) -> String) -> String {
    if raw_bytes.is_ascii() {
        String::from_utf8(raw_bytes).expect("ASCII is valid UTF-8")
    } else {
        decode(&raw_bytes)
    }
}

fn decode_latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

/// Decode raw delimited-file bytes to UTF-8 text and return `(text, reported_encoding)`. The buffer
/// is taken over, not copied, whenever the bytes already are the text.
/// Black-box Stata 19.5: under `c(version) < 17`, `import delimited` without explicit
/// `encoding(...)` decodes raw bytes as ISO-8859-1 (even with a UTF-8 BOM); under
/// `c(version) >= 17`, valid UTF-8 stays UTF-8, UTF-16 BOMs decode directly, and non-UTF-8
/// inputs decode losslessly via Windows-1252 / ISO-8859-1.
fn decode_delimited_bytes(
    mut raw_bytes: Vec<u8>,
    enc: &ImportEncoding,
    version_num: f64,
) -> (String, String) {
    match enc {
        ImportEncoding::Auto => {
            // Black-box Stata 19.5: UTF-16 BOMs are always detected even under `c(version) < 17`
            // (under `< 17`, Stata leaves the BOM glyphs `ÿþ`/`þÿ` at the start of the text).
            if let Some(body) = raw_bytes.strip_prefix(&[0xFF, 0xFE]) {
                let decoded = decode_utf16(body, true);
                let text = if version_num < 17.0 {
                    format!("ÿþ{decoded}")
                } else {
                    decoded
                };
                return (text, "UTF-16LE".to_string());
            }
            if let Some(body) = raw_bytes.strip_prefix(&[0xFE, 0xFF]) {
                let decoded = decode_utf16(body, false);
                let text = if version_num < 17.0 {
                    format!("þÿ{decoded}")
                } else {
                    decoded
                };
                return (text, "UTF-16BE".to_string());
            }
            if version_num < 17.0 {
                let text = decode_single_byte(raw_bytes, decode_latin1);
                return (text, "ISO-8859-1".to_string());
            }
            if raw_bytes.starts_with(UTF8_BOM) {
                raw_bytes.drain(..UTF8_BOM.len());
                return (decode_explicit_utf8(raw_bytes), "UTF-8".to_string());
            }
            let raw_bytes = match String::from_utf8(raw_bytes) {
                Ok(text) => return (text, "UTF-8".to_string()),
                Err(err) => err.into_bytes(),
            };
            if raw_bytes.iter().any(|&b| (0x80..=0x9F).contains(&b)) {
                (decode_windows1252(&raw_bytes), "windows-1252".to_string())
            } else {
                (decode_latin1(&raw_bytes), "ISO-8859-1".to_string())
            }
        }
        ImportEncoding::Utf8(label) => {
            if raw_bytes.starts_with(UTF8_BOM) {
                raw_bytes.drain(..UTF8_BOM.len());
            }
            (decode_explicit_utf8(raw_bytes), label.clone())
        }
        ImportEncoding::Iso8859_1 => (
            decode_single_byte(raw_bytes, decode_windows1252),
            "ISO-8859-1".to_string(),
        ),
        ImportEncoding::Iso8859_2 => (
            decode_single_byte(raw_bytes, decode_iso8859_2),
            "ISO-8859-2".to_string(),
        ),
        ImportEncoding::Windows1252 => (
            decode_single_byte(raw_bytes, decode_windows1252),
            "windows-1252".to_string(),
        ),
        ImportEncoding::Iso8859_9 => (
            decode_single_byte(raw_bytes, decode_iso8859_9),
            "ISO-8859-9".to_string(),
        ),
        ImportEncoding::Iso8859_15 => (
            decode_single_byte(raw_bytes, decode_iso8859_15),
            "ISO-8859-15".to_string(),
        ),
        ImportEncoding::Ascii => {
            raw_bytes.retain(|&b| b < 0x80);
            let text = String::from_utf8(raw_bytes).expect("ASCII is valid UTF-8");
            (text, "US-ASCII".to_string())
        }
        ImportEncoding::Utf16Le => {
            let body = raw_bytes.strip_prefix(&[0xFF, 0xFE]).unwrap_or(&raw_bytes);
            (decode_utf16(body, true), "UTF-16LE".to_string())
        }
        ImportEncoding::Utf16Be => {
            let body = raw_bytes.strip_prefix(&[0xFE, 0xFF]).unwrap_or(&raw_bytes);
            (decode_utf16(body, false), "UTF-16BE".to_string())
        }
    }
}

fn post_import_delimited_returns(
    session: &mut StataSession,
    n_obs: usize,
    n_vars: usize,
    encoding: &str,
) {
    let emit_encoding = session.version_num() >= 17.0;
    let r = session.r_returns_mut();
    r.clear();
    r.set_scalar("N", crate::session::StataScalar::from_f64(n_obs as f64));
    r.set_scalar("k", crate::session::StataScalar::from_f64(n_vars as f64));
    if emit_encoding {
        r.set_macro("encoding", encoding.to_string());
    }
}

#[allow(clippy::too_many_arguments)]
fn import_delimited_resolved(
    session: &mut StataSession,
    resolved: &Path,
    explicit_vars: &[String],
    has_clear: bool,
    varnames_opt: Option<VarnamesMode>,
    delimiter_opt: Option<(u8, bool)>,
    header_case: HeaderCase,
    bind_quotes: BindQuotesMode,
    strip_quotes: StripQuotesMode,
    as_double: bool,
    string_cols: &ColumnSelection,
    numeric_cols: &ColumnSelection,
    encoding: &ImportEncoding,
    row_range: Option<(Option<usize>, Option<usize>)>,
    col_range: Option<(Option<usize>, Option<usize>)>,
) -> Result<(), SessionError> {
    if !session.fs_exists(resolved) || session.fs_is_dir(resolved) {
        return Err(SessionError::IoError {
            message: format!("file {} not found", resolved.display()),
            rc: 601,
        });
    }

    let raw_bytes = session
        .fs_read_bytes(resolved)
        .map_err(|e| SessionError::IoError {
            message: format!("failed to read {}: {e}", resolved.display()),
            rc: 603,
        })?;
    // Black-box Stata 19.5: once syntax, options, and file open succeed, `, clear` clears
    // memory before any post-open parse, header-sanitization, or `extvarlist` failure
    // (`r(103)`/`r(198)`/`r(610)`).
    if has_clear {
        session.set_dataset(StataDataset::new());
    }
    let (decoded_text, reported_encoding) =
        decode_delimited_bytes(raw_bytes, encoding, session.version_num());

    let (delimiter, collapse_delim) =
        delimiter_opt.unwrap_or_else(|| (detect_delimiter(decoded_text.as_bytes()), false));

    let cancel = session.cancel_token().clone();
    let table = DelimitedTable::parse(
        decoded_text,
        delimiter,
        collapse_delim,
        bind_quotes,
        strip_quotes,
        resolved,
        &cancel,
    )?
    .select_columns(col_range);
    let Some(first_line) = table.rows(0..table.n_lines()).next() else {
        if !explicit_vars.is_empty() {
            apply_explicit_varnames(&mut [], explicit_vars)?;
        }
        let mut ds = StataDataset::new();
        ds.mark_clean();
        session.set_dataset(ds);
        post_import_delimited_returns(session, 0, 0, &reported_encoding);
        return Ok(());
    };
    let max_width =
        |lines: Range<usize>| table.rows(lines).map(|l| table.width(l)).max().unwrap_or(0);

    let select_data_lines = |default_start_1based: usize| -> Range<usize> {
        let (r_start, r_end) = match row_range {
            Some((s, e)) => (s.unwrap_or(default_start_1based), e),
            None => (default_start_1based, None),
        };
        let lo = r_start.saturating_sub(1);
        let hi = r_end.map_or(table.n_lines(), |e| e.min(table.n_lines()));
        lo.min(hi)..hi
    };

    let explicit_varnames = varnames_opt.is_some();
    let mode = match varnames_opt {
        Some(m) => m,
        None => {
            let n_cols = max_width(first_line..table.n_lines());
            if n_cols == 0 {
                if !explicit_vars.is_empty() {
                    apply_explicit_varnames(&mut [], explicit_vars)?;
                }
                let mut ds = StataDataset::new();
                ds.mark_clean();
                session.set_dataset(ds);
                post_import_delimited_returns(session, 0, 0, &reported_encoding);
                return Ok(());
            }
            if detect_header_row(&table, first_line, n_cols, header_case, &cancel)? {
                VarnamesMode::Row(1)
            } else {
                VarnamesMode::NoNames
            }
        }
    };

    // Black-box Stata 19.5: the `import delimited` `strL` memory-heuristic promotion was
    // introduced in Stata 16.0 (`version < 16` only promotes to `strL` when `max_bytes > 2045`).
    let version_num = session
        .version()
        .split(|c: char| !(c.is_ascii_digit() || c == '.'))
        .next()
        .and_then(|v| v.parse::<f64>().ok());
    let allow_strl_heuristic = version_num.is_none_or(|v| v >= 16.0);
    let v17_or_newer = version_num.is_none_or(|v| v >= 17.0);
    let starts_at_row1 = row_range.is_none_or(|(start, _)| start.unwrap_or(1) == 1);
    let row0_triggers_header_check = !explicit_varnames
        && matches!(mode, VarnamesMode::NoNames)
        && (0..table.width(first_line)).any(|col| {
            let c = table.cell(first_line, col);
            !c.trim().is_empty()
                && (parse_delimited_cell(c).is_none() || c.bytes().any(|b| b.is_ascii_alphabetic()))
        });
    let strl_scan_mode = match mode {
        VarnamesMode::NoNames if explicit_varnames && starts_at_row1 => {
            StrlScanMode::ExplicitNonamesRow1
        }
        VarnamesMode::NoNames if starts_at_row1 && row0_triggers_header_check => {
            StrlScanMode::AutoHeaderlessWithHeaderCheck
        }
        _ => StrlScanMode::Standard,
    };
    // `extra_scan` lists the physical lines that decide the storage type when they are not simply the
    // data lines.
    let (mut var_specs, data_lines, extra_scan, include_scan_in_width) = match mode {
        VarnamesMode::NoNames => {
            let auto_row0_cols = if !explicit_varnames {
                table.width(first_line)
            } else {
                0
            };
            let lines = select_data_lines(1);
            // Black-box Stata 19.5: auto-detected headerless files whose row 1 is purely numeric
            // still inspect physical row 1 before slicing `rowrange(k:...)` (`k > 1`); under
            // auto-header detection, column count always includes physical row 1 even when
            // `rowrange()` starts past row 1.
            let extra_scan = (!explicit_varnames
                && !row0_triggers_header_check
                && row_range.is_some_and(|(s, _)| s.unwrap_or(1) > 1))
            .then(|| (first_line..first_line + 1, lines.clone()));
            let n_cols = max_width(lines.clone()).max(auto_row0_cols);
            let prefix = if header_case == HeaderCase::Upper {
                "V"
            } else {
                "v"
            };
            let include_scan_in_width = v17_or_newer && extra_scan.is_some();
            (
                (1..=n_cols)
                    .map(|i| (format!("{prefix}{i}"), None))
                    .collect(),
                lines,
                extra_scan,
                include_scan_in_width,
            )
        }
        VarnamesMode::Row(row_1based) => {
            // Black-box Stata 19.5: `varnames(k)` indexes physical lines (including blank
            // lines) and advances past any blank line at `k`; if nothing remains, returns
            // an empty dataset with rc 0. Track the actual 1-based physical line of the header
            // so `rowrange(:end)` never re-imports the header as a data row after blank lines.
            let search_from = if explicit_varnames { row_1based } else { 1 };
            let Some(hdr_line) = table.rows(search_from - 1..table.n_lines()).next() else {
                if !explicit_vars.is_empty() {
                    apply_explicit_varnames(&mut [], explicit_vars)?;
                }
                let mut ds = StataDataset::new();
                ds.mark_clean();
                session.set_dataset(ds);
                post_import_delimited_returns(session, 0, 0, &reported_encoding);
                return Ok(());
            };
            // Without `rowrange()` this is every line below the header.
            let lines = select_data_lines(hdr_line + 2);
            let n_cols = max_width(lines.clone()).max(table.width(hdr_line));
            if n_cols == 0 {
                if !explicit_vars.is_empty() {
                    apply_explicit_varnames(&mut [], explicit_vars)?;
                }
                let mut ds = StataDataset::new();
                ds.mark_clean();
                session.set_dataset(ds);
                post_import_delimited_returns(session, 0, 0, &reported_encoding);
                return Ok(());
            }
            let raw_headers: Vec<String> = (0..n_cols)
                .map(|c| table.cell(hdr_line, c).to_string())
                .collect();
            let specs = sanitize_header_names(&raw_headers, header_case)?;
            let any_valid_hdr = raw_headers.iter().any(|h| {
                parse_delimited_cell(h).is_none()
                    && !matches!(
                        clean_header_candidate(h, header_case),
                        HeaderCandidate::Fallback
                    )
            });
            let (extra_scan, include_scan_in_width) = if explicit_varnames && !any_valid_hdr {
                (Some((hdr_line..table.n_lines(), 0..0)), v17_or_newer)
            } else {
                (None, false)
            };
            (specs, lines, extra_scan, include_scan_in_width)
        }
    };

    if !explicit_vars.is_empty() {
        apply_explicit_varnames(&mut var_specs, explicit_vars)?;
    }

    let strl_cfg = DelimitedStrlConfig {
        as_double,
        strl_scan_mode,
        allow_strl_heuristic,
        v17_or_newer,
        include_scan_in_width,
    };
    let n_obs = table.rows(data_lines.clone()).count();
    let mut ds = StataDataset::with_obs(n_obs);
    let scan_rows = || {
        extra_scan
            .iter()
            .flat_map(|(first, rest)| table.rows(first.clone()).chain(table.rows(rest.clone())))
    };
    // The type a column starts from, or `None` when it cannot be numeric or an option decides.
    let start_types = (0..var_specs.len())
        .map(|col| {
            if numeric_cols.contains(col + 1) || string_cols.contains(col + 1) {
                Ok(None)
            } else {
                table.numeric_type(scan_rows(), col, as_double, &cancel)
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    let numeric_columns =
        table.read_numeric_columns(data_lines.clone(), n_obs, &start_types, as_double, &cancel)?;
    let mut data_cells: Vec<&str> = Vec::new();

    for (col_idx, ((name, label), parsed)) in var_specs.into_iter().zip(numeric_columns).enumerate()
    {
        let col_1based = col_idx + 1;
        let col_data = if let Some(col_data) = parsed {
            col_data
        } else {
            data_cells.clear();
            data_cells.reserve_exact(n_obs);
            table.gather(
                table.rows(data_lines.clone()),
                col_idx,
                &mut data_cells,
                &cancel,
            )?;
            if numeric_cols.contains(col_1based) {
                build_delimited_numeric_column(&data_cells, as_double)
            } else {
                let mut extra_scan_cells = Vec::new();
                table.gather(scan_rows(), col_idx, &mut extra_scan_cells, &cancel)?;
                let scan_cells = if extra_scan.is_some() {
                    &extra_scan_cells
                } else {
                    &data_cells
                };
                build_delimited_string_column(
                    scan_cells,
                    &data_cells,
                    strl_cfg,
                    string_cols.contains(col_1based),
                )
            }
        };
        let mut var = StataVariable::new(name, col_data);
        var.label = label;
        ds.add_variable(var)?;
    }

    if ds.n_vars() > 0 {
        ds.mark_dirty();
    } else {
        ds.mark_clean();
    }
    let n_vars = ds.n_vars();
    let n_obs_final = ds.n_obs();
    session.write_output_line(&format!("({n_vars} vars, {n_obs_final} obs)"));
    session.set_dataset(ds);
    post_import_delimited_returns(session, n_obs_final, n_vars, &reported_encoding);
    Ok(())
}

/// Execute `export delimited [varlist] [using] "<file>" [if] [in] [, replace delimiter(...) novarnames]`.
pub fn exec_export_delimited(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (main, opts_raw) = split_options(rest);
    let opts = parse_options(opts_raw)?;

    let mut has_replace = false;
    let mut no_varnames = false;
    let mut datafmt = false;
    let mut nolabel = false;
    let mut force_quote = false;
    let mut delimiter = b',';
    let mut seen_opts: std::collections::HashSet<&'static str> = std::collections::HashSet::new();

    for opt in opts {
        // Black-box Stata 19.5: `export delimited` option names are case-sensitive (`REPLACE` and
        // `NOLABEL` are r(198)), reject duplicates (`nolab nolabel` is r(198)), accept exact
        // Stata abbreviations (`q[uote]`, `dataf[mt]`, `novar[names]`, `nolab[el]`, `delim[iter]`),
        // and use export-specific delimiter parsing (lowercase `tab`, empty, or single char)
        // before touching any destination file.
        let rn = opt.raw_name.as_str();
        if rn == "replace" {
            if opt.arg.is_some() || !seen_opts.insert("replace") {
                return Err(SessionError::syntax(
                    "option replace invalid or specified more than once",
                ));
            }
            has_replace = true;
        } else if "novarnames".starts_with(rn) && rn.len() >= 5 {
            if opt.arg.is_some() || !seen_opts.insert("novarnames") {
                return Err(SessionError::syntax(
                    "option novarnames invalid or specified more than once",
                ));
            }
            no_varnames = true;
        } else if "datafmt".starts_with(rn) && rn.len() >= 5 {
            if opt.arg.is_some() || !seen_opts.insert("datafmt") {
                return Err(SessionError::syntax(
                    "option datafmt invalid or specified more than once",
                ));
            }
            datafmt = true;
        } else if "nolabel".starts_with(rn) && rn.len() >= 5 {
            if opt.arg.is_some() || !seen_opts.insert("nolabel") {
                return Err(SessionError::syntax(
                    "option nolabel invalid or specified more than once",
                ));
            }
            nolabel = true;
        } else if "quote".starts_with(rn) && !rn.is_empty() {
            if opt.arg.is_some() || !seen_opts.insert("quote") {
                return Err(SessionError::syntax(
                    "option quote invalid or specified more than once",
                ));
            }
            force_quote = true;
        } else if "delimiter".starts_with(rn) && rn.len() >= 5 {
            if !seen_opts.insert("delimiter") {
                return Err(SessionError::syntax(
                    "option delimiter() specified more than once",
                ));
            }
            let raw_arg = opt
                .arg
                .ok_or_else(|| SessionError::syntax("delimiter() requires an argument"))?;
            delimiter = parse_export_delimiter_arg(&raw_arg)?;
        } else {
            return Err(SessionError::option_not_allowed(rn));
        }
    }

    // Support `if`/`in` both BEFORE and AFTER `using <filename>` (e.g.
    // `export delimited y if x==1 using "d.csv", replace` and `export delimited y using "d.csv" if x==1`).
    let (varlist_raw, raw_path, if_expr, in_range) = parse_export_delimited_main(main)?;

    let var_names = resolve_varlist(session.dataset(), &varlist_raw, true)?;
    let mask = eval_row_mask(session, if_expr.as_deref(), in_range.as_ref())?;

    if raw_path.is_empty() || raw_path.ends_with(['/', '\\']) {
        return Err(SessionError::syntax("invalid file specification"));
    }
    let effective_path = apply_export_delimited_extension(&raw_path);
    let resolved = session.resolve_write_path(&effective_path)?;
    if session.fs_is_dir(&resolved) {
        return Err(SessionError::IoError {
            message: format!("file {} could not be opened", resolved.display()),
            rc: 603,
        });
    }

    let mut buf = Vec::new();
    let write_row = |out: &mut Vec<u8>, fields: &[(Vec<u8>, bool)]| {
        for (i, (field, is_str_cell)) in fields.iter().enumerate() {
            if i > 0 {
                out.push(delimiter);
            }
            let needs_quote = *is_str_cell
                && (force_quote
                    || field
                        .iter()
                        .any(|&b| b == delimiter || b == b'"' || b == b'\n' || b == b'\r'));
            if needs_quote {
                out.push(b'"');
                for &b in field {
                    if b == b'"' {
                        out.push(b'"');
                    }
                    out.push(b);
                }
                out.push(b'"');
            } else {
                out.extend_from_slice(field);
            }
        }
        out.push(b'\n');
    };
    if !no_varnames {
        let hdr: Vec<(Vec<u8>, bool)> = var_names
            .iter()
            .map(|n| (crate::byte_text::text_to_bytes(n).into_owned(), false))
            .collect();
        write_row(&mut buf, &hdr);
    }

    let var_refs: Vec<_> = var_names
        .iter()
        .map(|name| {
            session
                .dataset()
                .variable(name)
                .expect("resolved varlist variable exists")
        })
        .collect();

    let var_is_time_fmt: Vec<bool> = var_refs
        .iter()
        .map(|var| {
            matches!(
                crate::runtime::expr_ext::parse_display_format(&var.display_format),
                Some(crate::runtime::expr_ext::DisplayFormat::Time { .. })
            )
        })
        .collect();

    let mut row_fields: Vec<(Vec<u8>, bool)> = Vec::with_capacity(var_refs.len());
    for (row_idx, &keep) in mask.iter().enumerate() {
        if !keep {
            continue;
        }
        row_fields.clear();
        for (var, &is_time_fmt) in var_refs.iter().zip(&var_is_time_fmt) {
            let cell = var.data().get(row_idx).expect("valid row");
            let (bytes, is_str_cell) = match cell {
                StataValue::Numeric(StataNum::Finite(v)) => {
                    let vlabel = if !nolabel
                        && v.fract() == 0.0
                        && v >= i32::MIN as f64
                        && v <= i32::MAX as f64
                    {
                        var.value_label_name.as_deref().and_then(|vl| {
                            session
                                .dataset()
                                .value_label_entry_bytes(vl, v as i32)
                                .map(|b| b.to_vec())
                                .or_else(|| {
                                    session
                                        .dataset()
                                        .value_labels()
                                        .get(vl)
                                        .and_then(|map| map.get(&(v as i32)))
                                        .map(|s| s.as_bytes().to_vec())
                                })
                        })
                    } else {
                        None
                    };
                    if let Some(lbl) = vlabel {
                        (lbl, true)
                    } else if datafmt || is_time_fmt {
                        // Black-box StataNow/SE 19.5: `export delimited, datafmt` strips the
                        // thousands-separator `c` suffix on standard `%*fc` / `%*gc` formats
                        // (e.g., `%9.2fc` emits `1234.56`, never `1,234.56`).
                        let fmt_str = if !is_time_fmt
                            && !var.display_format.contains(',')
                            && (var.display_format.ends_with("fc")
                                || var.display_format.ends_with("gc"))
                        {
                            &var.display_format[..var.display_format.len() - 1]
                        } else {
                            var.display_format.as_str()
                        };
                        (
                            crate::runtime::expr_ext::format_display(StataNum::Finite(v), fmt_str)
                                .map(|s| s.trim().as_bytes().to_vec())
                                .unwrap_or_else(|| {
                                    format_export_delimited_number(v, var.storage_type())
                                        .into_bytes()
                                }),
                            false,
                        )
                    } else {
                        (
                            format_export_delimited_number(v, var.storage_type()).into_bytes(),
                            false,
                        )
                    }
                }
                StataValue::Numeric(StataNum::Missing(StataMissing::Dot)) => (Vec::new(), false),
                StataValue::Numeric(StataNum::Missing(ext)) => {
                    let vlabel = if !nolabel {
                        crate::commands::vars_egen::label_key(StataNum::Missing(ext)).and_then(
                            |key| {
                                var.value_label_name.as_deref().and_then(|vl| {
                                    session
                                        .dataset()
                                        .value_label_entry_bytes(vl, key)
                                        .map(|b| b.to_vec())
                                        .or_else(|| {
                                            session
                                                .dataset()
                                                .value_labels()
                                                .get(vl)
                                                .and_then(|map| map.get(&key))
                                                .map(|s| s.as_bytes().to_vec())
                                        })
                                })
                            },
                        )
                    } else {
                        None
                    };
                    match vlabel {
                        Some(lbl) => (lbl, true),
                        None => (ext.as_str().as_bytes().to_vec(), false),
                    }
                }
                StataValue::Str(s) => (s.into_bytes(), true),
                StataValue::StrBytes(b) => (b, true),
                StataValue::StrL(StrLValue::Text(s)) => (s.into_bytes(), true),
                StataValue::StrL(StrLValue::Binary(b)) => (b, true),
            };
            row_fields.push((bytes, is_str_cell));
        }
        write_row(&mut buf, &row_fields);
    }

    write_session_bytes_atomically(session, &resolved, &buf, has_replace)?;
    session.write_output_line(&format!("file {} saved", resolved.display()));
    Ok(())
}

/// `%18.0g`.
const GENERAL_18: crate::runtime::expr_ext::DisplayFormat =
    crate::runtime::expr_ext::DisplayFormat::Numeric {
        kind: crate::runtime::expr_ext::NumericKind::General,
        width: 18,
        decimals: 0,
        comma: false,
        euro_comma: false,
        left: false,
        zero_pad: false,
    };

/// Round a non-zero finite `f64` to `sig` (`<= 12`) significant decimal digits using Stata's
/// round-half-away-from-zero rule, returning `(neg, digits[..sig], exp)`.
fn round_sig_half_away(vd: f64, sig: usize) -> (bool, [u8; 12], i32) {
    debug_assert!((1..=12).contains(&sig));
    let neg = vd < 0.0;
    let abs_v = vd.abs();
    if let Some((number, mut exp)) = crate::runtime::exact_digits::nineteen_digits(abs_v) {
        let unit = 10u64.pow(19 - sig as u32);
        let (mut kept, rest) = (number / unit, number % unit);
        // 19 digits on the midpoint may stand for a number beside it.
        if rest != unit / 2 {
            kept += u64::from(rest > unit / 2);
            if kept == 10u64.pow(sig as u32) {
                kept /= 10;
                exp += 1;
            }
            let mut out = [0u8; 12];
            for digit in out[..sig].iter_mut().rev() {
                *digit = (kept % 10) as u8;
                kept /= 10;
            }
            return (neg, out, exp);
        }
    }
    // 25 significant decimal digits (well past `f64`'s 53-bit precision) avoids any binary-to-decimal
    // double-rounding at the `sig`-th half-way midpoint.
    let raw = format!("{abs_v:.24e}");
    let (mant, exp_str) = raw.split_once('e').unwrap_or((&raw, "0"));
    let mut exp: i32 = exp_str.parse().unwrap_or(0);
    let mut digits_all = [0u8; 25];
    let mut idx = 0usize;
    for b in mant.bytes() {
        if b.is_ascii_digit() && idx < digits_all.len() {
            digits_all[idx] = b - b'0';
            idx += 1;
        }
    }
    let mut out = [0u8; 12];
    out[..sig].copy_from_slice(&digits_all[..sig]);
    if digits_all[sig] >= 5 {
        let mut i = sig;
        let mut carry = true;
        while i > 0 && carry {
            i -= 1;
            if out[i] == 9 {
                out[i] = 0;
            } else {
                out[i] += 1;
                carry = false;
            }
        }
        if carry {
            out[0] = 1;
            exp += 1;
        }
    }
    (neg, out, exp)
}

fn format_rounded_sci(neg: bool, digs: &[u8], exp: i32) -> String {
    let mut s = String::with_capacity(digs.len() + 8);
    if neg {
        s.push('-');
    }
    s.push(char::from(b'0' + digs[0]));
    s.push('.');
    for &d in &digs[1..] {
        s.push(char::from(b'0' + d));
    }
    let sign = if exp < 0 { '-' } else { '+' };
    let mag = exp.unsigned_abs();
    if mag >= 100 {
        s.push_str(&format!("e{sign}{mag}"));
    } else {
        s.push_str(&format!("e{sign}{mag:02}"));
    }
    s
}

/// Format a finite numeric cell for `export delimited` (without `datafmt`) matching live
/// StataNow/SE 19.5 storage-type precision rules:
/// - `byte` / `int` / `long`: exact integer (`-4`, `1000`, `1000000`).
/// - `float`: `f32` precision — scientific `%.7e` outside `[1e-5, 1e16)`, exact integer for
///   `[1e7, 1e16)` (every `f32 >= 2^23` is an exact integer), and 8 significant digits rounded
///   half-away-from-zero otherwise with leading `0.` stripped (`.1`, `.33333334`, `.00024414063`).
/// - `double`: Stata's `%18.0g` trimmed — scientific `%.11e` (or `%.10e` when `|v| >= 1e100` or
///   `|v| < 1e-99`, chosen from the unrounded magnitude just like Stata 19.5) outside `[1e-5, 1e16)`,
///   and `%18.0g` fixed notation (exact half-away-from-zero, 16 decimals in `[1e-5, 1)`, 17-char
///   width in `[1, 1e16)`) inside `[1e-5, 1e16)`.
fn format_export_delimited_number(v: f64, storage: StataStorageType) -> String {
    if !v.is_finite() {
        return ".".to_string();
    }
    let normalized = if v == 0.0 { 0.0 } else { v };
    match storage {
        StataStorageType::Byte | StataStorageType::Int | StataStorageType::Long => {
            (normalized as i64).to_string()
        }
        StataStorageType::Float => {
            let vd = f64::from(normalized as f32);
            if vd == 0.0 {
                return "0".to_string();
            }
            let abs_v = vd.abs();
            if (1e7..1e16).contains(&abs_v) {
                return (vd as i64).to_string();
            }
            let (neg, digs, exp) = round_sig_half_away(vd, 8);
            let digs = &digs[..8];
            if !(1e-5..1e16).contains(&abs_v) {
                return format_rounded_sci(neg, digs, exp);
            }
            let mut s = String::with_capacity(16);
            if neg {
                s.push('-');
            }
            if exp < 0 {
                let zeros = (-exp - 1) as usize;
                let mut end = digs.len();
                while end > 0 && digs[end - 1] == 0 {
                    end -= 1;
                }
                s.push('.');
                for _ in 0..zeros {
                    s.push('0');
                }
                for &d in &digs[..end] {
                    s.push(char::from(b'0' + d));
                }
            } else {
                let int_len = (exp + 1) as usize;
                if int_len >= digs.len() {
                    for &d in digs {
                        s.push(char::from(b'0' + d));
                    }
                    for _ in 0..(int_len - digs.len()) {
                        s.push('0');
                    }
                } else {
                    for &d in &digs[..int_len] {
                        s.push(char::from(b'0' + d));
                    }
                    let mut end = digs.len();
                    while end > int_len && digs[end - 1] == 0 {
                        end -= 1;
                    }
                    if end > int_len {
                        s.push('.');
                        for &d in &digs[int_len..end] {
                            s.push(char::from(b'0' + d));
                        }
                    }
                }
            }
            s
        }
        StataStorageType::Double | StataStorageType::Str(_) | StataStorageType::StrL => {
            if normalized == 0.0 {
                return "0".to_string();
            }
            let abs_v = normalized.abs();
            if !(1e-5..1e16).contains(&abs_v) {
                let sig = if !(1e-99..1e100).contains(&abs_v) {
                    11
                } else {
                    12
                };
                let (neg, digs, exp) = round_sig_half_away(normalized, sig);
                return format_rounded_sci(neg, &digs[..sig], exp);
            }
            let mut s = String::with_capacity(24);
            crate::runtime::expr_ext::write_display_trimmed(&mut s, &GENERAL_18, normalized);
            s
        }
    }
}

/// Export-specific `delimiter(...)` parser for `export delimited`: accepts empty (`delimiter()`
/// or `delimiter("")` -> `,`), exact lowercase `tab` (`\t`), or a single-character string (raw
/// or double-quoted). Rejects `comma`, `space`, uppercase `TAB`, multi-char strings, and extra
/// suboptions (`delim(tab, bad)`) with `r(198)`, matching StataNow/SE 19.5.
fn parse_export_delimiter_arg(raw: &str) -> Result<u8, SessionError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(b',');
    }
    let inner = if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    };
    if inner.is_empty() {
        return Ok(b',');
    }
    if inner == "tab" {
        return Ok(b'\t');
    }
    if inner.len() == 1 {
        return Ok(inner.as_bytes()[0]);
    }
    Err(SessionError::syntax(format!("delimiter({raw}) invalid")))
}

pub(crate) fn parse_export_delimited_main(
    main: &str,
) -> Result<
    (
        String,
        String,
        Option<String>,
        Option<crate::commands::InRange>,
    ),
    SessionError,
> {
    let tokens = split_quoted_tokens(main)?;
    if tokens.is_empty() {
        return Err(SessionError::syntax(
            "export delimited requires an output filename",
        ));
    }
    if let Some(using_idx) = tokens.iter().position(|t| t.eq_ignore_ascii_case("using")) {
        if using_idx + 1 >= tokens.len() {
            return Err(SessionError::syntax(
                "invalid `export delimited ... using` syntax",
            ));
        }
        let raw_path = unquote_stata_string(&tokens[using_idx + 1])?;
        let mut combined_parts: Vec<&str> = Vec::with_capacity(tokens.len() - 2);
        combined_parts.extend(tokens[..using_idx].iter().map(String::as_str));
        combined_parts.extend(tokens[using_idx + 2..].iter().map(String::as_str));
        let combined = combined_parts.join(" ");
        let (varlist_raw, if_expr, in_range) = extract_if_in(&combined)?;
        Ok((varlist_raw, raw_path, if_expr, in_range))
    } else {
        let (prefix, if_expr, in_range) = extract_if_in(main)?;
        let prefix_tokens = split_quoted_tokens(&prefix)?;
        if prefix_tokens.len() == 1 {
            Ok((
                String::new(),
                unquote_stata_string(&prefix_tokens[0])?,
                if_expr,
                in_range,
            ))
        } else {
            Err(SessionError::syntax(
                "export delimited expects `[varlist] [if] [in] using <filename>` or `<filename>`",
            ))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ColumnSelection {
    None,
    All,
    Cols(HashSet<usize>),
}

impl ColumnSelection {
    fn contains(&self, col_1based: usize) -> bool {
        match self {
            Self::None => false,
            Self::All => true,
            Self::Cols(set) => set.contains(&col_1based),
        }
    }
}

fn parse_column_selection(raw: &str, opt_name: &str) -> Result<ColumnSelection, SessionError> {
    const MAX_SELECTED_COLS: usize = 120_000;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(SessionError::syntax(format!(
            "{opt_name}() requires an argument"
        )));
    }
    if trimmed.eq_ignore_ascii_case("_all") {
        return Ok(ColumnSelection::All);
    }
    let bad = || {
        SessionError::syntax(format!(
            "invalid {opt_name}({raw}): column numbers must be positive integers"
        ))
    };
    let mut set = HashSet::new();
    let push_col = |set: &mut HashSet<usize>, col: usize| -> Result<(), SessionError> {
        if col == 0 {
            return Err(bad());
        }
        if !set.contains(&col) && set.len() >= MAX_SELECTED_COLS {
            return Err(SessionError::runtime(
                123,
                format!("{opt_name}({raw}) selects too many columns (limit {MAX_SELECTED_COLS})"),
            ));
        }
        set.insert(col);
        Ok(())
    };
    let cleaned = trimmed.replace(',', " ");
    for tok in cleaned.split_whitespace() {
        if let Some((a, b)) = tok.split_once('/') {
            let start: usize = a.parse().map_err(|_| bad())?;
            let end: usize = b.parse().map_err(|_| bad())?;
            if start == 0 || end == 0 {
                return Err(bad());
            }
            if end >= start {
                let count = end - start + 1;
                if count > MAX_SELECTED_COLS {
                    return Err(SessionError::runtime(
                        123,
                        format!(
                            "{opt_name}({raw}) selects too many columns (limit {MAX_SELECTED_COLS})"
                        ),
                    ));
                }
                for col in start..=end {
                    push_col(&mut set, col)?;
                }
            }
        } else if let Some(open) = tok.find('(') {
            let close = tok.find(')').ok_or_else(bad)?;
            if close <= open + 1 {
                return Err(bad());
            }
            let start: usize = tok[..open].parse().map_err(|_| bad())?;
            let step: isize = tok[open + 1..close].parse().map_err(|_| bad())?;
            let end: usize = tok[close + 1..].parse().map_err(|_| bad())?;
            if start == 0 || end == 0 || step == 0 {
                return Err(bad());
            }
            let mut cur = start as i128;
            let step_i = step as i128;
            let end_i = end as i128;
            while (step_i > 0 && cur <= end_i) || (step_i < 0 && cur >= end_i) {
                let col = usize::try_from(cur).map_err(|_| bad())?;
                push_col(&mut set, col)?;
                cur += step_i;
            }
        } else {
            let col: usize = tok.parse().map_err(|_| bad())?;
            push_col(&mut set, col)?;
        }
    }
    Ok(ColumnSelection::Cols(set))
}

#[derive(Debug, Clone, Copy)]
enum VarnamesMode {
    NoNames,
    Row(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HeaderCase {
    Lower,
    Upper,
    Preserve,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BindQuotesMode {
    Loose,
    Strict,
    NoBind,
}

/// `import delimited` looks at the cancel token once per this many lines (or cells of a column).
const DELIMITED_CANCEL_STRIDE: usize = 4096;

/// Non-decreasing positions, four bytes each. Only positions past 4 GiB, which a larger file
/// reaches at some point and then never leaves, take eight.
#[derive(Debug, Default)]
struct Offsets {
    low: Vec<u32>,
    high: Vec<usize>,
}

impl Offsets {
    fn with_capacity(n: usize) -> Self {
        Self {
            low: Vec::with_capacity(n),
            high: Vec::new(),
        }
    }

    fn len(&self) -> usize {
        self.low.len() + self.high.len()
    }

    fn push(&mut self, pos: usize) {
        match u32::try_from(pos) {
            Ok(pos) if self.high.is_empty() => self.low.push(pos),
            _ => self.high.push(pos),
        }
    }

    fn get(&self, idx: usize) -> usize {
        match self.low.get(idx) {
            Some(&pos) => pos as usize,
            None => self.high[idx - self.low.len()],
        }
    }

    /// Item `idx` runs from the end of the item before it to its own end.
    fn span(&self, idx: usize) -> Range<usize> {
        let start = if idx == 0 { 0 } else { self.get(idx - 1) };
        start..self.get(idx)
    }
}

/// The cells of a delimited file: their text back to back in one buffer, without delimiters, line
/// ends and stripped quotes, and one offset per cell. Nothing is allocated per cell, so the whole
/// table is about as large as the file plus four bytes per cell.
struct DelimitedTable {
    text: String,
    /// Where cell `i` ends in `text`.
    cell_ends: Offsets,
    /// The number of cells up to and including physical line `i`. A blank line has no cells.
    line_ends: Offsets,
    /// `colrange()` as 0-based first column and end.
    col_window: Range<usize>,
}

impl DelimitedTable {
    fn parse(
        text: String,
        delim: u8,
        collapse_delim: bool,
        bind_quotes: BindQuotesMode,
        strip_quotes: StripQuotesMode,
        resolved: &Path,
        cancel: &CancelToken,
    ) -> Result<Self, SessionError> {
        let mut bytes = text.into_bytes();
        // Every cell ends at a delimiter, at a line end or at the end of the file.
        let (mut max_cells, mut max_lines) = (1usize, 1usize);
        for &b in &bytes {
            let is_line_end = b == b'\n' || b == b'\r';
            max_cells += usize::from(is_line_end || b == delim);
            max_lines += usize::from(is_line_end);
        }
        let mut cells = DelimitedCells {
            text_len: 0,
            cell_ends: Offsets::with_capacity(max_cells),
            line_ends: Offsets::with_capacity(max_lines),
        };
        if bind_quotes == BindQuotesMode::Strict {
            if collapse_delim {
                let len = collapse_unquoted_delimiters(&mut bytes, delim);
                bytes.truncate(len);
            }
            if strip_quotes == StripQuotesMode::No {
                parse_strict_delimited_preserve_quotes(&mut bytes, delim, &mut cells, cancel)?;
            } else {
                bytes = parse_strict_delimited(
                    &bytes,
                    delim,
                    strip_quotes,
                    &mut cells,
                    resolved,
                    cancel,
                )?;
            }
        } else {
            let mut at = 0usize;
            while at < bytes.len() {
                if cells
                    .line_ends
                    .len()
                    .is_multiple_of(DELIMITED_CANCEL_STRIDE)
                {
                    cancel.check()?;
                }
                // Physical lines end at `\r\n`, `\n` or `\r`.
                let mut end = bytes[at..]
                    .iter()
                    .position(|&b| b == b'\n' || b == b'\r')
                    .map_or(bytes.len(), |len| at + len);
                let next = if bytes[end..].starts_with(b"\r\n") {
                    end + 2
                } else {
                    end + 1
                };
                if at < end {
                    if collapse_delim {
                        end = at + collapse_unquoted_delimiters(&mut bytes[at..end], delim);
                    }
                    if bytes[at..end].contains(&b'"') {
                        parse_single_delimited_line(
                            &mut bytes,
                            at..end,
                            delim,
                            bind_quotes == BindQuotesMode::Loose,
                            strip_quotes,
                            &mut cells,
                        );
                    } else {
                        let mut start = at;
                        for i in at..=end {
                            if i == end || bytes[i] == delim {
                                bytes.copy_within(start..i, cells.text_len);
                                cells.text_len += i - start;
                                cells.end_cell();
                                start = i + 1;
                            }
                        }
                    }
                }
                cells.end_line();
                at = next;
            }
        }
        bytes.truncate(cells.text_len);
        bytes.shrink_to_fit();
        let text = String::from_utf8(bytes)
            .map_err(|e| csv_parse_error(resolved, &format!("invalid UTF-8 ({e})")))?;
        Ok(Self {
            text,
            cell_ends: cells.cell_ends,
            line_ends: cells.line_ends,
            col_window: 0..usize::MAX,
        })
    }

    fn select_columns(mut self, col_range: Option<(Option<usize>, Option<usize>)>) -> Self {
        let (first, last) = col_range.unwrap_or((None, None));
        self.col_window = first.unwrap_or(1) - 1..last.unwrap_or(usize::MAX);
        self
    }

    fn n_lines(&self) -> usize {
        self.line_ends.len()
    }

    /// The lines among `lines` that are not blank.
    fn rows(&self, lines: Range<usize>) -> impl Iterator<Item = usize> + '_ {
        lines.filter(|&line| !self.line_ends.span(line).is_empty())
    }

    /// The cells of a line inside `colrange()`.
    fn cells(&self, line: usize) -> Range<usize> {
        let all = self.line_ends.span(line);
        let lo = self.col_window.start.min(all.len());
        let hi = self.col_window.end.min(all.len()).max(lo);
        all.start + lo..all.start + hi
    }

    fn width(&self, line: usize) -> usize {
        self.cells(line).len()
    }

    /// Cell `col` of a line, counted from the start of `colrange()`; `""` past the end of the line.
    fn cell(&self, line: usize, col: usize) -> &str {
        let cells = self.cells(line);
        if col < cells.len() {
            &self.text[self.cell_ends.span(cells.start + col)]
        } else {
            ""
        }
    }

    /// Append column `col` of `rows` to `out`.
    fn gather<'a>(
        &'a self,
        rows: impl Iterator<Item = usize>,
        col: usize,
        out: &mut Vec<&'a str>,
        cancel: &CancelToken,
    ) -> Result<(), SessionError> {
        for line in rows {
            if out.len().is_multiple_of(DELIMITED_CANCEL_STRIDE) {
                cancel.check()?;
            }
            out.push(self.cell(line, col));
        }
        Ok(())
    }

    /// The narrowest type that holds column `col` of `rows`; `None` if one of the cells is text.
    fn numeric_type(
        &self,
        rows: impl Iterator<Item = usize>,
        col: usize,
        as_double: bool,
        cancel: &CancelToken,
    ) -> Result<Option<StataStorageType>, SessionError> {
        let mut ty = StataStorageType::Byte;
        for (i, line) in rows.enumerate() {
            if i.is_multiple_of(DELIMITED_CANCEL_STRIDE) {
                cancel.check()?;
            }
            match parse_delimited_cell(self.cell(line, col)) {
                Some(n) => ty = wider_delimited_type(ty, n, as_double),
                None => return Ok(None),
            }
        }
        Ok(Some(ty))
    }

    /// Read every column that has a start type and turns out to be all numbers, each cell once.
    ///
    /// The file is read in blocks of lines, all columns of a block after each other: one column at
    /// a time would fetch the whole text from main memory again for every column.
    fn read_numeric_columns(
        &self,
        lines: Range<usize>,
        n_obs: usize,
        start_types: &[Option<StataStorageType>],
        as_double: bool,
        cancel: &CancelToken,
    ) -> Result<Vec<Option<ColumnData>>, SessionError> {
        const CELLS_PER_BLOCK: usize = 32 * 1024;
        let new_column = |ty| ColumnData::with_capacity_for_concat(ty, n_obs, 0);
        let mut columns: Vec<Option<ColumnData>> =
            start_types.iter().map(|ty| ty.map(new_column)).collect();
        let lines_per_block = (CELLS_PER_BLOCK / columns.len().max(1)).max(1);
        for block_start in lines.clone().step_by(lines_per_block) {
            cancel.check()?;
            let block = block_start..lines.end.min(block_start + lines_per_block);
            for (col, slot) in columns.iter_mut().enumerate() {
                let Some(data) = slot else { continue };
                for line in self.rows(block.clone()) {
                    let Some(n) = parse_delimited_cell(self.cell(line, col)) else {
                        *slot = None;
                        break;
                    };
                    let old_type = data.storage_type();
                    let new_type = wider_delimited_type(old_type, n, as_double);
                    if new_type != old_type {
                        let narrow = std::mem::replace(data, new_column(new_type));
                        if old_type == StataStorageType::Float {
                            // `float` has rounded the cells so far, so they are read again.
                            for line in self.rows(lines.start..line) {
                                if let Some(n) = parse_delimited_cell(self.cell(line, col)) {
                                    push_delimited_number(data, n);
                                }
                            }
                        } else {
                            for n in (0..narrow.len()).filter_map(|row| narrow.get_num(row)) {
                                push_delimited_number(data, n);
                            }
                        }
                    }
                    push_delimited_number(data, n);
                }
            }
        }
        Ok(columns)
    }
}

/// Write side of a [`DelimitedTable`]. The parsers read a buffer from left to right and write the
/// cells back to the front of the same buffer ([`parse_strict_delimited`] excepted). A cell never
/// needs more bytes than it was read from, so writing cannot overtake reading.
struct DelimitedCells {
    text_len: usize,
    cell_ends: Offsets,
    line_ends: Offsets,
}

impl DelimitedCells {
    fn put(&mut self, text: &mut [u8], b: u8) {
        text[self.text_len] = b;
        self.text_len += 1;
    }

    /// Where the cell being written starts.
    fn cell_start(&self) -> usize {
        self.cell_ends
            .len()
            .checked_sub(1)
            .map_or(0, |last| self.cell_ends.get(last))
    }

    fn end_cell(&mut self) {
        self.cell_ends.push(self.text_len);
    }

    fn end_line(&mut self) {
        self.line_ends.push(self.cell_ends.len());
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StripQuotesMode {
    Default,
    Yes,
    No,
}

fn csv_parse_error(resolved: &Path, reason: &dyn std::fmt::Display) -> SessionError {
    SessionError::IoError {
        message: format!("CSV parse error in {}: {reason}", resolved.display()),
        rc: 610,
    }
}

/// Multi-line `bindquotes(strict)` parser. The `csv` reader borrows its input, so this one returns
/// the cells' text in a new buffer.
fn parse_strict_delimited(
    content: &[u8],
    delim: u8,
    strip_quotes: StripQuotesMode,
    cells: &mut DelimitedCells,
    resolved: &Path,
    cancel: &CancelToken,
) -> Result<Vec<u8>, SessionError> {
    let mut reader = csv::ReaderBuilder::new()
        .has_headers(false)
        .delimiter(delim)
        .flexible(true)
        .from_reader(content);
    let mut text = Vec::with_capacity(content.len());
    let mut record = csv::ByteRecord::new();
    while reader
        .read_byte_record(&mut record)
        .map_err(|e| csv_parse_error(resolved, &e))?
    {
        if cells
            .line_ends
            .len()
            .is_multiple_of(DELIMITED_CANCEL_STRIDE)
        {
            cancel.check()?;
        }
        for field in &record {
            // `\r\n` inside a cell becomes `\r`.
            let mut prev = 0u8;
            for &b in field {
                let dropped = (b == b'\n' && prev == b'\r')
                    || (b == b'"' && strip_quotes == StripQuotesMode::Yes);
                if !dropped {
                    text.push(b);
                }
                prev = b;
            }
            cells.text_len = text.len();
            cells.end_cell();
        }
        cells.end_line();
    }
    Ok(text)
}

/// Multi-line `bindquotes(strict) stripquotes(no)` parser that binds quotes across embedded
/// newlines while preserving every quote character verbatim (matching black-box Stata 19.5).
fn parse_strict_delimited_preserve_quotes(
    text: &mut [u8],
    delim: u8,
    cells: &mut DelimitedCells,
    cancel: &CancelToken,
) -> Result<(), SessionError> {
    let mut in_quotes = false;
    let mut row_is_empty = true;
    let mut i = 0usize;
    while i < text.len() {
        let b = text[i];
        if in_quotes {
            if b == b'"' {
                if text.get(i + 1) == Some(&b'"') {
                    cells.put(text, b'"');
                    cells.put(text, b'"');
                    i += 2;
                    continue;
                }
                in_quotes = false;
                cells.put(text, b'"');
            } else if b == b'\r' && text.get(i + 1) == Some(&b'\n') {
                cells.put(text, b'\r');
                i += 2;
                continue;
            } else {
                cells.put(text, b);
            }
            i += 1;
        } else if b == b'"' {
            in_quotes = true;
            cells.put(text, b'"');
            i += 1;
        } else if b == delim {
            cells.end_cell();
            row_is_empty = false;
            i += 1;
        } else if b == b'\n' || b == b'\r' {
            if b == b'\r' && text.get(i + 1) == Some(&b'\n') {
                i += 1;
            }
            if !row_is_empty || cells.text_len > cells.cell_start() {
                if cells
                    .line_ends
                    .len()
                    .is_multiple_of(DELIMITED_CANCEL_STRIDE)
                {
                    cancel.check()?;
                }
                cells.end_cell();
                cells.end_line();
                row_is_empty = true;
            }
            i += 1;
        } else {
            cells.put(text, b);
            i += 1;
        }
    }
    if !row_is_empty || cells.text_len > cells.cell_start() {
        cells.end_cell();
        cells.end_line();
    }
    Ok(())
}

/// Parse one physical delimited line of `text` into cells.
fn parse_single_delimited_line(
    text: &mut [u8],
    line: Range<usize>,
    delim: u8,
    bind_quotes: bool,
    strip_quotes: StripQuotesMode,
    cells: &mut DelimitedCells,
) {
    // Black-box Stata 19.5 `bindquotes(loose|nobind)` x `stripquotes(default|yes|no)`:
    // - `stripquotes(no)`: preserve every quote verbatim.
    // - `stripquotes(yes)`: strip every `"` byte from every field after splitting.
    // - `stripquotes(default)` + `bindquotes(loose)`: any `"` toggles `in_quotes`; while
    //   `in_quotes`, `""` collapses to a single `"`; at field end, if the field opened with `"`,
    //   strip that opening `"` and (if the final byte was a closing quote transition, not an
    //   escaped `""` at EOL) strip the closing `"`.
    // - `stripquotes(default)` + `bindquotes(nobind)`: collapse runs of consecutive `"` to `"`.
    let finish_field = |text: &mut [u8], closed_quote_at_end: bool, cells: &mut DelimitedCells| {
        let start = cells.cell_start();
        match strip_quotes {
            StripQuotesMode::Default if bind_quotes => {
                if text[start..cells.text_len].starts_with(b"\"") {
                    text.copy_within(start + 1..cells.text_len, start);
                    cells.text_len -= 1;
                    if closed_quote_at_end && cells.text_len > start {
                        cells.text_len -= 1;
                    }
                }
            }
            StripQuotesMode::Yes | StripQuotesMode::Default => {
                let written = std::mem::replace(&mut cells.text_len, start);
                let mut prev_q = false;
                for i in start..written {
                    let is_q = text[i] == b'"';
                    if !is_q || (strip_quotes == StripQuotesMode::Default && !prev_q) {
                        cells.put(text, text[i]);
                    }
                    prev_q = is_q;
                }
            }
            StripQuotesMode::No => {}
        }
        cells.end_cell();
    };
    let mut i = line.start;
    let mut in_quotes = false;
    let mut closed_quote_at_end = false;
    while i < line.end {
        let b = text[i];
        if in_quotes {
            if b == b'"' {
                if i + 1 < line.end && text[i + 1] == b'"' {
                    match strip_quotes {
                        StripQuotesMode::Default => cells.put(text, b'"'),
                        StripQuotesMode::Yes => {}
                        StripQuotesMode::No => {
                            cells.put(text, b'"');
                            cells.put(text, b'"');
                        }
                    }
                    closed_quote_at_end = false;
                    i += 2;
                    continue;
                }
                in_quotes = false;
                cells.put(text, b'"');
                closed_quote_at_end = true;
            } else {
                cells.put(text, b);
                closed_quote_at_end = false;
            }
            i += 1;
        } else if bind_quotes && b == b'"' {
            in_quotes = true;
            cells.put(text, b'"');
            closed_quote_at_end = false;
            i += 1;
        } else if b == delim {
            finish_field(text, closed_quote_at_end, cells);
            closed_quote_at_end = false;
            i += 1;
        } else {
            cells.put(text, b);
            closed_quote_at_end = false;
            i += 1;
        }
    }
    finish_field(text, closed_quote_at_end, cells);
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum HeaderCandidate {
    Valid(String),
    Fallback,
    ErrorRc198(String),
}

/// Split `delimiter(spec[, subopt])` on the first top-level comma outside double quotes.
fn split_delimiter_spec(raw: &str) -> (&str, Option<&str>) {
    let mut in_quotes = false;
    for (idx, ch) in raw.char_indices() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ',' if !in_quotes => return (&raw[..idx], Some(&raw[idx + 1..])),
            _ => {}
        }
    }
    (raw, None)
}

fn parse_import_delimiter_arg(raw: &str) -> Result<(u8, bool), SessionError> {
    let (spec, subopt) = split_delimiter_spec(raw);
    let delim = parse_delimiter_arg(spec)?;
    let mut collapse = false;
    if let Some(rest) = subopt {
        for word in rest.split_whitespace() {
            if word.eq_ignore_ascii_case("collapse") {
                collapse = true;
            } else if !word.eq_ignore_ascii_case("asstring") {
                return Err(SessionError::syntax(format!(
                    "unsupported delimiter suboption {word}"
                )));
            }
        }
    }
    Ok((delim, collapse))
}

fn parse_delimiter_arg(raw: &str) -> Result<u8, SessionError> {
    let (first, _) = split_delimiter_spec(raw);
    let first = first.trim();
    let lower = first.to_ascii_lowercase();
    if lower == "tab" {
        return Ok(b'\t');
    }
    if lower == "comma" {
        return Ok(b',');
    }
    if lower == "space" || lower == "whitespace" {
        return Ok(b' ');
    }
    let unquoted = unquote_stata_string(first)?;
    if unquoted == "\\t" || unquoted.eq_ignore_ascii_case("tab") {
        return Ok(b'\t');
    }
    let bytes = unquoted.as_bytes();
    if bytes.len() == 1 {
        Ok(bytes[0])
    } else {
        Err(SessionError::syntax(format!(
            "unsupported delimiter({raw}): expected a single-byte delimiter, comma, tab, or space"
        )))
    }
}

/// Collapse consecutive `delim` bytes outside double quotes into a single `delim`, in place;
/// returns the new length.
fn collapse_unquoted_delimiters(content: &mut [u8], delim: u8) -> usize {
    let mut len = 0usize;
    let mut in_quotes = false;
    let mut prev_delim = false;
    for i in 0..content.len() {
        let b = content[i];
        let is_delim = !in_quotes && b == delim && b != b'"' && b != b'\n' && b != b'\r';
        if b == b'"' {
            in_quotes = !in_quotes;
        }
        if !(is_delim && prev_delim) {
            content[len] = b;
            len += 1;
        }
        prev_delim = is_delim;
    }
    len
}

/// Auto-detect delimiter from the first non-empty line, matching Stata 19.5's frequency count
/// across `,`, `\t`, `|`, `;` with tie-break priority `,` > `\t` > `|` > `;`.
fn detect_delimiter(content: &[u8]) -> u8 {
    let first_line = content
        .split(|&b| b == b'\n' || b == b'\r')
        .find(|line| !line.is_empty())
        .unwrap_or(&[]);
    let candidates = [b',', b'\t', b'|', b';'];
    let mut counts = [0usize; 4];
    let mut in_quotes = false;
    for &b in first_line {
        if b == b'"' {
            in_quotes = !in_quotes;
        } else if !in_quotes && let Some(pos) = candidates.iter().position(|&c| c == b) {
            counts[pos] += 1;
        }
    }
    let mut best_idx = 0usize;
    let mut best_count = counts[0];
    for (i, &c) in counts.iter().enumerate().skip(1) {
        if c > best_count {
            best_idx = i;
            best_count = c;
        }
    }
    if best_count > 0 {
        candidates[best_idx]
    } else {
        b','
    }
}

/// Reserved names that Stata 19.5 `import delimited` replaces with `v#` (matching exact case,
/// including `str0`..`str99999` and `strL`, while `_cons` and `_se` fail with `r(198)`).
fn is_import_delimited_reserved(name: &str) -> bool {
    matches!(
        name,
        "_b" | "_coef"
            | "_n"
            | "_N"
            | "_pi"
            | "_pred"
            | "_rc"
            | "byte"
            | "int"
            | "long"
            | "float"
            | "double"
            | "strL"
            | "if"
            | "in"
            | "using"
            | "with"
    ) || name
        .strip_prefix("str")
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

/// Sanitize a single raw header cell into a Stata variable-name candidate:
/// strip leading whitespace and digits, keep Unicode letters/digits and `_`, require the
/// resulting name to begin with a letter or `_` (so `1.5a` -> `5a` -> `v#`, while `1st col`
/// -> `stcol` and `1 2a` -> `a`), truncate to 32 Unicode characters, apply `case`, reject
/// `_cons`/`_se` with `r(198)`, and route empty or reserved names to the `v#` fallback.
fn clean_header_candidate(raw: &str, case: HeaderCase) -> HeaderCandidate {
    let trimmed = raw.trim_start_matches(|c: char| c.is_whitespace() || c.is_numeric());
    let pre: String = trimmed
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_')
        .take(32)
        .collect();
    let Some(first) = pre.chars().next() else {
        return HeaderCandidate::Fallback;
    };
    if !(first.is_alphabetic() || first == '_') {
        return HeaderCandidate::Fallback;
    }
    let post = match case {
        HeaderCase::Lower => pre.to_lowercase(),
        HeaderCase::Upper => pre.to_uppercase(),
        HeaderCase::Preserve => pre.clone(),
    };
    if post == "_cons" || post == "_se" {
        return HeaderCandidate::ErrorRc198(post);
    }
    if is_import_delimited_reserved(&pre) || is_import_delimited_reserved(&post) {
        return HeaderCandidate::Fallback;
    }
    HeaderCandidate::Valid(post)
}

/// Black-box Stata 19.5 auto-header rule: row 1 provides variable names iff at least one column
/// has a non-numeric, valid-identifier (non-empty, non-reserved) cell in row 1 over data cells
/// that are all numeric or missing (vacuously true for header-only 1-row files).
fn detect_header_row(
    table: &DelimitedTable,
    first_line: usize,
    n_cols: usize,
    case: HeaderCase,
    cancel: &CancelToken,
) -> Result<bool, SessionError> {
    for col in 0..n_cols {
        let head = table.cell(first_line, col);
        if parse_delimited_cell(head).is_some() {
            continue;
        }
        if matches!(
            clean_header_candidate(head, case),
            HeaderCandidate::Fallback
        ) {
            continue;
        }
        let data = table.rows(first_line + 1..table.n_lines());
        if table.numeric_type(data, col, false, cancel)?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn sanitize_header_names(
    raw: &[String],
    case: HeaderCase,
) -> Result<Vec<(String, Option<String>)>, SessionError> {
    let mut out = Vec::with_capacity(raw.len());
    let mut used = HashSet::new();
    let v_prefix = if case == HeaderCase::Upper { "V" } else { "v" };

    for (idx, cell) in raw.iter().enumerate() {
        let fallback = format!("{v_prefix}{}", idx + 1);
        let name = match clean_header_candidate(cell, case) {
            HeaderCandidate::ErrorRc198(bad) => {
                return Err(SessionError::runtime(198, format!("{bad} invalid name")));
            }
            HeaderCandidate::Valid(cand) if !used.contains(&cand) => cand,
            _ => {
                if used.contains(&fallback) {
                    return Err(SessionError::runtime(
                        198,
                        format!("variable {fallback} already defined"),
                    ));
                }
                fallback
            }
        };
        used.insert(name.clone());
        let label = if !cell.is_empty() && name != *cell {
            Some(truncate_utf8_bytes(cell, 80).to_string())
        } else {
            None
        };
        out.push((name, label));
    }
    Ok(out)
}

/// Parse one `import delimited` cell as numeric/missing (`None` means string).
///
/// Black-box Stata 19.5:
/// - Empty `""` (unquoted or quoted) is system missing `.`.
/// - Non-empty whitespace-only cells (`" "`, `"  "`, `"\t"`, `"\u{a0}"`) are STRINGS, never `.`.
/// - Untrimmed `.` and `.a`..`.z` preserve their exact missing tag; ASCII space/tab padded
///   `.`/`.a`..`.z` and exact-case `NaN`/`Infinity`/`-Infinity`/`+Infinity` become `.`.
/// - ASCII space/tab padded finite numbers (including Fortran `d`/`D` exponents) are numeric;
///   numeric overflow (`1e309`) becomes `.`.
fn parse_delimited_cell(raw: &str) -> Option<StataNum> {
    if raw.is_empty() {
        return Some(StataNum::Missing(StataMissing::Dot));
    }
    // Most cells are plain numbers, for which none of the rules above apply.
    let mut has_digit = false;
    let is_plain = raw.bytes().all(|b| {
        has_digit |= b.is_ascii_digit();
        b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E')
    });
    if is_plain && has_digit {
        return raw.parse::<f64>().ok().map(delimited_number);
    }
    if raw.chars().all(char::is_whitespace) {
        return None;
    }
    if let Some(tag) = StataMissing::parse_tag(raw) {
        return Some(StataNum::Missing(tag));
    }
    let trimmed = raw.trim_matches(|c| c == ' ' || c == '\t');
    if trimmed.is_empty() {
        return None;
    }
    if StataMissing::parse_tag(trimmed).is_some()
        || matches!(trimmed, "NaN" | "Infinity" | "-Infinity" | "+Infinity")
    {
        return Some(StataNum::Missing(StataMissing::Dot));
    }
    if !trimmed
        .bytes()
        .all(|b| b.is_ascii_digit() || b"+-.eEdD".contains(&b))
    {
        return None;
    }
    let v = if trimmed.contains(['d', 'D']) {
        trimmed.replace(['d', 'D'], "e").parse::<f64>().ok()?
    } else {
        trimmed.parse::<f64>().ok()?
    };
    Some(delimited_number(v))
}

fn delimited_number(v: f64) -> StataNum {
    if !v.is_finite() || !(MIN_STATA_DOUBLE..=MAX_STATA_DOUBLE).contains(&v) {
        StataNum::Missing(StataMissing::Dot)
    } else {
        StataNum::Finite(if v == 0.0 { 0.0 } else { v })
    }
}

fn delimited_value_type(v: f64, as_double: bool) -> StataStorageType {
    if v.fract() == 0.0 {
        if (f64::from(MIN_STATA_BYTE)..=f64::from(MAX_STATA_BYTE)).contains(&v) {
            StataStorageType::Byte
        } else if (f64::from(MIN_STATA_INT)..=f64::from(MAX_STATA_INT)).contains(&v) {
            StataStorageType::Int
        } else if (f64::from(MIN_STATA_LONG)..=f64::from(MAX_STATA_LONG)).contains(&v) {
            StataStorageType::Long
        } else {
            StataStorageType::Double
        }
    } else if as_double || !(f64::from(MIN_STATA_FLOAT)..=f64::from(MAX_STATA_FLOAT)).contains(&v) {
        StataStorageType::Double
    } else {
        StataStorageType::Float
    }
}

fn delimited_numeric_rank(ty: StataStorageType) -> u8 {
    match ty {
        StataStorageType::Byte => 0,
        StataStorageType::Int => 1,
        StataStorageType::Long => 2,
        StataStorageType::Float => 3,
        _ => 4,
    }
}

/// `ty`, or the type `n` needs if that is wider.
fn wider_delimited_type(ty: StataStorageType, n: StataNum, as_double: bool) -> StataStorageType {
    if let StataNum::Finite(v) = n {
        let needed = delimited_value_type(v, as_double);
        if delimited_numeric_rank(needed) > delimited_numeric_rank(ty) {
            return needed;
        }
    }
    ty
}

fn push_delimited_number(column: &mut ColumnData, n: StataNum) {
    match column {
        ColumnData::Byte(cells) => cells.push(n.to_packed_byte()),
        ColumnData::Int(cells) => cells.push(n.to_packed_int()),
        ColumnData::Long(cells) => cells.push(n.to_packed_long()),
        ColumnData::Float(cells) => cells.push(n.to_packed_float()),
        ColumnData::Double(cells) => cells.push(n.to_packed_double()),
        ColumnData::Str(_) | ColumnData::StrL(_) => unreachable!("only numeric columns get here"),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StrlScanMode {
    Standard,
    ExplicitNonamesRow1,
    AutoHeaderlessWithHeaderCheck,
}

#[derive(Clone, Copy)]
struct DelimitedStrlConfig {
    as_double: bool,
    strl_scan_mode: StrlScanMode,
    allow_strl_heuristic: bool,
    v17_or_newer: bool,
    include_scan_in_width: bool,
}

fn build_delimited_string_column(
    scan_cells: &[&str],
    data_cells: &[&str],
    cfg: DelimitedStrlConfig,
    is_stringcol: bool,
) -> ColumnData {
    let data_max_bytes = data_cells.iter().map(|s| s.len()).max().unwrap_or(1).max(1);
    let width_bytes = if cfg.include_scan_in_width {
        scan_cells
            .iter()
            .chain(data_cells.iter())
            .map(|s| s.len())
            .max()
            .unwrap_or(1)
            .max(1)
    } else {
        data_max_bytes
    };
    let promote_strl =
        delimited_should_promote_strl(scan_cells, data_max_bytes, width_bytes, cfg, is_stringcol);
    build_delimited_string_column_with_width(data_cells, width_bytes, promote_strl)
}

/// Black-box Stata 19.5 `import delimited` `strL` memory-heuristic promotion.
///
/// Promotes a string column to `strL` (format `%9s`) whenever `data_max_bytes > 2045`, or (under
/// `version >= 16.0`) when `scan_max > 74` and fixed-width storage exceeds `strL` pointer + GSO
/// overhead: `(scan_max - 74) * (count + 1) > sum + 1`.
///
/// While scanning top-to-bottom, Stata skips empty cells until entering string mode. While still
/// in numeric mode, each non-empty numeric cell adds its type rank (`byte`=1, `int`=2, `long`=3,
/// `float`=4, `double`=5) and increments `count`; once `double` is reached, subsequent numeric
/// cells are skipped until a non-numeric string cell switches the column to string mode, after
/// which every cell (including empties) adds its UTF-8 byte length and increments `count`.
///
/// First-row inspection rules (verified against Stata 19.5):
/// - Explicit `varnames(nonames)` starting at row 1 (non-`stringcols`): peeks row 0 only when
///   non-empty and non-numeric (entering string mode), then scans all rows `0..N`.
/// - Auto-detected headerless files whose row 0 contains any alphabetic or non-numeric cell:
///   for non-`stringcols`, feeds row 0 only if non-empty and non-numeric and then resets string
///   mode before scanning `1..N`; for `stringcols`, skips row 0 and scans `1..N`.
fn delimited_should_promote_strl(
    cells: &[&str],
    data_max_bytes: usize,
    width_bytes: usize,
    cfg: DelimitedStrlConfig,
    is_stringcol: bool,
) -> bool {
    const STRL_THRESHOLD_BYTES: usize = 74;
    if data_max_bytes > usize::from(MAX_FIXED_STR_WIDTH) {
        return true;
    }
    if !cfg.allow_strl_heuristic || width_bytes <= STRL_THRESHOLD_BYTES || cells.is_empty() {
        return false;
    }
    let mut in_string = false;
    let mut seen_double = false;
    let mut count: u128 = 0;
    let mut sum: u128 = 0;
    let mut scan_max: usize = 0;

    let mut feed_row = |raw: &str, reset_string_after: bool| {
        let len = raw.len();
        if in_string {
            count += 1;
            sum += len as u128;
            scan_max = scan_max.max(len);
        } else if !raw.is_empty() {
            match parse_delimited_cell(raw) {
                Some(StataNum::Finite(v)) => {
                    if !seen_double {
                        let rank = u128::from(delimited_numeric_rank(delimited_value_type(
                            v,
                            cfg.as_double,
                        ))) + 1;
                        count += 1;
                        sum += rank;
                        scan_max = scan_max.max(if cfg.v17_or_newer { len } else { rank as usize });
                        if rank == 5 {
                            seen_double = true;
                        }
                    }
                }
                Some(StataNum::Missing(_)) => {
                    if !seen_double {
                        count += 1;
                        sum += 1;
                        scan_max = scan_max.max(if cfg.v17_or_newer { len } else { 1 });
                    }
                }
                None => {
                    in_string = true;
                    count += 1;
                    sum += len as u128;
                    scan_max = scan_max.max(len);
                }
            }
        }
        if reset_string_after {
            in_string = false;
        }
    };

    match cfg.strl_scan_mode {
        StrlScanMode::ExplicitNonamesRow1 if !is_stringcol => {
            if let Some(&first) = cells.first()
                && !first.is_empty()
                && parse_delimited_cell(first).is_none()
            {
                feed_row(first, false);
            }
            for &raw in cells {
                feed_row(raw, false);
            }
        }
        StrlScanMode::AutoHeaderlessWithHeaderCheck => {
            if !is_stringcol
                && let Some(&first) = cells.first()
                && !first.is_empty()
                && parse_delimited_cell(first).is_none()
            {
                feed_row(first, true);
            }
            for &raw in &cells[1..] {
                feed_row(raw, false);
            }
        }
        _ => {
            for &raw in cells {
                feed_row(raw, false);
            }
        }
    }

    if scan_max <= STRL_THRESHOLD_BYTES {
        return false;
    }
    let excess = (scan_max - STRL_THRESHOLD_BYTES) as u128;
    excess.saturating_mul(count + 1) > sum.saturating_add(1)
}

fn build_delimited_string_column_with_width(
    data_cells: &[&str],
    max_bytes: usize,
    promote_strl: bool,
) -> ColumnData {
    if promote_strl {
        ColumnData::StrL(
            data_cells
                .iter()
                .map(|&s| {
                    if s.as_bytes().contains(&0) {
                        StrLValue::Binary(s.as_bytes().to_vec())
                    } else {
                        StrLValue::Text(s.to_string())
                    }
                })
                .collect(),
        )
    } else {
        let mut column = FixedStrColumn::with_capacity_and_bytes(
            max_bytes as u16,
            data_cells.len(),
            data_cells.iter().map(|s| s.len()).sum(),
        );
        for s in data_cells {
            column.push_bytes(s.as_bytes());
        }
        ColumnData::Str(column)
    }
}

fn build_delimited_numeric_column(data_cells: &[&str], as_double: bool) -> ColumnData {
    let mut parsed_data = Vec::with_capacity(data_cells.len());
    let mut col_type = StataStorageType::Byte;
    let mut any_coerced_text = false;
    for &raw in data_cells {
        match parse_delimited_cell(raw) {
            Some(StataNum::Finite(v)) => {
                let ty = delimited_value_type(v, as_double);
                if delimited_numeric_rank(ty) > delimited_numeric_rank(col_type) {
                    col_type = ty;
                }
                parsed_data.push(StataNum::Finite(v));
            }
            Some(StataNum::Missing(tag)) => {
                parsed_data.push(StataNum::Missing(tag));
            }
            None => {
                any_coerced_text = true;
                parsed_data.push(StataNum::Missing(StataMissing::Dot));
            }
        }
    }
    if any_coerced_text || as_double {
        col_type = StataStorageType::Double;
    }
    match col_type {
        StataStorageType::Byte => ColumnData::Byte(
            parsed_data
                .into_iter()
                .map(|n| match n {
                    StataNum::Finite(v) => PackedByte::finite(v as i8),
                    StataNum::Missing(tag) => PackedByte::missing(tag),
                })
                .collect(),
        ),
        StataStorageType::Int => ColumnData::Int(
            parsed_data
                .into_iter()
                .map(|n| match n {
                    StataNum::Finite(v) => PackedInt::finite(v as i16),
                    StataNum::Missing(tag) => PackedInt::missing(tag),
                })
                .collect(),
        ),
        StataStorageType::Long => ColumnData::Long(
            parsed_data
                .into_iter()
                .map(|n| match n {
                    StataNum::Finite(v) => PackedLong::finite(v as i32),
                    StataNum::Missing(tag) => PackedLong::missing(tag),
                })
                .collect(),
        ),
        StataStorageType::Float => ColumnData::Float(
            parsed_data
                .into_iter()
                .map(|n| match n {
                    StataNum::Finite(v) => StataNum::Finite(v).to_packed_float(),
                    StataNum::Missing(tag) => PackedFloat::missing(tag),
                })
                .collect(),
        ),
        _ => ColumnData::Double(
            parsed_data
                .into_iter()
                .map(|n| match n {
                    StataNum::Finite(v) => PackedDouble::from_f64_lossy(v),
                    StataNum::Missing(tag) => PackedDouble::missing(tag),
                })
                .collect(),
        ),
    }
}

pub(crate) fn write_session_bytes_atomically(
    session: &StataSession,
    path: &Path,
    bytes: &[u8],
    replace: bool,
) -> Result<(), SessionError> {
    if let Some(mem_fs) = session.memory_fs() {
        return mem_fs
            .write_bytes(path, bytes, replace, true)
            .map_err(|err| match err.kind() {
                std::io::ErrorKind::AlreadyExists => {
                    SessionError::runtime(602, format!("file {} already exists", path.display()))
                }
                _ => SessionError::IoError {
                    message: format!("failed to write {}: {err}", path.display()),
                    rc: 603,
                },
            });
    }
    write_bytes_atomically(path, bytes, replace)
}

pub(crate) fn write_bytes_atomically(
    path: &Path,
    bytes: &[u8],
    replace: bool,
) -> Result<(), SessionError> {
    if path.is_dir() {
        return Err(SessionError::IoError {
            message: format!("file {} could not be opened", path.display()),
            rc: 603,
        });
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|e| SessionError::IoError {
        message: format!("failed to create directory {}: {e}", parent.display()),
        rc: 603,
    })?;

    let seq = EXPORT_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("export");
    let tmp_path: PathBuf = parent.join(format!(
        ".{file_name}.rustata-tmp-{}-{seq}",
        std::process::id()
    ));

    if let Err(err) = crate::dataset::dta_io::write_new_file(&tmp_path, bytes) {
        let _ = fs::remove_file(&tmp_path);
        return Err(SessionError::IoError {
            message: format!("failed to write {}: {err}", path.display()),
            rc: 603,
        });
    }

    let commit_res = if replace {
        fs::rename(&tmp_path, path)
    } else {
        match fs::hard_link(&tmp_path, path) {
            Ok(()) => {
                let _ = fs::remove_file(&tmp_path);
                Ok(())
            }
            Err(err) => {
                let _ = fs::remove_file(&tmp_path);
                Err(err)
            }
        }
    };

    if let Err(err) = commit_res {
        let _ = fs::remove_file(&tmp_path);
        if err.kind() == std::io::ErrorKind::AlreadyExists {
            return Err(SessionError::runtime(
                602,
                format!("file {} already exists", path.display()),
            ));
        }
        return Err(SessionError::IoError {
            message: format!("failed to write {}: {err}", path.display()),
            rc: 603,
        });
    }
    Ok(())
}

/// Execute `log using <file> [, replace append text smcl name(logname)]`,
/// `log close [logname | _all]`, `log off [logname]`, `log on [logname]`, and
/// `log query [logname | _all]`.
///
/// Several logs may be open at once under distinct names (`name()`; the default log is
/// `<unnamed>`). While a log is on, every line written to the session output is also appended to
/// the log file, a moment later (see [`crate::session::OpenLog`]). `log using` creates (or,
/// with `replace`, truncates) the file; with `append` the existing bytes are never read or
/// rewritten, so any existing content (even non-UTF-8) is preserved. Like Stata, `log using`,
/// `log query`, `log on` and `log off` return `r(name)`, `r(filename)`, `r(type)` and
/// `r(status)` for the log concerned; `log query _all` returns them numbered from the most
/// recently opened log (`r(name1)`, ...) with `r(numlogs)`. Without `text` / `smcl`, a log is
/// a text log when its file ends in `.log` and SMCL otherwise.
pub fn exec_log(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    use crate::session::{OpenLog, UNNAMED_LOG};
    use std::io::ErrorKind::{QuotaExceeded, StorageFull};
    let trimmed = rest.trim();
    let (sub, tail) = match trimmed.split_once(char::is_whitespace) {
        Some((s, t)) => (s, t.trim()),
        None => (trimmed, ""),
    };
    // The log a subcommand addresses: the named one (r(111) if none is open under that name),
    // or the unnamed log.
    let target_name = |tail: &str| -> Option<String> {
        let name = tail.trim();
        (!name.is_empty() && name != "_all").then(|| name.to_string())
    };
    if sub != "using" {
        // Black-box: a failing `log query name` (r(111)) or `log on` (r(606)) leaves `r()` empty.
        session.r_returns_mut().clear();
    }
    match sub {
        "using" => {
            let (path_raw, opts_raw) = split_options(tail);
            let opts = parse_options(opts_raw)?;
            let (mut replace, mut append) = (false, false);
            // `text` / `smcl`; without either the type follows the extension.
            let mut text: Option<bool> = None;
            let mut name = UNNAMED_LOG.to_string();
            for opt in &opts {
                match opt.name.as_str() {
                    "replace" => replace = true,
                    "append" => append = true,
                    "t" | "te" | "tex" | "text" => text = Some(true),
                    "smcl" => text = Some(false),
                    "name" => {
                        let arg = opt.arg.as_deref().map(str::trim).unwrap_or_default();
                        if arg.is_empty() || arg.split_whitespace().count() != 1 {
                            return Err(SessionError::syntax("name() requires one log name"));
                        }
                        name = arg.to_string();
                    }
                    "nomsg" => {}
                    other => {
                        return Err(SessionError::option_not_allowed(other));
                    }
                }
            }
            if session.open_log_named(&name).is_some() {
                return Err(SessionError::runtime(604, "log file already open"));
            }
            let raw = unquote_stata_string(path_raw.trim())?;
            if raw.is_empty() {
                return Err(SessionError::syntax("log using requires a file name"));
            }
            let mut path = session.lexical_path(&raw);
            if path.extension().is_none() {
                path.set_extension(if text == Some(true) { "log" } else { "smcl" });
            }
            let path = session.authorize_path(&path, PathAccess::Write)?;
            // Black-box: `x.log` / `x.LOG` default to a text log, any other extension to SMCL.
            let text = text.unwrap_or_else(|| {
                path.extension()
                    .is_some_and(|e| e.to_string_lossy().eq_ignore_ascii_case("log"))
            });
            if session.fs_exists(&path) && !replace && !append {
                return Err(SessionError::runtime(
                    602,
                    format!("file {} already exists", path.display()),
                ));
            }
            // `append` opens the file without truncating (creating it when missing) and never
            // reads it back; otherwise a new or replaced log starts empty.
            let opened = if append {
                session.fs_append_bytes(&path, b"")
            } else {
                session.fs_write_bytes(&path, b"", true, false)
            };
            opened.map_err(|err| {
                SessionError::runtime(
                    603,
                    format!("file {} could not be opened: {err}", path.display()),
                )
            })?;
            let log = session.new_log(name, path, !text);
            post_log_returns(session, Some(&log));
            session.open_log(log);
            Ok(())
        }
        "c" | "cl" | "clo" | "clos" | "close" => {
            let closed = if tail == "_all" {
                session.close_all_logs()
            } else {
                let name = target_name(tail);
                match session.close_log_named(name.as_deref().unwrap_or(UNNAMED_LOG)) {
                    Some(log) => vec![log],
                    None if name.is_some() => {
                        return Err(SessionError::runtime(111, "log not found"));
                    }
                    None => return Err(SessionError::runtime(606, "no log file open")),
                }
            };
            session.r_returns_mut().clear();
            let mut result = Ok(());
            for log in closed {
                if let Err(err) = log.close() {
                    result = result.and(Err(log.write_error(&err)));
                    // Nothing is lost on a full disk: the log stays open, to be closed again.
                    if matches!(err.kind(), StorageFull | QuotaExceeded) {
                        session.open_log(log);
                    }
                }
            }
            result
        }
        "off" | "on" => {
            let name = target_name(tail);
            let key = name.as_deref().unwrap_or(UNNAMED_LOG);
            let Some(log) = session.open_log_named_mut(key) else {
                return Err(if name.is_some() {
                    SessionError::runtime(111, "log not found")
                } else {
                    SessionError::runtime(606, "no log file open")
                });
            };
            log.on = sub == "on";
            let log = log.clone();
            post_log_returns(session, Some(&log));
            Ok(())
        }
        "query" | "" if tail == "_all" => {
            // Every open log, numbered from the most recently opened, plus `r(numlogs)`.
            let logs: Vec<OpenLog> = session.open_logs().iter().rev().cloned().collect();
            let r = session.r_returns_mut();
            r.clear();
            if !logs.is_empty() {
                for (i, log) in logs.iter().enumerate() {
                    let k = i + 1;
                    for (key, value) in log_return_values(log) {
                        r.set_macro(format!("{key}{k}"), value);
                    }
                }
                r.set_scalar(
                    "numlogs",
                    crate::session::StataScalar::Float(logs.len() as f64),
                );
            }
            Ok(())
        }
        "query" | "" => {
            let name = target_name(tail);
            let key = name.as_deref().unwrap_or(UNNAMED_LOG);
            match session.open_log_named(key).cloned() {
                Some(log) => post_log_returns(session, Some(&log)),
                None if name.is_some() => {
                    return Err(SessionError::runtime(111, "log not found"));
                }
                // Without an unnamed log, `log query` lists the logs and returns nothing.
                None => post_log_returns(session, None),
            }
            Ok(())
        }
        other => Err(SessionError::syntax(format!(
            "log {other}: invalid subcommand"
        ))),
    }
}

/// Replace `r()` with a log's `r(name)`, `r(filename)`, `r(type)` and `r(status)` (or with
/// nothing).
fn post_log_returns(session: &mut StataSession, log: Option<&crate::session::OpenLog>) {
    let r = session.r_returns_mut();
    r.clear();
    if let Some(log) = log {
        for (key, value) in log_return_values(log) {
            r.set_macro(key, value);
        }
    }
}

/// A log's `r()` macros: `name`, `type`, `status` and `filename`.
fn log_return_values(log: &crate::session::OpenLog) -> [(&'static str, String); 4] {
    [
        ("name", log.name.clone()),
        ("type", if log.smcl { "smcl" } else { "text" }.to_string()),
        ("status", if log.on { "on" } else { "off" }.to_string()),
        ("filename", log.path.display().to_string()),
    ]
}

/// Dictionary column specification parsed from a Stata `.dct` file.
#[derive(Debug, Clone)]
struct DictColumn {
    start_col: Option<usize>, // 1-based char offset from `_column(#)`
    skip_chars: usize,        // relative chars to skip from `_skip(#)`
    width: Option<usize>,     // fixed width from `%#f` / `%#s`
    decimals: Option<usize>,  // implied decimal places from `%w.df`
    is_string: bool,
    storage: StataStorageType,
    name: String,
    vallab: Option<String>,
    label: Option<String>,
    line: usize, // 0-based line within the record
}

/// What separates free-format `infile` fields besides commas. Black-box Stata 19.5: form feeds,
/// vertical tabs and the no-break space are text.
const INFILE_BLANKS: [char; 3] = [' ', '\t', '\r'];

/// `infile` counts columns and cuts strings in bytes and keeps bytes that are not UTF-8 (black-box
/// Stata 19.5), so the text is read as one `char` per byte.
fn bytes_as_chars(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| b as char).collect()
}

/// The bytes behind [`bytes_as_chars`] text.
fn chars_as_bytes(text: &str) -> Vec<u8> {
    text.chars().map(|c| c as u8).collect()
}

/// One `infile` field; `quoted` when a quote opened it.
#[derive(Debug, Clone, Default)]
struct InfileCell {
    text: String,
    quoted: bool,
}

/// Black-box Stata 19.5: a dictionary counts columns after it expands tabs to stops of 8, also
/// inside strings. Free format keeps them.
fn expand_tabs(line: &str) -> Vec<char> {
    let mut out = Vec::with_capacity(line.len());
    for c in line.chars() {
        if c == '\t' {
            out.resize((out.len() / 8 + 1) * 8, ' ');
        } else {
            out.push(c);
        }
    }
    out
}

/// The number a numeric `infile` field holds; `None` for other text.
fn infile_number(t: &str, decimals: Option<usize>) -> Option<StataNum> {
    if t.is_empty() || t == "." {
        return Some(StataNum::Missing(StataMissing::Dot));
    }
    if let Some(m) = StataMissing::parse_tag(t) {
        return Some(StataNum::Missing(m));
    }
    let number = t.replace(['d', 'D'], "e");
    let v = number.parse::<f64>().ok().filter(|v| v.is_finite())?;
    let implied = decimals.filter(|&d| d > 0 && !number.contains(['.', 'e', 'E']));
    Some(StataNum::Finite(
        implied.map_or(v, |d| v / 10.0_f64.powi(d as i32)),
    ))
}

/// Tokenize a free-format `infile` line: splits on whitespace and commas outside double or single
/// quotes, strips outer quotes from quoted strings, and treats consecutive or trailing commas as
/// empty (missing) fields (matching black-box Stata 19.5).
fn tokenize_free_infile_line(line: &str) -> Vec<InfileCell> {
    let mut out = Vec::new();
    let chars: Vec<char> = line.chars().collect();
    let n = chars.len();
    let mut i = 0usize;
    let mut trailing_comma = false;
    while i < n {
        while i < n && INFILE_BLANKS.contains(&chars[i]) {
            i += 1;
        }
        if i >= n {
            break;
        }
        trailing_comma = false;
        if chars[i] == ',' {
            out.push(InfileCell::default());
            i += 1;
            trailing_comma = true;
            continue;
        }
        if chars[i] == '"' || chars[i] == '\'' {
            let q = chars[i];
            i += 1;
            let mut s = String::new();
            while i < n && chars[i] != q {
                s.push(chars[i]);
                i += 1;
            }
            if i < n && chars[i] == q {
                i += 1;
            }
            out.push(InfileCell {
                text: s,
                quoted: true,
            });
            while i < n && INFILE_BLANKS.contains(&chars[i]) {
                i += 1;
            }
            if i < n && chars[i] == ',' {
                i += 1;
                trailing_comma = true;
            }
        } else {
            let mut s = String::new();
            while i < n && !INFILE_BLANKS.contains(&chars[i]) && chars[i] != ',' {
                s.push(chars[i]);
                i += 1;
            }
            out.push(InfileCell {
                text: s,
                quoted: false,
            });
            while i < n && INFILE_BLANKS.contains(&chars[i]) {
                i += 1;
            }
            if i < n && chars[i] == ',' {
                i += 1;
                trailing_comma = true;
            }
        }
    }
    if trailing_comma {
        out.push(InfileCell::default());
    }
    out
}

/// The names of a range in an `infile` list: `a1-a3` is `a1 a2 a3`, `a01-a03` is `a01 a2 a3`
/// (black-box Stata 19.5).
fn new_range(word: &str) -> Option<Vec<String>> {
    let (first, last) = word.split_once('-')?;
    let stub = first.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = |name: &str| -> Option<usize> {
        let digits = name.strip_prefix(stub)?;
        let whole = digits.bytes().all(|b| b.is_ascii_digit());
        digits.parse().ok().filter(|n| whole && *n < 120_000)
    };
    let (from, to) = (number(first)?, number(last)?);
    let rest = (from + 1..=to).map(|i| format!("{stub}{i}"));
    (from < to).then(|| std::iter::once(first.to_string()).chain(rest).collect())
}

/// Parse a free-format `infile` varlist before `using`, expanding grouped type declarations such
/// as `int(n1 n2)` and `var:vallab` value-label attachments.
fn parse_free_infile_columns(
    raw: &str,
    default: StataStorageType,
) -> Result<Vec<DictColumn>, SessionError> {
    // Expand grouped type specs like `int(n1 n2)` or `str15(s1 s2)` into flat tokens.
    let mut cols = Vec::new();
    let mut cur_type = None;
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    let push_var = |cols: &mut Vec<DictColumn>,
                    tok: &str,
                    st: StataStorageType|
     -> Result<(), SessionError> {
        let (vname, vallab) = match tok.split_once(':') {
            Some((v, l)) if !v.is_empty() && !l.is_empty() => (v.to_string(), Some(l.to_string())),
            _ => (tok.to_string(), None),
        };
        let is_str = matches!(st, StataStorageType::Str(_) | StataStorageType::StrL);
        let valid = crate::commands::is_valid_stata_name_syntax;
        for name in new_range(&vname).unwrap_or_else(|| vec![vname]) {
            if !valid(&name) || vallab.as_deref().is_some_and(|label| !valid(label)) {
                return Err(SessionError::runtime(
                    198,
                    format!("invalid variable name '{name}' in infile"),
                ));
            }
            cols.push(DictColumn {
                start_col: None,
                skip_chars: 0,
                width: None,
                decimals: None,
                is_string: is_str,
                storage: st,
                name,
                vallab: vallab.clone(),
                label: None,
                line: 0,
            });
        }
        Ok(())
    };
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'(' {
            i += 1;
        }
        let tok = raw[start..i].trim();
        if i < bytes.len() && bytes[i] == b'(' {
            // Grouped type declaration: `<type>(var1 var2 ...)`
            // A blank may stand between the type and the parenthesis.
            let before = cur_type.take().filter(|_| tok.is_empty());
            let Some(group_type) = before.or(StataStorageType::parse(tok)) else {
                return Err(SessionError::runtime(
                    198,
                    format!("invalid grouped specification '{tok}(...)'"),
                ));
            };
            i += 1; // skip '('
            let inner_start = i;
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'(' {
                    depth += 1;
                } else if bytes[i] == b')' {
                    depth -= 1;
                }
                i += 1;
            }
            if depth != 0 {
                return Err(SessionError::syntax("unmatched '(' in infile varlist"));
            }
            let inner = raw[inner_start..i - 1].trim();
            for vtok in inner.split_whitespace() {
                push_var(&mut cols, vtok, group_type)?;
            }
        } else if !tok.is_empty() {
            if let Some(st) = StataStorageType::parse(tok) {
                cur_type = Some(st);
            } else {
                push_var(&mut cols, tok, cur_type.take().unwrap_or(default))?;
            }
        }
    }
    Ok(cols)
}

/// `infile using dictfile [if] [in] [, using(datafile) clear]` and free-format
/// `infile varlist using datafile [if] [in] [, clear automatic byvariable(#)]`.
#[allow(clippy::too_many_lines)]
pub fn exec_infile(session: &mut StataSession, rest: &str) -> Result<(), SessionError> {
    let (main_raw, opts_raw) = split_options(rest);
    let mut clear = false;
    let mut automatic = false;
    let mut byvariable: Option<usize> = None;
    let mut data_file_opt: Option<String> = None;
    for opt in parse_options(opts_raw)? {
        let lower = opt.name.to_ascii_lowercase();
        match lower.as_str() {
            "clear" => {
                opt.no_arg()?;
                clear = true;
            }
            "using" => {
                let a = opt
                    .arg
                    .as_deref()
                    .map(|s| s.trim().trim_matches('"').to_string())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| SessionError::syntax("using() requires a filename"))?;
                data_file_opt = Some(a);
            }
            "automatic" | "auto" => {
                opt.no_arg()?;
                automatic = true;
            }
            l if l.len() >= 5 && "byvariable".starts_with(l) => {
                let n: usize = opt
                    .arg
                    .as_deref()
                    .unwrap_or("")
                    .trim()
                    .parse()
                    .map_err(|_| {
                        SessionError::runtime(198, "byvariable() requires a positive integer")
                    })?;
                if n == 0 {
                    return Err(SessionError::runtime(
                        198,
                        "byvariable() requires a positive integer",
                    ));
                }
                byvariable = Some(n);
            }
            other => {
                return Err(SessionError::option_not_allowed(other));
            }
        }
    }
    // Black-box Stata 19.5: `infile` ALWAYS requires an empty dataset (zero obs AND zero vars)
    // unless `clear` is specified — even when the dataset in memory is unchanged (`rc = 18`).
    if !clear && (session.dataset().n_obs() > 0 || !session.dataset().variables().is_empty()) {
        return Err(SessionError::runtime(
            18,
            "you must start with an empty dataset",
        ));
    }

    let (body, if_expr, in_range) = crate::commands::extract_if_in(main_raw)?;
    // Find the standalone `using` keyword outside quotes/parentheses so `int(n1 n2)` is preserved.
    let (before_using_raw, using_target) = {
        let tokens = split_quoted_tokens(&body)?;
        let using_pos = tokens
            .iter()
            .position(|t| t.eq_ignore_ascii_case("using"))
            .ok_or_else(|| SessionError::syntax("infile requires `using filename`"))?;
        let target = unquote_stata_string(
            tokens
                .get(using_pos + 1)
                .ok_or_else(|| SessionError::syntax("filename required after using"))?,
        )?;
        let before = tokens[..using_pos].join(" ");
        (before, target)
    };

    let is_dict_mode = before_using_raw.trim().is_empty();
    let mut dict_parent: Option<std::path::PathBuf> = None;
    let mut label_bytes: fn(&str) -> Vec<u8> = |label| label.as_bytes().to_vec();
    let (cols, data_path_str, lines_per_obs, first_line) = if is_dict_mode {
        // Dictionary infile: `infile using dictfile [, using(datafile) clear]`
        let mut dict_path = session.lexical_path(&using_target);
        if dict_path.extension().is_none() {
            dict_path.set_extension("dct");
        }
        let dict_resolved = session.authorize_path(&dict_path, PathAccess::Read)?;
        dict_parent = dict_resolved.parent().map(std::path::Path::to_path_buf);
        let dict_bytes = session.fs_read_bytes(&dict_resolved).map_err(|e| {
            SessionError::runtime(
                601,
                format!("file {} not found: {e}", dict_resolved.display()),
            )
        })?;
        let dict_text = String::from_utf8(dict_bytes).unwrap_or_else(|err| {
            label_bytes = chars_as_bytes;
            bytes_as_chars(err.as_bytes())
        });
        let (cols, header_data, lpo, fl) = parse_infile_dictionary(&dict_text)?;
        let data_src = data_file_opt.or(header_data).ok_or_else(|| {
            SessionError::runtime(614, "infile dictionary: data file not specified")
        })?;
        (cols, data_src, lpo, fl)
    } else {
        let cols = parse_free_infile_columns(&before_using_raw, session.default_numeric_type())?;
        (cols, using_target.clone(), 1usize, 1usize)
    };

    if cols.is_empty() {
        return Err(SessionError::syntax("infile: no variables defined"));
    }
    let mut data_path = session.lexical_path(&data_path_str);
    if !session.fs_exists(&data_path)
        && let Some(ref parent) = dict_parent
    {
        let rel_try = parent.join(&data_path_str);
        if session.fs_exists(&rel_try) {
            data_path = rel_try;
        }
    }
    if data_path.extension().is_none() && !session.fs_exists(&data_path) {
        let mut raw_try = data_path.clone();
        raw_try.set_extension("raw");
        if session.fs_exists(&raw_try) {
            data_path = raw_try;
        }
    }
    let data_resolved = session.authorize_path(&data_path, PathAccess::Read)?;
    let missing_rc = if is_dict_mode { 614 } else { 601 };
    let data_bytes = session.fs_read_bytes(&data_resolved).map_err(|e| {
        SessionError::runtime(
            missing_rc,
            format!("file {} not found: {e}", data_resolved.display()),
        )
    })?;
    let data_text = bytes_as_chars(&data_bytes);
    let all_lines: Vec<&str> = data_text.lines().collect();
    let skip_lines = first_line.saturating_sub(1).min(all_lines.len());
    let raw_lines: &[&str] = &all_lines[skip_lines..];

    let mut col_cells: Vec<Vec<InfileCell>> = vec![Vec::new(); cols.len()];
    let mut n_obs = 0usize;

    if is_dict_mode {
        let mut li = 0usize;
        let mut chars: Vec<char> = Vec::new();
        let mut chars_line = usize::MAX;
        // Black-box Stata 19.5: back on a line, reading goes on behind the last field read there.
        let read_before: Vec<Option<usize>> = (0..cols.len())
            .map(|ci| (0..ci).rev().find(|&p| cols[p].line == cols[ci].line))
            .collect();
        let mut field_ends = vec![0usize; cols.len()];
        while li < raw_lines.len() {
            for (ci, col) in cols.iter().enumerate() {
                let cur_line = li + col.line;
                if chars_line != cur_line {
                    chars = expand_tabs(raw_lines.get(cur_line).copied().unwrap_or(""));
                    chars_line = cur_line;
                }
                let start = col.skip_chars
                    + col
                        .start_col
                        .map_or_else(|| read_before[ci].map_or(0, |p| field_ends[p]), |c| c - 1);
                let cell = if let Some(w) = col.width {
                    field_ends[ci] = start + w;
                    let field: String = chars
                        .get(start..(start + w).min(chars.len()))
                        .unwrap_or(&[])
                        .iter()
                        // Black-box Stata 19.5: `%5f` reads `1 2` as 12 and `not so` as `notso`.
                        .filter(|c| col.is_string || !INFILE_BLANKS.contains(c))
                        .collect();
                    // It drops a quote that opens the field and keeps the one that closes it.
                    let text = field.trim_start_matches(INFILE_BLANKS);
                    let unquoted = text.strip_prefix('"');
                    InfileCell {
                        text: unquoted.unwrap_or(text).to_string(),
                        quoted: unquoted.is_some(),
                    }
                } else {
                    // The next token at or after `start`. Commas are text here.
                    let mut p = start;
                    while p < chars.len() && INFILE_BLANKS.contains(&chars[p]) {
                        p += 1;
                    }
                    let quote = chars.get(p).copied().filter(|c| matches!(c, '"' | '\''));
                    p += usize::from(quote.is_some());
                    let rest = chars.get(p..).unwrap_or(&[]);
                    let len = rest
                        .iter()
                        .position(|c| quote.map_or(INFILE_BLANKS.contains(c), |q| *c == q))
                        .unwrap_or(rest.len());
                    field_ends[ci] = p + len + usize::from(quote.is_some());
                    InfileCell {
                        text: rest[..len].iter().collect(),
                        quoted: quote.is_some(),
                    }
                };
                col_cells[ci].push(cell);
            }
            n_obs += 1;
            li += lines_per_obs;
        }
    } else {
        // Free-format whitespace/comma-delimited tokens across lines, preserving incomplete
        // trailing observations (filling missing cells, matching Stata `infile`).
        let mut all_toks: Vec<InfileCell> = Vec::new();
        for line in raw_lines {
            all_toks.extend(tokenize_free_infile_line(line));
        }
        let k = cols.len();
        if let Some(n_per_var) = byvariable {
            for (ci, col_vec) in col_cells.iter_mut().enumerate().take(k) {
                for r in 0..n_per_var {
                    col_vec.push(
                        all_toks
                            .get(ci * n_per_var + r)
                            .cloned()
                            .unwrap_or_default(),
                    );
                }
            }
            n_obs = n_per_var;
        } else {
            let rows = all_toks.len().div_ceil(k);
            for r in 0..rows {
                for (ci, col_vec) in col_cells.iter_mut().enumerate().take(k) {
                    col_vec.push(all_toks.get(r * k + ci).cloned().unwrap_or_default());
                }
                n_obs += 1;
            }
        }
    }

    // Apply `in` range if specified.
    let (row_lo, row_hi) = if let Some(ir) = in_range {
        // Black-box Stata 19.5: the range is one of lines to read. It may end behind the data, `l`
        // is behind any data, and it cannot count from the end.
        let bound = |b| match b {
            crate::commands::InBound::First => Some(1),
            crate::commands::InBound::Last => Some(usize::MAX),
            crate::commands::InBound::Index(i) => usize::try_from(i).ok().filter(|&i| i >= 1),
        };
        match (bound(ir.start), bound(ir.end)) {
            (Some(lo), Some(hi)) if lo <= hi => ((lo - 1).min(n_obs), hi.min(n_obs)),
            _ => return Err(SessionError::runtime(198, "invalid in range")),
        }
    } else {
        (0, n_obs)
    };
    let final_n = row_hi.saturating_sub(row_lo);
    // Black-box Stata 19.5: value labels in memory survive `infile, clear`, and text in a labelled
    // numeric variable, less its trailing blanks, takes its code from them. With `automatic`, text
    // the label does not hold gets the next code above the highest one, in the order the values
    // are read.
    let mut value_labels = session.dataset().all_value_labels_raw_bytes();
    let labelled: Vec<(usize, &str)> = cols
        .iter()
        .enumerate()
        .filter(|(_, col)| !col.is_string)
        .filter_map(|(ci, col)| Some((ci, col.vallab.as_deref()?)))
        .collect();
    let cells: Vec<(usize, &(usize, &str))> = if byvariable.is_some() {
        labelled
            .iter()
            .flat_map(|col| (row_lo..row_hi).map(move |row| (row, col)))
            .collect()
    } else {
        (row_lo..row_hi)
            .flat_map(|row| labelled.iter().map(move |col| (row, col)))
            .collect()
    };
    // Black-box Stata 19.5: in free format every quoted token is text, in a dictionary only a
    // quoted blank is.
    let number = |cell: &InfileCell, col: &DictColumn| {
        let text = cell.text.trim_matches(INFILE_BLANKS);
        if cell.quoted && (!is_dict_mode || text.is_empty()) {
            return None;
        }
        infile_number(text, col.decimals)
    };
    let mut known: std::collections::HashMap<&str, std::collections::HashMap<Vec<u8>, i32>> =
        std::collections::HashMap::new();
    for (row, &(ci, label)) in cells {
        let cell = &mut col_cells[ci][row];
        if number(cell, &cols[ci]).is_some() {
            continue;
        }
        let table = value_labels.entry(label.to_string()).or_default();
        let codes = known.entry(label).or_insert_with(|| {
            // Reversed, so that the lowest of several codes with one text stays.
            table.iter().rev().map(|(c, t)| (t.clone(), *c)).collect()
        });
        let text = cell.text.trim_end_matches(INFILE_BLANKS);
        // Black-box Stata 19.5: a dictionary drops a (second) leading quote from label text.
        let unquoted = text.strip_prefix('"').filter(|_| is_dict_mode);
        let text = chars_as_bytes(unquoted.unwrap_or(text));
        let code = match codes.get(&text) {
            Some(&code) => code,
            None if automatic => {
                let highest = table.keys().next_back().copied().unwrap_or(0);
                let next = highest.saturating_add(1).max(1);
                table.insert(next, text.clone());
                codes.insert(text, next);
                next
            }
            None => continue,
        };
        // The decimal point keeps the implied decimals of a dictionary `%w.d` away.
        *cell = InfileCell {
            text: format!("{code}."),
            quoted: false,
        };
    }
    value_labels.retain(|_, entries| !entries.is_empty());

    let mut ds = StataDataset::new();
    ds.set_obs(final_n)?;
    for (name, entries) in value_labels {
        ds.define_value_label_raw(name, entries);
    }

    for (ci, col) in cols.iter().enumerate() {
        let slice = &col_cells[ci][row_lo..row_hi];
        let col_data = if col.is_string {
            let texts = slice.iter().map(|cell| {
                chars_as_bytes(if is_dict_mode {
                    cell.text.trim_end_matches(INFILE_BLANKS)
                } else {
                    &cell.text
                })
            });
            let width = match col.storage {
                StataStorageType::Str(w) => w,
                _ => texts
                    .clone()
                    .map(|t| t.len())
                    .max()
                    .unwrap_or(1)
                    .clamp(1, 2045) as u16,
            };
            ColumnData::Str(crate::dataset::FixedStrColumn::from_bytes_iter(
                width, texts,
            ))
        } else {
            let nums = slice
                .iter()
                .map(|cell| number(cell, col).unwrap_or(StataNum::Missing(StataMissing::Dot)));
            match col.storage {
                StataStorageType::Byte => {
                    ColumnData::Byte(nums.map(StataNum::to_packed_byte).collect())
                }
                StataStorageType::Int => {
                    ColumnData::Int(nums.map(StataNum::to_packed_int).collect())
                }
                StataStorageType::Long => {
                    ColumnData::Long(nums.map(StataNum::to_packed_long).collect())
                }
                StataStorageType::Float => {
                    ColumnData::Float(nums.map(StataNum::to_packed_float).collect())
                }
                _ => ColumnData::Double(nums.map(StataNum::to_packed_double).collect()),
            }
        };
        let mut var = StataVariable::new(col.name.clone(), col_data);
        var.set_label_bytes(col.label.as_deref().map(label_bytes));
        var.value_label_name.clone_from(&col.vallab);
        ds.add_variable(var)?;
    }

    // Apply `if` qualifier against the parsed dataset; the prior dataset stays on error.
    if let Some(ref if_e) = if_expr {
        std::mem::swap(session.dataset_mut(), &mut ds);
        let mask = crate::commands::eval_row_mask(session, Some(if_e), None);
        std::mem::swap(session.dataset_mut(), &mut ds);
        ds.retain_rows(&mask?)?;
    }
    let kept_n = ds.n_obs();
    // Black-box StataNow/SE 19.5:
    // - Free-format `infile` (`!is_dict_mode`) with 0 kept observations leaves no variables
    //   (`_N == 0`, `c(k) == 0`, `c(changed) == 0`).
    // - Dictionary `infile` (`is_dict_mode`) preserves the declared dictionary schema
    //   (`_N == 0`, `c(k) == n_vars`, `c(changed) == 1`) even when 0 observations are read.
    if kept_n == 0 && !is_dict_mode {
        let names: Vec<String> = cols.iter().map(|c| c.name.clone()).collect();
        ds.remove_variables(&names)?;
    }
    if ds.n_vars() > 0 {
        ds.mark_dirty();
    } else {
        ds.mark_clean();
    }
    *session.dataset_mut() = ds;
    session.write_output_line(&format!("({kept_n} observations read)"));
    Ok(())
}

/// Match a Stata dictionary directive like `_firstlineoffile(3)` with minimum abbreviation length.
fn match_dict_directive<'a>(tok: &'a str, full: &str, min_len: usize) -> Option<Option<&'a str>> {
    let lower = tok.to_ascii_lowercase();
    if let Some((head, tail)) = lower.split_once('(') {
        let _arg = tail.strip_suffix(')')?;
        if head.len() >= min_len && full.starts_with(head) {
            let arg_orig = &tok[head.len() + 1..tok.len() - 1];
            return Some(Some(arg_orig.trim()));
        }
        None
    } else if lower.len() >= min_len && full.starts_with(&lower) {
        Some(None)
    } else {
        None
    }
}

/// The count in `_column(#)`, `_skip(#)`, `_newline(#)`, `_line(#)`, `_lines(#)` or
/// `_firstlineoffile(#)`. Black-box Stata 19.5: 1 without parentheses, and 0 is r(614).
fn dict_count(arg: Option<&str>, tok: &str) -> Result<usize, SessionError> {
    let Some(arg) = arg else { return Ok(1) };
    match arg.parse::<u32>() {
        Ok(n) if n >= 1 => Ok(n as usize),
        _ => Err(SessionError::runtime(
            614,
            format!("invalid dictionary directive {tok}"),
        )),
    }
}

#[allow(clippy::too_many_lines)]
fn parse_infile_dictionary(
    text: &str,
) -> Result<(Vec<DictColumn>, Option<String>, usize, usize), SessionError> {
    let open = text
        .find('{')
        .ok_or_else(|| SessionError::runtime(614, "dictionary file missing `{`"))?;
    let close = text
        .rfind('}')
        .ok_or_else(|| SessionError::runtime(614, "dictionary file missing `}`"))?;
    let header = &text[..open];
    let mut data_file = None;
    let htoks = split_quoted_tokens(header).unwrap_or_default();
    if let Some(upos) = htoks.iter().position(|t| t.eq_ignore_ascii_case("using"))
        && let Some(df) = htoks.get(upos + 1)
    {
        data_file = Some(unquote_stata_string(df)?);
    }
    let body = &text[open + 1..close];
    let mut cols: Vec<DictColumn> = Vec::new();
    let mut start_col: Option<usize> = None;
    let mut pending_skip = 0usize;
    let mut cur_line = 0usize;
    let mut last_line = 0usize;
    let mut lines: Option<usize> = None;
    let mut first_line = 1usize;

    for raw_line in body.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('*') || trimmed.starts_with("//") {
            continue;
        }
        let toks = split_quoted_tokens(trimmed).unwrap_or_default();
        if toks.is_empty() {
            continue;
        }
        let mut storage = StataStorageType::Float;
        let mut is_string = false;
        let mut name: Option<String> = None;
        let mut vallab: Option<String> = None;
        let mut width: Option<usize> = None;
        let mut decimals: Option<usize> = None;
        let mut label: Option<String> = None;

        #[allow(clippy::too_many_arguments)]
        let flush_col = |cols: &mut Vec<DictColumn>,
                         start_col: &mut Option<usize>,
                         storage: &mut StataStorageType,
                         is_string: &mut bool,
                         name: &mut Option<String>,
                         vallab: &mut Option<String>,
                         width: &mut Option<usize>,
                         decimals: &mut Option<usize>,
                         label: &mut Option<String>,
                         line: usize,
                         pending_skip: &mut usize| {
            if let Some(vname) = name.take() {
                cols.push(DictColumn {
                    start_col: start_col.take(),
                    skip_chars: *pending_skip,
                    width: width.take(),
                    decimals: decimals.take(),
                    is_string: *is_string,
                    storage: *storage,
                    name: vname,
                    vallab: vallab.take(),
                    label: label.take(),
                    line,
                });
                *storage = StataStorageType::Float;
                *is_string = false;
                *pending_skip = 0;
            }
        };

        for tok in &toks {
            let is_quoted = tok.starts_with('"') || tok.starts_with("`\"");
            if !is_quoted && let Some(arg_opt) = match_dict_directive(tok, "_column", 4) {
                flush_col(
                    &mut cols,
                    &mut start_col,
                    &mut storage,
                    &mut is_string,
                    &mut name,
                    &mut vallab,
                    &mut width,
                    &mut decimals,
                    &mut label,
                    cur_line,
                    &mut pending_skip,
                );
                start_col = Some(dict_count(arg_opt, tok)?);
                pending_skip = 0;
            } else if !is_quoted && let Some(arg_opt) = match_dict_directive(tok, "_skip", 5) {
                flush_col(
                    &mut cols,
                    &mut start_col,
                    &mut storage,
                    &mut is_string,
                    &mut name,
                    &mut vallab,
                    &mut width,
                    &mut decimals,
                    &mut label,
                    cur_line,
                    &mut pending_skip,
                );
                pending_skip += dict_count(arg_opt, tok)?;
            } else if !is_quoted && let Some(arg_opt) = match_dict_directive(tok, "_newline", 4) {
                flush_col(
                    &mut cols,
                    &mut start_col,
                    &mut storage,
                    &mut is_string,
                    &mut name,
                    &mut vallab,
                    &mut width,
                    &mut decimals,
                    &mut label,
                    cur_line,
                    &mut pending_skip,
                );
                cur_line += dict_count(arg_opt, tok)?;
                last_line = last_line.max(cur_line);
                start_col = None;
                pending_skip = 0;
            } else if !is_quoted && let Some(arg_opt) = match_dict_directive(tok, "_lines", 6) {
                flush_col(
                    &mut cols,
                    &mut start_col,
                    &mut storage,
                    &mut is_string,
                    &mut name,
                    &mut vallab,
                    &mut width,
                    &mut decimals,
                    &mut label,
                    cur_line,
                    &mut pending_skip,
                );
                lines = Some(dict_count(arg_opt, tok)?);
            } else if !is_quoted && let Some(arg_opt) = match_dict_directive(tok, "_line", 5) {
                flush_col(
                    &mut cols,
                    &mut start_col,
                    &mut storage,
                    &mut is_string,
                    &mut name,
                    &mut vallab,
                    &mut width,
                    &mut decimals,
                    &mut label,
                    cur_line,
                    &mut pending_skip,
                );
                cur_line = dict_count(arg_opt, tok)? - 1;
                last_line = last_line.max(cur_line);
                start_col = None;
                pending_skip = 0;
            } else if !is_quoted
                && let Some(arg_opt) = match_dict_directive(tok, "_firstlineoffile", 6)
            {
                flush_col(
                    &mut cols,
                    &mut start_col,
                    &mut storage,
                    &mut is_string,
                    &mut name,
                    &mut vallab,
                    &mut width,
                    &mut decimals,
                    &mut label,
                    cur_line,
                    &mut pending_skip,
                );
                first_line = dict_count(arg_opt, tok)?;
            } else if !is_quoted && let Some(arg_opt) = match_dict_directive(tok, "_lrecl", 6) {
                flush_col(
                    &mut cols,
                    &mut start_col,
                    &mut storage,
                    &mut is_string,
                    &mut name,
                    &mut vallab,
                    &mut width,
                    &mut decimals,
                    &mut label,
                    cur_line,
                    &mut pending_skip,
                );
                if arg_opt.and_then(|s| s.parse::<usize>().ok()).is_none() {
                    return Err(SessionError::runtime(
                        614,
                        format!("invalid dictionary directive {tok}"),
                    ));
                }
            } else if !is_quoted && tok.starts_with('_') && tok.contains('(') {
                // Fail closed on any unrecognized `_directive(...)` instead of treating it as a var!
                return Err(SessionError::runtime(
                    614,
                    format!("unknown dictionary directive {tok}"),
                ));
            } else if !is_quoted && let Some(st) = StataStorageType::parse(tok) {
                flush_col(
                    &mut cols,
                    &mut start_col,
                    &mut storage,
                    &mut is_string,
                    &mut name,
                    &mut vallab,
                    &mut width,
                    &mut decimals,
                    &mut label,
                    cur_line,
                    &mut pending_skip,
                );
                storage = st;
                is_string = matches!(st, StataStorageType::Str(_) | StataStorageType::StrL);
            } else if !is_quoted && let Some(rest_fmt) = tok.strip_prefix('%') {
                let digits: String = rest_fmt
                    .chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect();
                if let Ok(w) = digits.parse::<usize>() {
                    width = Some(w);
                }
                if let Some(after_dot) = rest_fmt.split_once('.').map(|(_, r)| r) {
                    let dec_digits: String = after_dot
                        .chars()
                        .take_while(|c| c.is_ascii_digit())
                        .collect();
                    if let Ok(d) = dec_digits.parse::<usize>() {
                        decimals = Some(d);
                    }
                }
                if tok.ends_with('s') || tok.ends_with('S') {
                    is_string = true;
                    if !matches!(storage, StataStorageType::Str(_)) {
                        storage = StataStorageType::Str(width.unwrap_or(1).clamp(1, 2045) as u16);
                    }
                }
            } else if is_quoted {
                label = Some(unquote_stata_string(tok)?);
            } else {
                if name.is_some() {
                    flush_col(
                        &mut cols,
                        &mut start_col,
                        &mut storage,
                        &mut is_string,
                        &mut name,
                        &mut vallab,
                        &mut width,
                        &mut decimals,
                        &mut label,
                        cur_line,
                        &mut pending_skip,
                    );
                }
                let (vname, vlab) = match tok.split_once(':') {
                    Some((v, l)) if !v.is_empty() && !l.is_empty() => (v, Some(l.to_string())),
                    _ => (tok.as_str(), None),
                };
                if !crate::commands::is_valid_stata_name_syntax(vname) {
                    return Err(SessionError::runtime(
                        614,
                        format!("invalid dictionary entry '{tok}'"),
                    ));
                }
                name = Some(vname.to_string());
                vallab = vlab;
            }
        }
        flush_col(
            &mut cols,
            &mut start_col,
            &mut storage,
            &mut is_string,
            &mut name,
            &mut vallab,
            &mut width,
            &mut decimals,
            &mut label,
            cur_line,
            &mut pending_skip,
        );
    }
    let lines_per_obs = lines.unwrap_or(last_line + 1);
    if last_line >= lines_per_obs {
        return Err(SessionError::runtime(
            614,
            "dictionary reads more lines than _lines() gives",
        ));
    }
    Ok((cols, data_file, lines_per_obs, first_line))
}

#[cfg(test)]
mod import_delimited_encoding_tests {
    use crate::session::{StataScalar, StataSession};

    #[test]
    fn import_delimited_decodes_non_utf8_losslessly_and_supports_encoding_option() {
        let dir = tempfile::tempdir().unwrap();
        // ISO-8859-1 / Windows-1252 encoded names with distinct accented characters (`René`,
        // `Renè`, `Café`, `Naïve`, `Résumé`). Lossless decoding must preserve every distinct key.
        let latin1_path = dir.path().join("latin1.csv");
        std::fs::write(
            &latin1_path,
            b"name,val\nRen\xe9,1\nRen\xe8,2\nCaf\xe9,3\nNa\xefve,4\nR\xe9sum\xe9,5\n",
        )
        .unwrap();

        for opts in [
            "clear",
            "clear bindquotes(nobind)",
            "clear bindquotes(strict)",
            "clear enc(ISO-8859-1)",
            "clear encoding(latin1)",
        ] {
            let mut session = StataSession::new(dir.path());
            session
                .run_script(&format!(r#"import delimited "latin1.csv", {opts}"#))
                .unwrap_or_else(|e| panic!("expected lossless import for `{opts}`, got {e:?}"));
            assert_eq!(session.dataset().n_obs(), 5);
            let name_col = session.dataset().variable("name").unwrap();
            let imported: Vec<String> = (0..5)
                .map(|row| match name_col.data().get(row).expect("valid row") {
                    crate::dataset::StataValue::Str(s) => s,
                    other => panic!("expected Str cell, got {other:?}"),
                })
                .collect();
            assert_eq!(imported, vec!["René", "Renè", "Café", "Naïve", "Résumé"]);
            assert_eq!(
                session.r_returns().get_scalar("N"),
                Some(&StataScalar::from_f64(5.0))
            );
            assert_eq!(
                session.r_returns().get_scalar("k"),
                Some(&StataScalar::from_f64(2.0))
            );
            assert_eq!(
                session.r_returns().get_macro("encoding"),
                Some("ISO-8859-1")
            );
        }

        // Windows-1252 C1 punctuation (`0x80` = €) auto-detects as windows-1252.
        let w1252_path = dir.path().join("w1252.csv");
        std::fs::write(&w1252_path, b"name,val\nRen\xe9,1\n\x80100,2\n").unwrap();
        let mut session = StataSession::new(dir.path());
        session
            .run_script(r#"import delimited "w1252.csv", clear"#)
            .expect("Windows-1252 auto-detect must import cleanly");
        assert_eq!(
            session.r_returns().get_macro("encoding"),
            Some("windows-1252")
        );
        let name_col = session.dataset().variable("name").unwrap();
        assert_eq!(
            name_col.data().get(0),
            Some(crate::dataset::StataValue::Str("René".to_string()))
        );
        assert_eq!(
            name_col.data().get(1),
            Some(crate::dataset::StataValue::Str("€100".to_string()))
        );

        // Invalid encoding() returns r(198).
        let err = session
            .run_script(r#"import delimited "w1252.csv", clear encoding(bogus_enc)"#)
            .expect_err("bogus encoding must fail with r(198)");
        assert_eq!(err.rc(), 198);

        // Valid UTF-8 accented names must import cleanly with encoding(utf8) and default.
        let utf8_path = dir.path().join("utf8.csv");
        std::fs::write(
            &utf8_path,
            "name,val\nRené,1\nRenè,2\nCafé,3\nNaïve,4\nRésumé,5\n",
        )
        .unwrap();
        let mut session = StataSession::new(dir.path());
        session
            .run_script(r#"import delimited "utf8.csv", clear encoding(utf8)"#)
            .expect("UTF-8 CSV must import cleanly");
        assert_eq!(session.dataset().n_obs(), 5);
        assert_eq!(session.r_returns().get_macro("encoding"), Some("utf8"));
        let name_col = session.dataset().variable("name").unwrap();
        let imported: Vec<String> = (0..5)
            .map(|row| match name_col.data().get(row).expect("valid row") {
                crate::dataset::StataValue::Str(s) => s,
                other => panic!("expected Str cell, got {other:?}"),
            })
            .collect();
        assert_eq!(imported, vec!["René", "Renè", "Café", "Naïve", "Résumé"]);
    }
}

#[cfg(test)]
mod delimited_offsets_tests {
    use super::Offsets;

    #[test]
    fn positions_past_four_gib_keep_their_value() {
        let limit = u32::MAX as usize;
        let ends = [0, 7, 7, limit - 1, limit, limit + 1, limit + 1, 3 * limit];
        let mut offsets = Offsets::with_capacity(2);
        for end in ends {
            offsets.push(end);
        }
        assert_eq!(offsets.len(), ends.len());
        assert_eq!((offsets.low.len(), offsets.high.len()), (5, 3));
        for i in 0..ends.len() {
            let start = if i == 0 { 0 } else { ends[i - 1] };
            assert_eq!(offsets.span(i), start..ends[i]);
        }
    }
}
