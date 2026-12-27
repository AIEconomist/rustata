//! Declared-estimate probes.
//!
//! A locked workflow declares named estimates (`expected_estimates`): the estimation statement at
//! `<file>:<line>[-<line>]`, optionally qualified by a loop iteration / sample ordinal and an
//! `eststo` name. A probe stages an *instrumented copy* of that script in which a small hook,
//! inserted after the logical end of the declared statement range, counts hits (filtered by the
//! declared dependent variable when there is one).
//!
//! - **Single-hit probes** record, at the declared ordinal, the full `r()` and `e()` scalar state
//!   (names and values), restore the declared `eststo` result when the estimate names one, and
//!   abort the run with [`PROBE_SENTINEL_RC`]. A probe that posts estimation results first
//!   cancels a `preserve` pending in the hook's frame (`capture restore, not`): the unwind would
//!   otherwise restore a snapshot taken before the estimation, on which Stata reports an all-zero
//!   `e(sample)`. The harness runs the entry script under `capture
//!   noisily do`, so the observation point is then reached with the estimate's `e(b)`, `e(V)`,
//!   `e(sample)` and `e()` / `r()` scalars live in both engines, and the sentinel `_rc` proves the
//!   hook fired at the declared hit (never a different one). The probe case declares that `_rc`
//!   as its [`DiffCase::observation_sentinel_rc`], so the comparator enforces every required
//!   observable exactly as at a clean `_rc 0` observation (a sentinel is never an expected
//!   command error).
//! - **All-hit loop probes** (a declared varlist-range depvar such as `data..NoPeop`: one
//!   statement summarizing the loop macro of an enclosing `foreach <m> of varlist <list>` whose
//!   list runs from the declared first to the declared last variable, executed for every measure
//!   in every iteration of an outer loop) never stop at hit 1: the hook records EVERY hit — the
//!   summarized variable's position in the loop's expanded varlist and the values of every hit-1
//!   `r()` scalar — into fixed-size block matrices, and the run continues to its end. Both
//!   engines must then agree on the hit count, the inventory drift and every recorded value, and
//!   each consecutive group of `|list|` hits must cover the list exactly once. A hit may lack a
//!   declared `r()` result only when it summarized no observation (`r(N) == 0`).
//!
//! What a probe requires is derived from the DECLARED metadata only ([`ResultFamily`]): an
//! estimation command requires `e(b)` with every declared stripe term (exact factor levels,
//! one column per declared term), a conformable `e(V)`, `e(sample)` parity and a non-empty
//! `e()` scalar inventory; an `estpost tabstat` requires every declared `e(<term>)` result
//! matrix, `e(sample)` and the `e()` inventory; an `r()`-only estimate requires the declared
//! `r()` results; a stripe-less estimate requires the dataset.
//!
//! Instrumentation is line based and fails closed on anything it cannot place exactly: a
//! statement inside a block comment, a `#delimit ;` statement whose terminating `;` is followed
//! by more code on the same line, or a line number beyond the file.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::DifferentialError;
use crate::bundles::{LockedExpectedEstimate, StagedWorkflow};
use crate::compare::compare_runs;
use crate::schema::{
    CapturedObservation, CapturedRun, DiffCase, NumericCell, ScalarValue, StripedMatrix,
};

/// `_rc` the hook exits with once it has captured the declared estimate.
pub const PROBE_SENTINEL_RC: i32 = 7319;
/// Global counting the filtered hits of the hook.
pub const PROBE_HIT_GLOBAL: &str = "RSXPROBE_HIT";
/// Global holding `e(depvar)` right after the declared estimation statement.
pub const PROBE_DEPVAR_GLOBAL: &str = "RSXPROBE_DV";
/// Captured sorted `r()` scalar names (a Stata string scalar).
pub const PROBE_R_NAMES_KEY: &str = "scalar(__rsx_rnames)";
/// Captured sorted `e()` scalar names (a Stata string scalar).
pub const PROBE_E_NAMES_KEY: &str = "scalar(__rsx_enames)";
/// Number of captured `r()` scalars.
pub const PROBE_R_COUNT_KEY: &str = "scalar(__rsx_rcount)";
/// Number of captured `e()` scalars.
pub const PROBE_E_COUNT_KEY: &str = "scalar(__rsx_ecount)";
/// `1 x k` matrix of the `r()` scalar values, columns named after the sorted `r()` scalars.
pub const PROBE_R_VALUES_MATRIX: &str = "__rsx_rvals";
/// `1 x k` matrix of the `e()` scalar values, columns named after the sorted `e()` scalars.
pub const PROBE_E_VALUES_MATRIX: &str = "__rsx_evals";

/// Prefix of the copies of declared per-variable `e()` result matrices (`estpost tabstat`
/// posts `e(<var>)` instead of `e(b)`): `__rsx_m1`, `__rsx_m2`, ...
pub const PROBE_STAT_MATRIX_PREFIX: &str = "__rsx_m";

/// At most this many declared terms are probed as `e(<term>)` result matrices.
pub const PROBE_STAT_MATRIX_CAP: usize = 16;

/// `e()` string results captured alongside the scalar state.
pub const PROBE_E_MACROS: [&str; 4] = ["e(cmd)", "e(depvar)", "e(vce)", "e(title)"];

/// All-hit probes: total number of recorded hits.
pub const PROBE_HITS_KEY: &str = "scalar(__rsx_hits)";
/// All-hit probes: the declared varlist range expanded in dataset order (string scalar).
pub const PROBE_RANGE_KEY: &str = "scalar(__rsx_range)";
/// All-hit probes: `drift:` followed by `h<hit>=<names>;` for every hit whose sorted `r()`
/// inventory differs from hit 1's (string scalar).
pub const PROBE_DRIFT_KEY: &str = "scalar(__rsx_drift)";
/// Leading marker of [`PROBE_DRIFT_KEY`] (never an empty string scalar).
pub const PROBE_DRIFT_PREFIX: &str = "drift:";
/// All-hit probes: block matrices `__rsx_h1`, `__rsx_h2`, ... of [`PROBE_HIT_BLOCK_ROWS`] rows,
/// one row per hit: the hit's 1-based position in the declared range, then the value of every
/// hit-1 `r()` scalar (sorted names). Rows past the last hit stay missing.
pub const PROBE_HIT_BLOCK_PREFIX: &str = "__rsx_h";
/// Rows per all-hit block matrix (well below Stata/SE's 11,000-row matrix limit).
pub const PROBE_HIT_BLOCK_ROWS: usize = 250;
/// Maximum number of all-hit block matrices (64,000 hits).
pub const PROBE_HIT_BLOCK_CAP: usize = 256;
/// Column stripe of the range-position column of every all-hit block matrix.
pub const PROBE_POS_COLUMN: &str = "__rsx_pos";

const PROBE_RNAMES_GLOBAL: &str = "RSXPROBE_RN";
const PROBE_NCOLS_GLOBAL: &str = "RSXPROBE_NC";
const PROBE_RANGE_GLOBAL: &str = "RSXPROBE_RNG";

/// What the declared estimate posts — derived from the declared metadata only (never from what
/// an engine happened to capture).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResultFamily {
    /// No declared stripe: a dataset checkpoint (e.g. a collapse).
    Dataset,
    /// Only `r(name)` results are declared (e.g. `summarize`).
    Returned,
    /// An estimation command: `e(b)` / `e(V)` / `e(sample)` / `e()` scalars.
    Coefficients,
    /// `estpost tabstat`: one `e(<term>)` result matrix per declared term, `e(sample)` and the
    /// `e()` scalars (no `e(b)` / `e(V)`).
    StatMatrices,
    /// `correlate`: the `r(C)` correlation matrix over exactly the declared terms, plus the
    /// `r()` scalars (no estimation results).
    Correlation,
}

/// A declared varlist range looped over by the declared statement (`first..last`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HitRange {
    pub first: String,
    pub last: String,
}

/// Where and how one declared estimate is probed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EstimateProbeSpec {
    pub name: String,
    pub source_relative_staging_path: String,
    /// First line of the declared statement range (1-based).
    pub start_line: usize,
    /// Last line of the declared statement range (1-based, `>= start_line`).
    pub end_line: usize,
    /// Lower-cased dependent variable that filters hits (`None`: every execution counts).
    pub depvar_filter: Option<String>,
    /// 1-based hit at which a single-hit estimate is captured (`1` for an all-hit probe).
    pub ordinal: usize,
    /// `eststo` / `estimates store` name restored before `e()` is captured.
    pub restore: Option<String>,
    /// Declared coefficient stripe terms (`e(b)` column names, or `r(name)` results).
    pub stripe: Vec<String>,
    /// Declared command text.
    pub command: String,
    /// What the declared estimate posts.
    pub family: ResultFamily,
    /// Declared varlist range of an all-hit loop probe (every hit is verified).
    pub all_hits: Option<HitRange>,
    /// Loop macro identifying the hit's dependent variable (a declared depvar-list loop): the
    /// depvar capture records this macro instead of `e(depvar)`.
    pub identity_macro: Option<String>,
    /// Additional declared `e()` result matrices captured and compared (`randcmd`'s
    /// `e(RCoef)`).
    pub extra_e_matrices: Vec<String>,
    /// The captured dataset of a dataset checkpoint is compared as a 1-to-1 row multiset
    /// (a declared estimate whose data come out of an upstream unstable sort; see
    /// [`LockedExpectedEstimate::row_order_invariant`]).
    pub row_order_invariant: bool,
}

impl EstimateProbeSpec {
    /// Declared `e(b)` column terms (everything that is not an `r(name)` result).
    #[must_use]
    pub fn matrix_terms(&self) -> Vec<&str> {
        self.stripe
            .iter()
            .map(String::as_str)
            .filter(|t| r_result_name(t).is_none())
            .collect()
    }

    /// Declared `r()` results (`r(mean)` -> `mean`).
    #[must_use]
    pub fn r_results(&self) -> Vec<&str> {
        self.stripe
            .iter()
            .filter_map(|t| r_result_name(t))
            .collect()
    }

    /// Expected `e(<name>)` matrix names for an `estpost tabstat` estimate (unbounded; callers
    /// validate against [`PROBE_STAT_MATRIX_CAP`] rather than silently truncating).
    fn expected_stat_matrix_names(&self) -> Vec<String> {
        if self.family != ResultFamily::StatMatrices {
            return Vec::new();
        }
        if let Some(stats) = estpost_tabstat_stat_column_names(&self.command) {
            return stats;
        }
        self.matrix_terms()
            .into_iter()
            .map(str::to_string)
            .collect()
    }

    /// For an `estpost tabstat` estimate: the actual `e()` result matrices posted (`e(<var>)`
    /// under default `columns(variables)`, or `e(<stat>)` under `columns(statistics)`), paired
    /// with the probe matrix each is copied into (`(__rsx_m1, mean)`, ...). Empty otherwise.
    #[must_use]
    pub fn stat_matrices(&self) -> Vec<(String, String)> {
        self.expected_stat_matrix_names()
            .into_iter()
            .filter(|t| is_plain_name(t))
            .take(PROBE_STAT_MATRIX_CAP)
            .enumerate()
            .map(|(i, t)| (format!("{PROBE_STAT_MATRIX_PREFIX}{}", i + 1), t))
            .collect()
    }

    /// True when an `estpost tabstat` command posts one `e(<stat>)` matrix per statistic
    /// (`columns(statistics)`) rather than one `e(<var>)` matrix per variable.
    #[must_use]
    pub fn stat_matrices_by_statistics(&self) -> bool {
        self.family == ResultFamily::StatMatrices
            && estpost_tabstat_stat_column_names(&self.command).is_some()
    }

    /// The estimate declares an `e(b)` stripe.
    #[must_use]
    pub fn expects_matrix(&self) -> bool {
        !self.matrix_terms().is_empty()
    }

    /// A declared estimate without any stripe is a dataset checkpoint (e.g. a collapse).
    #[must_use]
    pub fn compares_dataset(&self) -> bool {
        self.family == ResultFamily::Dataset
    }

    /// The estimate posts estimation results (`e(sample)` and a non-empty `e()` inventory are
    /// required).
    #[must_use]
    pub fn posts_estimation_results(&self) -> bool {
        matches!(
            self.family,
            ResultFamily::Coefficients | ResultFamily::StatMatrices
        )
    }
}

fn is_plain_name(term: &str) -> bool {
    let mut chars = term.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
        && term.len() <= 32
}

/// Split a Stata command at its first top-level option comma (outside `"..."`, `` `"..."' ``,
/// and balanced `(...)`), returning the options substring. UTF-8 safe.
fn split_top_level_options(command: &str) -> Option<&str> {
    let mut chars = command.char_indices().peekable();
    let mut paren_depth = 0usize;
    let mut in_double = false;
    let mut compound_depth = 0usize;
    while let Some((idx, ch)) = chars.next() {
        if compound_depth > 0 {
            if ch == '`' && chars.peek().is_some_and(|&(_, next)| next == '"') {
                chars.next();
                compound_depth += 1;
            } else if ch == '"' && chars.peek().is_some_and(|&(_, next)| next == '\'') {
                chars.next();
                compound_depth -= 1;
            }
            continue;
        }
        if in_double {
            if ch == '"' {
                in_double = false;
            }
            continue;
        }
        if ch == '`' && chars.peek().is_some_and(|&(_, next)| next == '"') {
            chars.next();
            compound_depth = 1;
        } else if ch == '"' {
            in_double = true;
        } else if ch == '(' {
            paren_depth += 1;
        } else if ch == ')' {
            paren_depth = paren_depth.saturating_sub(1);
        } else if ch == ',' && paren_depth == 0 {
            return Some(&command[idx + ch.len_utf8()..]);
        }
    }
    None
}

/// Split `command` on top-level `;` (outside `"..."`, `` `"..."' ``, and `(...)`) and return the
/// `estpost tabstat` part if present, otherwise the whole command.
fn estpost_tabstat_command_part(command: &str) -> &str {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut chars = command.char_indices().peekable();
    let mut paren_depth = 0usize;
    let mut in_double = false;
    let mut compound_depth = 0usize;
    while let Some((idx, ch)) = chars.next() {
        if compound_depth > 0 {
            if ch == '`' && chars.peek().is_some_and(|&(_, next)| next == '"') {
                chars.next();
                compound_depth += 1;
            } else if ch == '"' && chars.peek().is_some_and(|&(_, next)| next == '\'') {
                chars.next();
                compound_depth -= 1;
            }
            continue;
        }
        if in_double {
            if ch == '"' {
                in_double = false;
            }
            continue;
        }
        if ch == '`' && chars.peek().is_some_and(|&(_, next)| next == '"') {
            chars.next();
            compound_depth = 1;
        } else if ch == '"' {
            in_double = true;
        } else if ch == '(' {
            paren_depth += 1;
        } else if ch == ')' {
            paren_depth = paren_depth.saturating_sub(1);
        } else if ch == ';' && paren_depth == 0 {
            parts.push(&command[start..idx]);
            start = idx + 1;
        }
    }
    parts.push(&command[start..]);
    parts
        .into_iter()
        .find(|part| {
            command_tokens(part).is_some_and(|tokens| {
                tokens.len() >= 2
                    && tokens[0].eq_ignore_ascii_case("estpost")
                    && tokens[1].eq_ignore_ascii_case("tabstat")
            })
        })
        .unwrap_or(command)
}

/// If `command` is `estpost tabstat ..., columns(statistics)`, return the unique posted
/// `e(<stat>)` matrix names in declaration order (defaulting to `["mean"]` when `statistics(...)`
/// is omitted).
fn estpost_tabstat_stat_column_names(command: &str) -> Option<Vec<String>> {
    let opts = split_top_level_options(estpost_tabstat_command_part(command))?;
    let mut cols_is_statistics = false;
    let mut stats: Vec<String> = Vec::new();
    let mut chars = opts.char_indices().peekable();
    while let Some(&(start, ch)) = chars.peek() {
        if ch.is_whitespace() {
            chars.next();
            continue;
        }
        if !(ch.is_ascii_alphanumeric() || ch == '_') {
            // Skip non-identifier punctuation or Unicode safely by character boundary.
            chars.next();
            continue;
        }
        let name_start = start;
        let mut name_end = start;
        while let Some(&(idx, c)) = chars.peek() {
            if c.is_ascii_alphanumeric() || c == '_' {
                name_end = idx + c.len_utf8();
                chars.next();
            } else {
                break;
            }
        }
        let name = opts[name_start..name_end].to_ascii_lowercase();
        let arg = {
            let mut lookahead = chars.clone();
            while lookahead.peek().is_some_and(|&(_, c)| c.is_whitespace()) {
                lookahead.next();
            }
            if let Some(&(open_idx, '(')) = lookahead.peek() {
                chars = lookahead;
                chars.next();
                let arg_start = open_idx + 1;
                let mut arg_end = opts.len();
                let mut depth = 1usize;
                let mut in_double = false;
                let mut compound_depth = 0usize;
                while let Some((idx, c)) = chars.next() {
                    if compound_depth > 0 {
                        if c == '`' && chars.peek().is_some_and(|&(_, next)| next == '"') {
                            chars.next();
                            compound_depth += 1;
                        } else if c == '"' && chars.peek().is_some_and(|&(_, next)| next == '\'') {
                            chars.next();
                            compound_depth -= 1;
                        }
                        continue;
                    }
                    if in_double {
                        if c == '"' {
                            in_double = false;
                        }
                        continue;
                    }
                    if c == '`' && chars.peek().is_some_and(|&(_, next)| next == '"') {
                        chars.next();
                        compound_depth = 1;
                    } else if c == '"' {
                        in_double = true;
                    } else if c == '(' {
                        depth += 1;
                    } else if c == ')' {
                        depth -= 1;
                        if depth == 0 {
                            arg_end = idx;
                            break;
                        }
                    }
                }
                Some(opts[arg_start..arg_end].trim())
            } else {
                None
            }
        };
        if let Some(arg_str) = arg {
            if !name.is_empty() && "columns".starts_with(&name) {
                let first = arg_str
                    .split_whitespace()
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase();
                cols_is_statistics = !first.is_empty() && "statistics".starts_with(&first);
            } else if !name.is_empty()
                && ("statistics".starts_with(&name) || "stats".starts_with(&name))
            {
                for tok in arg_str.split_whitespace() {
                    let lower = tok.to_ascii_lowercase();
                    let push_unique = |out: &mut Vec<String>, s: &str| {
                        if !out.iter().any(|existing| existing == s) {
                            out.push(s.to_string());
                        }
                    };
                    match lower.as_str() {
                        "n" => push_unique(&mut stats, "count"),
                        "me" | "mea" | "mean" => push_unique(&mut stats, "mean"),
                        "co" | "cou" | "coun" | "count" => push_unique(&mut stats, "count"),
                        "su" | "sum" => push_unique(&mut stats, "sum"),
                        "ma" | "max" => push_unique(&mut stats, "max"),
                        "mi" | "min" => push_unique(&mut stats, "min"),
                        "ra" | "ran" | "rang" | "range" => push_unique(&mut stats, "range"),
                        "sd" => push_unique(&mut stats, "sd"),
                        "v" | "va" | "var" | "variance" => push_unique(&mut stats, "variance"),
                        "cv" => push_unique(&mut stats, "cv"),
                        s if s.len() >= 3 && "semean".starts_with(s) => {
                            push_unique(&mut stats, "semean");
                        }
                        s if s.len() >= 2 && "skewness".starts_with(s) => {
                            push_unique(&mut stats, "skewness");
                        }
                        s if "kurtosis".starts_with(s) => push_unique(&mut stats, "kurtosis"),
                        s if s.len() >= 3 && "median".starts_with(s) => {
                            push_unique(&mut stats, "p50");
                        }
                        "q" => {
                            push_unique(&mut stats, "p25");
                            push_unique(&mut stats, "p50");
                            push_unique(&mut stats, "p75");
                        }
                        other => push_unique(&mut stats, other),
                    }
                }
            }
        }
    }
    if !cols_is_statistics {
        return None;
    }
    if stats.is_empty() {
        stats.push("mean".to_string());
    }
    Some(stats)
}

fn r_result_name(term: &str) -> Option<&str> {
    let inner = term.strip_prefix("r(")?.strip_suffix(')')?;
    (!inner.is_empty() && inner.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .then_some(inner)
}

fn probe_err(message: impl Into<String>) -> DifferentialError {
    DifferentialError::InvalidCase(message.into())
}

const MODIFIERS: [&str; 15] = [
    "qui", "quie", "quiet", "quietl", "quietly", "noi", "nois", "noisi", "noisil", "noisily",
    "cap", "capt", "captu", "captur", "capture",
];

const COLON_PREFIXES: [&str; 15] = [
    "by",
    "bys",
    "byso",
    "bysor",
    "bysort",
    "xi",
    "eststo",
    "statsby",
    "rolling",
    "bootstrap",
    "jackknife",
    "svy",
    "mi",
    "frame",
    "version",
];

/// Tokens of one command after its `quietly` / `capture` / `noisily` modifiers and `prefix:`
/// chains (`bysort g: eststo: mean x` -> `[mean, x]`). `None` when a prefix has no `:`.
fn command_tokens(command: &str) -> Option<Vec<&str>> {
    let mut tokens: Vec<&str> = command.split_whitespace().collect();
    loop {
        let Some(&first) = tokens.first() else {
            return Some(tokens);
        };
        let word = first.trim_end_matches(':').to_ascii_lowercase();
        if MODIFIERS.contains(&word.as_str()) {
            tokens.remove(0);
            continue;
        }
        if first.contains(':') || COLON_PREFIXES.contains(&word.as_str()) {
            let colon = tokens.iter().position(|t| t.contains(':'))?;
            let rest = tokens[colon].split_once(':').map_or("", |(_, r)| r);
            let mut next: Vec<&str> = Vec::new();
            if !rest.is_empty() {
                next.push(rest);
            }
            next.extend_from_slice(&tokens[colon + 1..]);
            tokens = next;
            continue;
        }
        return Some(tokens);
    }
}

/// The declared command posts `estpost tabstat` results (any `;`-separated part).
/// `kdensity ..., gen(...)`: the declared terms are generated dataset variables.
fn is_kdensity(command: &str) -> bool {
    command_tokens(command)
        .and_then(|tokens| tokens.first().map(|w| w.to_ascii_lowercase()))
        .is_some_and(|w| w.len() >= 2 && "kdensity".starts_with(&w))
}

/// `corr` / `correlate` (minimum abbreviation `cor`).
fn is_correlate(command: &str) -> bool {
    command_tokens(command)
        .and_then(|tokens| tokens.first().map(|w| w.to_ascii_lowercase()))
        .is_some_and(|w| w.len() >= 3 && "correlate".starts_with(&w))
}

fn is_estpost_tabstat(command: &str) -> bool {
    command.split(';').any(|part| {
        command_tokens(part).is_some_and(|tokens| {
            tokens.len() >= 2
                && tokens[0].eq_ignore_ascii_case("estpost")
                && tokens[1].eq_ignore_ascii_case("tabstat")
        })
    })
}

/// Declared varlist range `first..last` (both plain variable names).
fn varlist_range(depvar: &str) -> Option<HitRange> {
    let (first, last) = depvar.trim().split_once("..")?;
    (is_plain_name(first) && is_plain_name(last)).then(|| HitRange {
        first: first.to_string(),
        last: last.to_string(),
    })
}

/// A declared loop over a list of dependent variables (`a b c (loop, line 64)`,
/// `a b c (foreach loop over ..., f.do:6/37)`): the listed names, in loop order.
fn loop_depvar_list(depvar: &str) -> Option<Vec<String>> {
    let (names, annotation) = depvar.split_once('(')?;
    if !annotation.contains("loop") {
        return None;
    }
    let names: Vec<&str> = names.split_whitespace().collect();
    (names.len() >= 2 && names.iter().all(|n| is_plain_name(n)))
        .then(|| names.iter().map(ToString::to_string).collect())
}

/// The single local macro the declared command's dependent variable comes from
/// (`xi: reg <macro choice> treatment` -> `choice`): exactly one distinct macro may be
/// referenced.
fn command_loop_macro(command: &str) -> Option<String> {
    let mut found: Option<String> = None;
    let mut rest = command;
    while let Some(open) = rest.find('`') {
        let after = &rest[open + 1..];
        let close = after.find('\'')?;
        let name = &after[..close];
        if !is_plain_name(name) {
            return None;
        }
        match &found {
            Some(prev) if prev != name => return None,
            _ => found = Some(name.to_string()),
        }
        rest = &after[close + 1..];
    }
    found
}

/// Every probe of one locked declared estimate: a declared depvar-list loop expands into one
/// single-hit probe per listed dependent variable (named `<estimate>[<depvar>]`), each hit
/// identified by the loop macro of the declared command; any other estimate is one probe.
pub fn probe_specs(
    locked: &LockedExpectedEstimate,
) -> Result<Vec<EstimateProbeSpec>, DifferentialError> {
    let Some(list) = locked.estimate.depvar.as_deref().and_then(loop_depvar_list) else {
        return Ok(vec![probe_spec(locked)?]);
    };
    let name = &locked.estimate.name;
    let macro_name = command_loop_macro(&locked.estimate.command).ok_or_else(|| {
        probe_err(format!(
            "estimate {name}: the depvar-list loop command {:?} does not reference exactly one loop macro",
            locked.estimate.command
        ))
    })?;
    let mut first = locked.clone();
    first.estimate.depvar = Some(list[0].clone());
    let base = probe_spec(&first)?;
    if base.ordinal != 1 || base.restore.is_some() || base.all_hits.is_some() {
        return Err(probe_err(format!(
            "estimate {name}: a depvar-list loop probe cannot declare a hit ordinal, an eststo restore or a varlist range"
        )));
    }
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::with_capacity(list.len());
    for depvar in &list {
        let lower = depvar.to_ascii_lowercase();
        if !seen.insert(lower.clone()) {
            return Err(probe_err(format!(
                "estimate {name}: depvar {depvar} is listed twice in the declared loop"
            )));
        }
        let mut spec = base.clone();
        spec.name = format!("{name}[{depvar}]");
        spec.depvar_filter = Some(lower);
        spec.identity_macro = Some(macro_name.clone());
        out.push(spec);
    }
    Ok(out)
}

/// Parse the probe placement of one locked declared estimate.
pub fn probe_spec(locked: &LockedExpectedEstimate) -> Result<EstimateProbeSpec, DifferentialError> {
    let estimate = &locked.estimate;
    let source = &estimate.source_line;
    let colon = source
        .match_indices(':')
        .map(|(idx, _)| idx)
        .find(|idx| {
            source[idx + 1..]
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_digit())
        })
        .ok_or_else(|| {
            probe_err(format!(
                "estimate {}: source_line {source:?} is not <file>:<line>",
                estimate.name
            ))
        })?;
    let rest = &source[colon + 1..];
    let start_digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let start: usize = start_digits.parse().map_err(|_| {
        probe_err(format!(
            "estimate {}: bad line in {source:?}",
            estimate.name
        ))
    })?;
    let after_start = &rest[start_digits.len()..];
    let end = match after_start.strip_prefix('-') {
        Some(tail) => {
            let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();
            digits.parse().map_err(|_| {
                probe_err(format!(
                    "estimate {}: bad line range in {source:?}",
                    estimate.name
                ))
            })?
        }
        None => start,
    };
    if start == 0 || end < start || start != locked.source_line_start {
        return Err(probe_err(format!(
            "estimate {}: line range {start}-{end} of {source:?} is inconsistent with the locked start line {}",
            estimate.name, locked.source_line_start
        )));
    }
    let declared_ordinal = parenthesized_number(source, "loop iteration")
        .or_else(|| parenthesized_number(source, "sample"));
    let ordinal = declared_ordinal.unwrap_or(1);
    if ordinal == 0 {
        return Err(probe_err(format!(
            "estimate {}: ordinal 0 in {source:?}",
            estimate.name
        )));
    }
    let restore = parenthesized_word(&estimate.sample, "eststo");
    let declared_depvar = estimate
        .depvar
        .as_deref()
        .map(str::trim)
        .filter(|d| !d.is_empty());
    let all_hits = match declared_depvar {
        Some(d) if d.contains("..") => Some(varlist_range(d).ok_or_else(|| {
            probe_err(format!(
                "estimate {}: depvar range {d:?} is not <var>..<var>",
                estimate.name
            ))
        })?),
        _ => None,
    };
    let depvar_filter = declared_depvar
        .filter(|d| !d.contains(".."))
        .map(str::to_ascii_lowercase);
    if let Some(dv) = &depvar_filter
        && !dv
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'))
    {
        return Err(probe_err(format!(
            "estimate {}: depvar {dv:?} is not a plain (time-series operated) variable name",
            estimate.name
        )));
    }
    if let Some(name) = &restore
        && !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err(probe_err(format!(
            "estimate {}: eststo name {name:?} is not a plain name",
            estimate.name
        )));
    }
    let stripe = estimate.coefficient_stripe.clone();
    let has_matrix_terms = stripe.iter().any(|t| r_result_name(t).is_none());
    let has_r_results = stripe.iter().any(|t| r_result_name(t).is_some());
    let family = if stripe.is_empty() || (is_kdensity(&estimate.command) && !has_r_results) {
        ResultFamily::Dataset
    } else if !has_matrix_terms {
        ResultFamily::Returned
    } else if is_estpost_tabstat(&estimate.command) {
        ResultFamily::StatMatrices
    } else if is_correlate(&estimate.command) && !has_r_results {
        ResultFamily::Correlation
    } else {
        ResultFamily::Coefficients
    };
    if all_hits.is_some() {
        // A declared range is a loop over measures: every hit is verified, so no single
        // ordinal / restore may be declared and only r() results are recorded per hit.
        if declared_ordinal.is_some() || restore.is_some() {
            return Err(probe_err(format!(
                "estimate {}: a varlist-range loop probe cannot also declare a single hit ordinal or an eststo restore",
                estimate.name
            )));
        }
        if family != ResultFamily::Returned || !has_r_results {
            return Err(probe_err(format!(
                "estimate {}: a varlist-range loop probe must declare r() results only",
                estimate.name
            )));
        }
    }
    if family == ResultFamily::StatMatrices {
        let terms: Vec<&String> = stripe
            .iter()
            .filter(|t| r_result_name(t).is_none())
            .collect();
        if terms.len() > PROBE_STAT_MATRIX_CAP || !terms.iter().all(|t| is_plain_name(t)) {
            return Err(probe_err(format!(
                "estimate {}: estpost tabstat terms must be at most {PROBE_STAT_MATRIX_CAP} plain names",
                estimate.name
            )));
        }
        if let Some(stats) = estpost_tabstat_stat_column_names(&estimate.command)
            && (stats.len() > PROBE_STAT_MATRIX_CAP || !stats.iter().all(|t| is_plain_name(t)))
        {
            return Err(probe_err(format!(
                "estimate {}: estpost tabstat columns(statistics) statistics must be at most {PROBE_STAT_MATRIX_CAP} plain names (got {})",
                estimate.name,
                stats.len()
            )));
        }
    }
    Ok(EstimateProbeSpec {
        name: estimate.name.clone(),
        source_relative_staging_path: locked.source_relative_staging_path.clone(),
        start_line: start,
        end_line: end,
        depvar_filter,
        ordinal,
        restore,
        stripe,
        command: estimate.command.clone(),
        family,
        all_hits,
        identity_macro: None,
        extra_e_matrices: if family == ResultFamily::Coefficients
            && command_tokens(&estimate.command)
                .and_then(|t| t.first().map(|w| w.to_ascii_lowercase()))
                .is_some_and(|w| w.starts_with("randcmd"))
        {
            vec!["e(RCoef)".to_string()]
        } else {
            Vec::new()
        },
        row_order_invariant: locked.row_order_invariant,
    })
}

/// `(<label> N)` anywhere in `text` -> `N`.
fn parenthesized_number(text: &str, label: &str) -> Option<usize> {
    let needle = format!("({label} ");
    let start = text.find(&needle)? + needle.len();
    let digits: String = text[start..]
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    if text[start + digits.len()..].starts_with(')') {
        digits.parse().ok()
    } else {
        None
    }
}

/// `(<label> WORD)` anywhere in `text` -> `WORD`.
fn parenthesized_word(text: &str, label: &str) -> Option<String> {
    let needle = format!("({label} ");
    let start = text.find(&needle)? + needle.len();
    let end = text[start..].find(')')? + start;
    let word = text[start..end].trim();
    (!word.is_empty() && !word.contains(char::is_whitespace)).then(|| word.to_string())
}

// ---------------------------------------------------------------------------------------------
// Line scanning (strings, `//`, `///`, nested `/* */`, `#delimit`)
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Delimiter {
    Cr,
    Semicolon,
}

#[derive(Debug, Default)]
struct LineScan {
    /// Byte offsets of `;` outside strings and comments.
    semicolons: Vec<usize>,
    /// One past the last code byte (outside comments, ignoring trailing whitespace).
    code_end: usize,
    /// The line ends in a `///` continuation.
    continued: bool,
}

/// Scan one line, updating the block-comment depth carried across lines.
fn scan_line(line: &[u8], block_depth: &mut usize) -> LineScan {
    let mut scan = LineScan::default();
    let mut simple_string = false;
    let mut compound_depth = 0usize;
    let mut i = 0usize;
    let n = line.len();
    let preceded_by_space = |i: usize| i == 0 || line[i - 1].is_ascii_whitespace();
    while i < n {
        let b = line[i];
        let next = line.get(i + 1).copied();
        if *block_depth > 0 {
            if b == b'/' && next == Some(b'*') {
                *block_depth += 1;
                i += 2;
            } else if b == b'*' && next == Some(b'/') {
                *block_depth -= 1;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if simple_string {
            if b == b'"' {
                simple_string = false;
            }
            scan.code_end = i + 1;
            i += 1;
            continue;
        }
        if compound_depth > 0 {
            if b == b'`' && next == Some(b'"') {
                compound_depth += 1;
                i += 2;
            } else if b == b'"' && next == Some(b'\'') {
                compound_depth -= 1;
                i += 2;
            } else {
                i += 1;
            }
            scan.code_end = i;
            continue;
        }
        match b {
            b'`' if next == Some(b'"') => {
                compound_depth = 1;
                i += 2;
                scan.code_end = i;
            }
            b'"' => {
                simple_string = true;
                i += 1;
                scan.code_end = i;
            }
            b'/' if next == Some(b'*') => {
                *block_depth += 1;
                i += 2;
            }
            b'/' if next == Some(b'/') && preceded_by_space(i) => {
                scan.continued = line.get(i + 2) == Some(&b'/');
                break;
            }
            b';' => {
                scan.semicolons.push(i);
                i += 1;
                scan.code_end = i;
            }
            _ => {
                if !b.is_ascii_whitespace() {
                    scan.code_end = i + 1;
                }
                i += 1;
            }
        }
    }
    scan
}

/// `#delimit ;` / `#d cr` on a line (outside a block comment) -> the new delimiter.
fn delimit_directive(line: &[u8]) -> Option<Delimiter> {
    let text = String::from_utf8_lossy(line);
    let trimmed = text.trim();
    let rest = trimmed
        .strip_prefix("#delimit")
        .or_else(|| trimmed.strip_prefix("#d"))?;
    match rest.trim() {
        ";" => Some(Delimiter::Semicolon),
        "cr" => Some(Delimiter::Cr),
        _ => None,
    }
}

/// One source line: its bytes without the terminator, and the terminator (`\n`, `\r\n`, or none).
struct SourceLine<'a> {
    body: &'a [u8],
    terminator: &'a [u8],
}

fn split_lines(source: &[u8]) -> Vec<SourceLine<'_>> {
    let mut lines = Vec::new();
    let mut start = 0usize;
    for (idx, b) in source.iter().enumerate() {
        if *b == b'\n' {
            let (body_end, term_start) = if idx > start && source[idx - 1] == b'\r' {
                (idx - 1, idx - 1)
            } else {
                (idx, idx)
            };
            lines.push(SourceLine {
                body: &source[start..body_end],
                terminator: &source[term_start..=idx],
            });
            start = idx + 1;
        } else if *b == b'\r' && source.get(idx + 1) != Some(&b'\n') {
            // A lone CR (classic Mac OS) ends a line too, exactly as Stata reads it.
            lines.push(SourceLine {
                body: &source[start..idx],
                terminator: &source[idx..=idx],
            });
            start = idx + 1;
        }
    }
    if start < source.len() {
        lines.push(SourceLine {
            body: &source[start..],
            terminator: &[],
        });
    }
    lines
}

/// Per-line delimiter in effect and block-comment depth at the START of each line.
fn line_states(lines: &[SourceLine<'_>]) -> Vec<(Delimiter, usize)> {
    let mut states = Vec::with_capacity(lines.len());
    let mut delimiter = Delimiter::Cr;
    let mut depth = 0usize;
    for line in lines {
        states.push((delimiter, depth));
        let starts_in_comment = depth > 0;
        scan_line(line.body, &mut depth);
        if !starts_in_comment && let Some(next) = delimit_directive(line.body) {
            delimiter = next;
        }
    }
    states
}

/// 0-based index of the last line of the statement starting at 0-based line `start`.
fn statement_end(
    lines: &[SourceLine<'_>],
    states: &[(Delimiter, usize)],
    start: usize,
    label: &str,
) -> Result<usize, DifferentialError> {
    let (delimiter, depth_at_start) = states[start];
    if depth_at_start > 0 {
        return Err(probe_err(format!(
            "{label}: line {} starts inside a block comment",
            start + 1
        )));
    }
    let mut depth = 0usize;
    match delimiter {
        Delimiter::Cr => {
            let mut idx = start;
            loop {
                let scan = scan_line(lines[idx].body, &mut depth);
                if !scan.continued && depth == 0 {
                    return Ok(idx);
                }
                idx += 1;
                if idx >= lines.len() {
                    return Err(probe_err(format!(
                        "{label}: statement at line {} runs past the end of the file",
                        start + 1
                    )));
                }
            }
        }
        Delimiter::Semicolon => {
            for (idx, line) in lines.iter().enumerate().skip(start) {
                let scan = scan_line(line.body, &mut depth);
                if let Some(&pos) = scan.semicolons.first() {
                    if pos + 1 != scan.code_end || depth > 0 {
                        return Err(probe_err(format!(
                            "{label}: the `;` ending the statement at line {} is followed by more code on line {}",
                            start + 1,
                            idx + 1
                        )));
                    }
                    return Ok(idx);
                }
            }
            Err(probe_err(format!(
                "{label}: `#delimit ;` statement at line {} has no terminating `;`",
                start + 1
            )))
        }
    }
}

/// The code text of the logical statement spanning 0-based lines `start..=end` (comments and
/// `///` continuations removed; a `#delimit ;` terminator dropped).
fn statement_text(lines: &[SourceLine<'_>], start: usize, end: usize) -> String {
    let mut depth = 0usize;
    let mut text = String::new();
    for line in &lines[start..=end] {
        let scan = scan_line(line.body, &mut depth);
        let code = String::from_utf8_lossy(&line.body[..scan.code_end.min(line.body.len())]);
        let code = if scan.continued {
            code.trim_end().trim_end_matches('/')
        } else {
            code.trim_end()
        };
        if !text.is_empty() {
            text.push(' ');
        }
        text.push_str(code.trim());
    }
    text.trim().trim_end_matches(';').trim().to_string()
}

/// The loop macro the declared loop statement summarizes (`sum `var' if ...` -> `var`): its
/// first argument must be a single local-macro reference, re-expanded by the hook at every hit
/// to identify the measure the hit summarized. Its command must be the declared command.
fn loop_identity(
    statement: &str,
    declared_command: &str,
    label: &str,
) -> Result<String, DifferentialError> {
    let tokens = command_tokens(statement)
        .ok_or_else(|| probe_err(format!("{label}: cannot parse the statement {statement:?}")))?;
    let declared = command_tokens(declared_command).unwrap_or_default();
    let (Some(command), Some(argument)) = (tokens.first(), tokens.get(1)) else {
        return Err(probe_err(format!(
            "{label}: the statement {statement:?} has no argument to identify a hit"
        )));
    };
    // `_pctile <macro>, p(50)`: the options comma is not part of the argument.
    let argument = argument.split(',').next().unwrap_or(argument);
    if !declared
        .first()
        .is_some_and(|d| d.eq_ignore_ascii_case(command))
    {
        return Err(probe_err(format!(
            "{label}: the statement command {command:?} is not the declared command {declared_command:?}"
        )));
    }
    argument
        .strip_prefix('`')
        .and_then(|a| a.strip_suffix('\''))
        .filter(|name| is_plain_name(name))
        .map(str::to_string)
        .ok_or_else(|| {
            probe_err(format!(
                "{label}: the loop statement argument {argument:?} is not a single loop macro"
            ))
        })
}

/// A varlist element: a variable name or a `first-last` range of names.
fn varlist_element_bounds(element: &str) -> Option<(&str, &str)> {
    match element.split_once('-') {
        Some((first, last)) if is_plain_name(first) && is_plain_name(last) => Some((first, last)),
        None if is_plain_name(element) => Some((element, element)),
        _ => None,
    }
}

/// The varlist of the `foreach <macro> of varlist <list> {` loop that binds `macro` around the
/// statement at 0-based line `start` (the nearest preceding header). The list must span the
/// declared range: its first variable is `range.first` and its last `range.last`.
fn enclosing_loop_varlist(
    lines: &[SourceLine<'_>],
    states: &[(Delimiter, usize)],
    start: usize,
    macro_name: &str,
    range: &HitRange,
    label: &str,
) -> Result<String, DifferentialError> {
    for idx in (0..start).rev() {
        if states[idx].1 > 0 {
            continue;
        }
        let head = String::from_utf8_lossy(lines[idx].body);
        let mut words = head.split_whitespace();
        if words.next() != Some("foreach") || words.next() != Some(macro_name) {
            continue;
        }
        let end = statement_end(lines, states, idx, label)?;
        let text = statement_text(lines, idx, end);
        let tokens: Vec<&str> = text.split_whitespace().collect();
        let list = match tokens.as_slice() {
            ["foreach", m, "of", "varlist", list @ .., "{"] if *m == macro_name && end < start => {
                list
            }
            _ => {
                return Err(probe_err(format!(
                    "{label}: the loop binding `{macro_name}' at line {} is not `foreach {macro_name} of varlist <list> {{` enclosing the statement",
                    idx + 1
                )));
            }
        };
        let bounds: Option<Vec<(&str, &str)>> =
            list.iter().map(|e| varlist_element_bounds(e)).collect();
        let Some(bounds) = bounds.filter(|b| !b.is_empty()) else {
            return Err(probe_err(format!(
                "{label}: the loop varlist {list:?} at line {} is not a list of variable names / ranges",
                idx + 1
            )));
        };
        let (first, last) = (bounds[0].0, bounds[bounds.len() - 1].1);
        if first != range.first || last != range.last {
            return Err(probe_err(format!(
                "{label}: the loop at line {} runs over {first}..{last}, not the declared {}..{}",
                idx + 1,
                range.first,
                range.last
            )));
        }
        return Ok(list.join(" "));
    }
    Err(probe_err(format!(
        "{label}: no `foreach {macro_name} of varlist` loop encloses the declared statement"
    )))
}

fn depvar_capture_statements(spec: &EstimateProbeSpec) -> Vec<String> {
    let source = spec
        .identity_macro
        .as_ref()
        .map_or_else(|| "`e(depvar)'".to_string(), |m| format!("`{m}'"));
    vec![format!("global {PROBE_DEPVAR_GLOBAL} `\"{source}\"'")]
}

/// Record every `<class>()` scalar: its sorted names (string scalar), their count, and their
/// values packed into one `1 x k` matrix whose column stripe is the sorted names (one observable
/// per class keeps the export small however many scalars a command leaves).
fn capture_class_statements(class: char, out: &mut Vec<String>) {
    let matrix = format!("__rsx_{class}vals");
    out.push(format!("local __rsx_names : {class}(scalars)"));
    out.push("local __rsx_names : list sort __rsx_names".to_string());
    out.push(format!("scalar __rsx_{class}names = `\"`__rsx_names'\"'"));
    out.push("local __rsx_k : word count `__rsx_names'".to_string());
    out.push(format!("scalar __rsx_{class}count = `__rsx_k'"));
    out.push(format!("capture matrix drop {matrix}"));
    out.push("if `__rsx_k' > 0 {".to_string());
    out.push(format!("matrix {matrix} = J(1, `__rsx_k', .)"));
    out.push(format!("matrix colnames {matrix} = `__rsx_names'"));
    out.push("local __rsx_i 0".to_string());
    out.push("foreach __rsx_s of local __rsx_names {".to_string());
    out.push("local ++__rsx_i".to_string());
    out.push(format!(
        "matrix {matrix}[1, `__rsx_i'] = {class}(`__rsx_s')"
    ));
    out.push("}".to_string());
    out.push("}".to_string());
}

/// The loop an all-hit probe instruments: the loop macro the declared statement summarizes and
/// the varlist of the `foreach` that binds it (spanning the declared range).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoopBinding {
    pub macro_name: String,
    pub varlist: String,
}

/// The all-hit loop hook: every hit appends one row (position of the summarized variable in the
/// loop's expanded varlist + every hit-1 `r()` scalar) to the current block matrix; the run is
/// never aborted. Only plain `r()`-preserving commands run here (macro functions, `scalar`,
/// `matrix`), so the loop body after the statement still sees the statement's `r()` results.
fn all_hits_hook(binding: &LoopBinding) -> Vec<String> {
    let identity = format!("`{}'", binding.macro_name);
    let rows = PROBE_HIT_BLOCK_ROWS;
    let hit = PROBE_HIT_GLOBAL;
    let rn = PROBE_RNAMES_GLOBAL;
    let nc = PROBE_NCOLS_GLOBAL;
    let rng = PROBE_RANGE_GLOBAL;
    let block = PROBE_HIT_BLOCK_PREFIX;
    vec![
        format!("if `\"${hit}\"' == \"\" global {hit} 0"),
        format!("global {hit} = ${hit} + 1"),
        "local __rsx_names : r(scalars)".to_string(),
        "local __rsx_names : list sort __rsx_names".to_string(),
        format!("if ${hit} == 1 {{"),
        "scalar __rsx_rnames = `\"`__rsx_names'\"'".to_string(),
        "local __rsx_k : word count `__rsx_names'".to_string(),
        "scalar __rsx_rcount = `__rsx_k'".to_string(),
        format!("global {rn} `\"`__rsx_names'\"'"),
        format!("global {nc} = `__rsx_k' + 1"),
        "local __rsx_rng".to_string(),
        format!("foreach __rsx_v of varlist {} {{", binding.varlist),
        "local __rsx_rng `__rsx_rng' `__rsx_v'".to_string(),
        "}".to_string(),
        format!("global {rng} `__rsx_rng'"),
        "scalar __rsx_range = `\"`__rsx_rng'\"'".to_string(),
        format!("scalar __rsx_drift = \"{PROBE_DRIFT_PREFIX}\""),
        "}".to_string(),
        format!(
            "if `\"`__rsx_names'\"' != `\"${rn}\"' scalar __rsx_drift = __rsx_drift + `\"h${hit}=`__rsx_names';\"'"
        ),
        format!("scalar __rsx_hits = ${hit}"),
        format!("local __rsx_b = ceil(${hit} / {rows})"),
        format!("local __rsx_i = ${hit} - (`__rsx_b' - 1) * {rows}"),
        "if `__rsx_i' == 1 {".to_string(),
        format!("matrix {block}`__rsx_b' = J({rows}, ${nc}, .)"),
        format!("matrix colnames {block}`__rsx_b' = {PROBE_POS_COLUMN} ${rn}"),
        "}".to_string(),
        format!("local __rsx_rng ${rng}"),
        format!("local __rsx_p : list posof \"{identity}\" in __rsx_rng"),
        format!("matrix {block}`__rsx_b'[`__rsx_i', 1] = `__rsx_p'"),
        "local __rsx_j 1".to_string(),
        format!("foreach __rsx_s of global {rn} {{"),
        "local ++__rsx_j".to_string(),
        format!("matrix {block}`__rsx_b'[`__rsx_i', `__rsx_j'] = r(`__rsx_s')"),
        "}".to_string(),
    ]
}

/// The hook statements (without terminators) for `spec`. `binding` is the instrumented loop of
/// an all-hit probe; single-hit probes ignore it.
pub fn hook_statements(
    spec: &EstimateProbeSpec,
    binding: Option<&LoopBinding>,
) -> Result<Vec<String>, DifferentialError> {
    if spec.all_hits.is_some() {
        let binding = binding.ok_or_else(|| {
            probe_err(format!(
                "estimate {}: an all-hit loop probe needs the instrumented loop binding",
                spec.name
            ))
        })?;
        return Ok(all_hits_hook(binding));
    }
    let mut out = vec![format!(
        "if `\"${PROBE_HIT_GLOBAL}\"' == \"\" global {PROBE_HIT_GLOBAL} 0"
    )];
    if let Some(dv) = &spec.depvar_filter {
        out.push(format!(
            "if lower(`\"${PROBE_DEPVAR_GLOBAL}\"') == \"{dv}\" {{"
        ));
    }
    out.push(format!(
        "global {PROBE_HIT_GLOBAL} = ${PROBE_HIT_GLOBAL} + 1"
    ));
    out.push(format!("if ${PROBE_HIT_GLOBAL} == {} {{", spec.ordinal));
    capture_class_statements('r', &mut out);
    if let Some(name) = &spec.restore {
        out.push(format!("estimates restore {name}"));
    }
    capture_class_statements('e', &mut out);
    for (copy, term) in spec.stat_matrices() {
        out.push(format!("capture matrix drop {copy}"));
        out.push(format!("capture confirm matrix e({term})"));
        out.push(format!("if _rc == 0 matrix {copy} = e({term})"));
    }
    if spec.posts_estimation_results() {
        // The sentinel unwinds the hook's do-file, whose pending `preserve` would then restore
        // a snapshot taken BEFORE this estimation: Stata keeps `e()` but zeroes `e(sample)` on
        // such a restore. Cancel a preserve pending in the hook's own frame so the observation
        // sees `e(sample)` on the data the estimate was fitted on (a no-op `r(622)` otherwise).
        out.push("capture restore, not".to_string());
    }
    out.push(format!("exit {PROBE_SENTINEL_RC}"));
    out.push("}".to_string());
    if spec.depvar_filter.is_some() {
        out.push("}".to_string());
    }
    Ok(out)
}

fn render_statements(statements: &[String], delimiter: Delimiter, eol: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for statement in statements {
        out.extend_from_slice(statement.as_bytes());
        if delimiter == Delimiter::Semicolon {
            out.push(b';');
        }
        out.extend_from_slice(eol);
    }
    out
}

/// Instrument `source` (the staged bytes of the declared script) for `spec`.
///
/// The depvar capture (when the estimate filters on a dependent variable) is inserted after the
/// logical end of the statement at `start_line`, and the hook after the logical end of the
/// statement at `end_line`, each in the `#delimit` mode in effect there and with the line's own
/// terminator.
pub fn instrument_source(
    source: &[u8],
    spec: &EstimateProbeSpec,
) -> Result<Vec<u8>, DifferentialError> {
    let label = format!("estimate {}", spec.name);
    let lines = split_lines(source);
    if spec.end_line > lines.len() || spec.start_line == 0 {
        return Err(probe_err(format!(
            "{label}: line range {}-{} is beyond {} ({} lines)",
            spec.start_line,
            spec.end_line,
            spec.source_relative_staging_path,
            lines.len()
        )));
    }
    let states = line_states(&lines);
    let start_end = statement_end(&lines, &states, spec.start_line - 1, &label)?;
    let hook_end = statement_end(&lines, &states, spec.end_line - 1, &label)?;
    if hook_end < start_end {
        return Err(probe_err(format!(
            "{label}: the statement range ends before the estimation statement"
        )));
    }
    let binding = match &spec.all_hits {
        Some(range) => {
            let statement = statement_text(&lines, spec.start_line - 1, start_end);
            let macro_name = loop_identity(&statement, &spec.command, &label)?;
            let varlist = enclosing_loop_varlist(
                &lines,
                &states,
                spec.start_line - 1,
                &macro_name,
                range,
                &label,
            )?;
            Some(LoopBinding {
                macro_name,
                varlist,
            })
        }
        None => None,
    };
    let eol_of = |idx: usize| -> &[u8] {
        match lines[idx].terminator {
            [] => b"\n",
            other => other,
        }
    };
    let mut insertions: Vec<(usize, Vec<String>)> = Vec::new();
    if spec.depvar_filter.is_some() {
        let mut capture_spec = spec.clone();
        if capture_spec.identity_macro.is_none()
            && spec
                .source_relative_staging_path
                .to_ascii_lowercase()
                .ends_with(".ado")
        {
            // Inside a program `e(depvar)` says nothing about the summarized variable: the
            // statement's own single-macro first argument (`_pctile <macro Y>`) identifies it.
            let statement = statement_text(&lines, spec.start_line - 1, start_end);
            capture_spec.identity_macro = Some(loop_identity(&statement, &spec.command, &label)?);
        }
        insertions.push((start_end, depvar_capture_statements(&capture_spec)));
    }
    let hook = hook_statements(spec, binding.as_ref())?;
    match insertions.last_mut() {
        Some((idx, statements)) if *idx == hook_end => statements.extend(hook),
        _ => insertions.push((hook_end, hook)),
    }
    let mut out = Vec::with_capacity(source.len() + 4096);
    let mut next = insertions.iter().peekable();
    for (idx, line) in lines.iter().enumerate() {
        out.extend_from_slice(line.body);
        out.extend_from_slice(line.terminator);
        if let Some((at, statements)) = next.peek()
            && *at == idx
        {
            if line.terminator.is_empty() {
                out.extend_from_slice(eol_of(idx));
            }
            // The mode in effect for the NEXT statement is the one of the statement just ended.
            let delimiter = states[idx].0;
            out.extend_from_slice(&render_statements(statements, delimiter, eol_of(idx)));
            next.next();
        }
    }
    Ok(out)
}

/// The probe harness: the locked harness with its single `do "<entry>"` line run under
/// `capture noisily` (so the sentinel abort reaches the observation point).
pub fn probe_harness_script(harness_do_script: &str) -> Result<String, DifferentialError> {
    let mut found = 0usize;
    let mut out = String::with_capacity(harness_do_script.len() + 32);
    for line in harness_do_script.split_inclusive('\n') {
        if line.starts_with("do \"") {
            found += 1;
            out.push_str("capture noisily ");
        }
        out.push_str(line);
    }
    if found != 1 {
        return Err(probe_err(format!(
            "harness script has {found} `do \"...\"` entry lines (expected exactly 1)"
        )));
    }
    Ok(out)
}

/// Name of all-hit block matrix `k` (1-based).
#[must_use]
pub fn hit_block_name(k: usize) -> String {
    format!("{PROBE_HIT_BLOCK_PREFIX}{k}")
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(ToString::to_string).collect()
}

/// Stage-local helper script staged into batched probe runs to persist each probe's
/// `e()`/`r()`/`e(sample)` snapshot JSON to `${RUSTATA_STAGE_ROOT}/__rsx_pb_<slot>.json`
/// without aborting or disturbing the workflow's `e()`, `r()`, `_rc`, `preserve`, or dataset.
pub const BATCHED_PROBE_DUMPER_DO: &str = "__rsx_pb_dump.do";

/// Output filename written for batched probe `slot` (1-based).
#[must_use]
pub fn batched_probe_output_file(slot: usize) -> String {
    format!("__rsx_pb_{slot}.json")
}

/// Whether `spec` can safely execute inside a single-pass multi-probe batched run.
///
/// All-hit loop probes already run once to EOF; dataset checkpoints require a full `.dta`
/// snapshot; `estimates restore` probes mutate active `e()`. Every other single-hit probe
/// (`Coefficients`, `StatMatrices`, `Correlation`, `Returned`) is non-destructive and batchable.
#[must_use]
pub fn is_batchable_probe(spec: &EstimateProbeSpec) -> bool {
    spec.all_hits.is_none() && !spec.compares_dataset() && spec.restore.is_none()
}

/// Human-readable placement label of `spec` (identical for single-hit and batched probes).
#[must_use]
pub fn probe_placement(spec: &EstimateProbeSpec) -> String {
    format!(
        "{}:{}{} {}{}{}",
        spec.source_relative_staging_path,
        spec.start_line,
        if spec.end_line == spec.start_line {
            String::new()
        } else {
            format!("-{}", spec.end_line)
        },
        spec.all_hits.as_ref().map_or_else(
            || format!("hit {}", spec.ordinal),
            |range| format!("every hit over {}..{}", range.first, range.last)
        ),
        spec.depvar_filter
            .as_ref()
            .map_or_else(String::new, |dv| format!(" of depvar {dv}")),
        spec.restore
            .as_ref()
            .map_or_else(String::new, |name| format!(", estimates restore {name}"))
    )
}

/// Configure a [`DiffCase`] with the exact required/optional observables expected for `spec`
/// (shared between single-hit probe runs and per-slot batched probe evaluation so every
/// comparator invariant stays identical).
fn apply_single_probe_expectations(case: &mut DiffCase, spec: &EstimateProbeSpec) {
    case.checkpoint_expected_rcs.clear();
    case.absent_scalars.clear();
    case.absent_matrices.clear();
    case.capture_output_files.clear();
    case.output_decoders.clear();
    case.output_tolerances.clear();
    case.row_order_invariant_outputs.clear();
    case.row_order_invariant_dataset = false;
    if spec.all_hits.is_some() {
        case.expected_rc = 0;
        case.observation_sentinel_rc = None;
        case.required_scalars = strings(&[
            PROBE_R_NAMES_KEY,
            PROBE_R_COUNT_KEY,
            PROBE_HITS_KEY,
            PROBE_RANGE_KEY,
            PROBE_DRIFT_KEY,
        ]);
        case.optional_scalars.clear();
        case.required_matrices = vec![hit_block_name(1)];
        case.optional_matrices = (2..=PROBE_HIT_BLOCK_CAP).map(hit_block_name).collect();
        case.require_sample = false;
        case.compare_dataset = false;
    } else {
        case.expected_rc = PROBE_SENTINEL_RC;
        case.observation_sentinel_rc = Some(PROBE_SENTINEL_RC);
        case.required_scalars = strings(&[
            PROBE_R_NAMES_KEY,
            PROBE_E_NAMES_KEY,
            PROBE_R_COUNT_KEY,
            PROBE_E_COUNT_KEY,
        ]);
        case.optional_scalars = strings(&PROBE_E_MACROS);
        let mut required: Vec<String> = match spec.family {
            ResultFamily::Coefficients => strings(&["e(b)", "e(V)", PROBE_E_VALUES_MATRIX]),
            ResultFamily::StatMatrices => {
                let mut r: Vec<String> = spec
                    .stat_matrices()
                    .into_iter()
                    .map(|(copy, _)| copy)
                    .collect();
                r.push(PROBE_E_VALUES_MATRIX.to_string());
                r
            }
            ResultFamily::Returned => strings(&[PROBE_R_VALUES_MATRIX]),
            ResultFamily::Correlation => strings(&["r(C)", PROBE_R_VALUES_MATRIX]),
            ResultFamily::Dataset => Vec::new(),
        };
        if spec.family == ResultFamily::Coefficients && !spec.r_results().is_empty() {
            required.push(PROBE_R_VALUES_MATRIX.to_string());
        }
        required.extend(spec.extra_e_matrices.iter().cloned());
        case.optional_matrices = ["e(b)", "e(V)", PROBE_R_VALUES_MATRIX, PROBE_E_VALUES_MATRIX]
            .iter()
            .map(ToString::to_string)
            .filter(|m| !required.contains(m))
            .collect();
        case.required_matrices = required;
        case.require_sample = spec.posts_estimation_results();
        case.compare_dataset = spec.compares_dataset();
        case.row_order_invariant_dataset = spec.row_order_invariant;
    }
}

/// Pure-Stata/Mata helper `.do` script staged into a batched probe run.
///
/// Called as:
/// `quietly do "${RUSTATA_STAGE_ROOT}/__rsx_pb_dump.do" <slot> <hit> <want_sample> "<extra>" "<stat>"`
/// where `<extra>` and `<stat>` are space-separated matrix names (or `"-"` when empty).
/// Preserves `e()`, `r()`, dataset variables, and `preserve` state; writes a fail-closed
/// `double_fired` error object if the same slot's output file already exists.
#[must_use]
pub fn batched_probe_dumper_script() -> &'static str {
    r#"args __rsx_slot __rsx_hit __rsx_want_sample __rsx_extra __rsx_stat
local __rsx_out "${RUSTATA_STAGE_ROOT}/__rsx_pb_`__rsx_slot'.json"
local __rsx_already 0
capture confirm file "`__rsx_out'"
if _rc == 0 {
    local __rsx_already 1
    capture erase "`__rsx_out'"
}
local __rsx_rnames : r(scalars)
local __rsx_rnames : list sort __rsx_rnames
local __rsx_enames : e(scalars)
local __rsx_enames : list sort __rsx_enames
local __rsx_rmats : r(matrices)
local __rsx_emats : e(matrices)
local __rsx_emacros : e(macros)
local __rsx_es_var ""
if "`__rsx_want_sample'" == "1" {
    tempvar __rsx_es
    quietly generate byte `__rsx_es' = e(sample)
    local __rsx_es_var "`__rsx_es'"
}
capture mata: mata drop __rsx_pb_jstr()
capture mata: mata drop __rsx_pb_mtag()
capture mata: mata drop __rsx_pb_jnum()
capture mata: mata drop __rsx_pb_jncell()
capture mata: mata drop __rsx_pb_jstripes()
capture mata: mata drop __rsx_pb_jmatrix()
capture mata: mata drop __rsx_pb_jscalar_vec()
capture mata: mata drop __rsx_pb_write()
mata:
string scalar __rsx_pb_jstr(string scalar s)
{
    real rowvector bytes
    real scalar i, n, b
    string scalar out
    bytes = ascii(s)
    n = cols(bytes)
    out = char(34)
    for (i = 1; i <= n; i++) {
        b = bytes[i]
        if (b == 34) out = out + char(92) + char(34)
        else if (b == 92) out = out + char(92) + char(92)
        else if (b == 8) out = out + char(92) + "b"
        else if (b == 12) out = out + char(92) + "f"
        else if (b == 10) out = out + char(92) + "n"
        else if (b == 13) out = out + char(92) + "r"
        else if (b == 9) out = out + char(92) + "t"
        else if (b < 32) out = out + sprintf("%su%04x", char(92), b)
        else out = out + char(b)
    }
    return(out + char(34))
}

string scalar __rsx_pb_mtag(real scalar v)
{
    if (v == .) return(".")
    if (v == .a) return(".a")
    if (v == .b) return(".b")
    if (v == .c) return(".c")
    if (v == .d) return(".d")
    if (v == .e) return(".e")
    if (v == .f) return(".f")
    if (v == .g) return(".g")
    if (v == .h) return(".h")
    if (v == .i) return(".i")
    if (v == .j) return(".j")
    if (v == .k) return(".k")
    if (v == .l) return(".l")
    if (v == .m) return(".m")
    if (v == .n) return(".n")
    if (v == .o) return(".o")
    if (v == .p) return(".p")
    if (v == .q) return(".q")
    if (v == .r) return(".r")
    if (v == .s) return(".s")
    if (v == .t) return(".t")
    if (v == .u) return(".u")
    if (v == .v) return(".v")
    if (v == .w) return(".w")
    if (v == .x) return(".x")
    if (v == .y) return(".y")
    if (v == .z) return(".z")
    return(".")
}

string scalar __rsx_pb_jnum(real scalar v)
{
    string scalar txt
    txt = strtrim(sprintf("%24.17g", v))
    if (substr(txt, 1, 1) == ".") txt = "0" + txt
    else if (substr(txt, 1, 2) == "-.") txt = "-0." + substr(txt, 3, .)
    return(txt)
}

string scalar __rsx_pb_jncell(real scalar v)
{
    string scalar q
    q = char(34)
    if (missing(v)) {
        return("{" + q + "kind" + q + ":" + q + "missing" + q + "," + q + "value" + q + ":" + __rsx_pb_jstr(__rsx_pb_mtag(v)) + "}")
    }
    return("{" + q + "kind" + q + ":" + q + "finite" + q + "," + q + "value" + q + ":" + __rsx_pb_jnum(v) + "}")
}

string scalar __rsx_pb_jstripes(string matrix st)
{
    real scalar i, n
    string scalar out
    n = rows(st)
    out = "["
    for (i = 1; i <= n; i++) {
        if (i > 1) out = out + ","
        out = out + "[" + __rsx_pb_jstr(st[i, 1]) + "," + __rsx_pb_jstr(st[i, 2]) + "]"
    }
    return(out + "]")
}

string scalar __rsx_pb_jmatrix(string scalar fullname)
{
    real matrix m
    string matrix rs, cs
    real scalar r, c, nr, nc, first
    string scalar q, out
    q = char(34)
    m = st_matrix(fullname)
    rs = st_matrixrowstripe(fullname)
    cs = st_matrixcolstripe(fullname)
    nr = rows(m)
    nc = cols(m)
    out = "{" + q + "rows" + q + ":" + sprintf("%g", nr)
    out = out + "," + q + "cols" + q + ":" + sprintf("%g", nc)
    out = out + "," + q + "row_stripes" + q + ":" + __rsx_pb_jstripes(rs)
    out = out + "," + q + "col_stripes" + q + ":" + __rsx_pb_jstripes(cs)
    out = out + "," + q + "values" + q + ":["
    first = 1
    for (r = 1; r <= nr; r++) {
        for (c = 1; c <= nc; c++) {
            if (!first) out = out + ","
            first = 0
            out = out + __rsx_pb_jncell(m[r, c])
        }
    }
    return(out + "]}")
}

string scalar __rsx_pb_jscalar_vec(string scalar cls, string rowvector names)
{
    real scalar i, k
    real matrix vm
    real scalar v
    string scalar q, out
    q = char(34)
    k = cols(names)
    out = "{" + q + "rows" + q + ":1," + q + "cols" + q + ":" + sprintf("%g", k)
    out = out + "," + q + "row_stripes" + q + ":[[" + q + q + "," + q + "r1" + q + "]]"
    out = out + "," + q + "col_stripes" + q + ":["
    for (i = 1; i <= k; i++) {
        if (i > 1) out = out + ","
        out = out + "[" + q + q + "," + __rsx_pb_jstr(names[i]) + "]"
    }
    out = out + "]," + q + "values" + q + ":["
    for (i = 1; i <= k; i++) {
        if (i > 1) out = out + ","
        vm = st_numscalar(cls + "(" + names[i] + ")")
        v = (rows(vm) == 1 & cols(vm) == 1 ? vm[1, 1] : .)
        out = out + __rsx_pb_jncell(v)
    }
    return(out + "]}")
}

void __rsx_pb_write()
{
    string scalar q, out_path, rnames_s, enames_s, rmats_s, emats_s, emacros_s
    string scalar es_var, extra_s, stat_s, chunk, mname, nm
    string rowvector rnames, enames, rmats, emats, emacros, extras, stats, check_macros
    real scalar fh, hit, kr, ke, first_m, i, nobs, has_est
    real colvector samp
    q = char(34)
    out_path = st_local("__rsx_out")
    if (st_local("__rsx_already") == "1") {
        fh = fopen(out_path, "w")
        fwrite(fh, "{" + q + "error" + q + ":" + q + "double_fired" + q + "}" + char(10))
        fclose(fh)
        return
    }
    hit = strtoreal(st_local("__rsx_hit"))
    rnames_s = st_local("__rsx_rnames")
    enames_s = st_local("__rsx_enames")
    rmats_s = st_local("__rsx_rmats")
    emats_s = st_local("__rsx_emats")
    emacros_s = st_local("__rsx_emacros")
    es_var = st_local("__rsx_es_var")
    extra_s = st_local("__rsx_extra")
    stat_s = st_local("__rsx_stat")

    rnames = tokens(rnames_s)
    enames = tokens(enames_s)
    rmats = tokens(rmats_s)
    emats = tokens(emats_s)
    emacros = tokens(emacros_s)
    kr = cols(rnames)
    ke = cols(enames)

    fh = fopen(out_path, "w")
    fwrite(fh, "{" + q + "probe_sentinel_rc" + q + ":7319")
    fwrite(fh, "," + q + "hit" + q + ":" + sprintf("%g", hit))
    fwrite(fh, "," + q + "scalars" + q + ":{")
    fwrite(fh, q + "scalar(__rsx_rnames)" + q + ":{" + q + "kind" + q + ":" + q + "string" + q + "," + q + "value" + q + ":" + __rsx_pb_jstr(rnames_s) + "}")
    fwrite(fh, "," + q + "scalar(__rsx_enames)" + q + ":{" + q + "kind" + q + ":" + q + "string" + q + "," + q + "value" + q + ":" + __rsx_pb_jstr(enames_s) + "}")
    fwrite(fh, "," + q + "scalar(__rsx_rcount)" + q + ":{" + q + "kind" + q + ":" + q + "float" + q + "," + q + "value" + q + ":" + sprintf("%g", kr) + "}")
    fwrite(fh, "," + q + "scalar(__rsx_ecount)" + q + ":{" + q + "kind" + q + ":" + q + "float" + q + "," + q + "value" + q + ":" + sprintf("%g", ke) + "}")
    check_macros = ("cmd", "depvar", "vce", "title")
    for (i = 1; i <= cols(check_macros); i++) {
        mname = check_macros[i]
        if (anyof(emacros, mname)) {
            fwrite(fh, "," + __rsx_pb_jstr("e(" + mname + ")") + ":{" + q + "kind" + q + ":" + q + "string" + q + "," + q + "value" + q + ":" + __rsx_pb_jstr(st_global("e(" + mname + ")")) + "}")
        }
    }
    fwrite(fh, "}," + q + "matrices" + q + ":{")
    first_m = 1
    if (kr > 0) {
        if (!first_m) fwrite(fh, ",")
        first_m = 0
        fwrite(fh, q + "__rsx_rvals" + q + ":" + __rsx_pb_jscalar_vec("r", rnames))
    }
    if (ke > 0) {
        if (!first_m) fwrite(fh, ",")
        first_m = 0
        fwrite(fh, q + "__rsx_evals" + q + ":" + __rsx_pb_jscalar_vec("e", enames))
    }
    if (anyof(emats, "b")) {
        if (!first_m) fwrite(fh, ",")
        first_m = 0
        fwrite(fh, q + "e(b)" + q + ":" + __rsx_pb_jmatrix("e(b)"))
    }
    if (anyof(emats, "V")) {
        if (!first_m) fwrite(fh, ",")
        first_m = 0
        fwrite(fh, q + "e(V)" + q + ":" + __rsx_pb_jmatrix("e(V)"))
    }
    if (anyof(rmats, "C")) {
        if (!first_m) fwrite(fh, ",")
        first_m = 0
        fwrite(fh, q + "r(C)" + q + ":" + __rsx_pb_jmatrix("r(C)"))
    }
    if (extra_s != "" & extra_s != "-") {
        extras = tokens(extra_s)
        for (i = 1; i <= cols(extras); i++) {
            nm = extras[i]
            if (anyof(emats, nm)) {
                if (!first_m) fwrite(fh, ",")
                first_m = 0
                fwrite(fh, __rsx_pb_jstr("e(" + nm + ")") + ":" + __rsx_pb_jmatrix("e(" + nm + ")"))
            }
        }
    }
    if (stat_s != "" & stat_s != "-") {
        stats = tokens(stat_s)
        for (i = 1; i <= cols(stats); i++) {
            nm = stats[i]
            if (anyof(emats, nm)) {
                if (!first_m) fwrite(fh, ",")
                first_m = 0
                fwrite(fh, __rsx_pb_jstr("__rsx_m" + sprintf("%g", i)) + ":" + __rsx_pb_jmatrix("e(" + nm + ")"))
            }
        }
    }
    fwrite(fh, "}," + q + "sample_bits" + q + ":")
    if (es_var != "") {
        has_est = anyof(emats, "b") | (st_global("e(cmd)") != "")
        if (has_est) {
            fwrite(fh, q)
            nobs = st_nobs()
            if (nobs > 0) {
                samp = st_data(., es_var)
                chunk = ""
                for (i = 1; i <= nobs; i++) {
                    chunk = chunk + (samp[i] == 1 ? "1" : "0")
                    if (strlen(chunk) >= 1024) {
                        fwrite(fh, chunk)
                        chunk = ""
                    }
                }
                if (strlen(chunk) > 0) fwrite(fh, chunk)
            }
            fwrite(fh, q)
        }
        else {
            fwrite(fh, "null")
        }
    }
    else {
        fwrite(fh, "null")
    }
    fwrite(fh, "}" + char(10))
    fclose(fh)
}
__rsx_pb_write()
end
if "`__rsx_want_sample'" == "1" {
    quietly drop `__rsx_es'
}
"#
}

/// Non-aborting batched hook statements for `spec` assigned 1-based `slot`.
fn batched_hook_statements(slot: usize, spec: &EstimateProbeSpec) -> Vec<String> {
    let hit_global = format!("RSXPB_H_{slot}");
    let dv_global = format!("RSXPB_DV_{slot}");
    let want_sample = usize::from(spec.posts_estimation_results());
    let extra_arg = {
        let names: Vec<&str> = spec
            .extra_e_matrices
            .iter()
            .filter_map(|m| m.strip_prefix("e(")?.strip_suffix(')'))
            .collect();
        if names.is_empty() {
            "-".to_string()
        } else {
            names.join(" ")
        }
    };
    let stat_arg = {
        let names: Vec<String> = spec.stat_matrices().into_iter().map(|(_, t)| t).collect();
        if names.is_empty() {
            "-".to_string()
        } else {
            names.join(" ")
        }
    };
    let mut out = vec![format!(
        "if `\"${{{hit_global}}}\"' == \"\" global {hit_global} 0"
    )];
    if let Some(dv) = &spec.depvar_filter {
        out.push(format!("if lower(`\"${{{dv_global}}}\"') == \"{dv}\" {{"));
    }
    out.push(format!("global {hit_global} = ${{{hit_global}}} + 1"));
    out.push(format!("if ${{{hit_global}}} == {} {{", spec.ordinal));
    out.push("local __rsx_pb_rc = _rc".to_string());
    out.push("_return hold __rsx_pb_r".to_string());
    out.push("_return restore __rsx_pb_r, hold".to_string());
    out.push(format!(
        "quietly do \"${{RUSTATA_STAGE_ROOT}}/{BATCHED_PROBE_DUMPER_DO}\" {slot} {} {want_sample} \"{extra_arg}\" \"{stat_arg}\"",
        spec.ordinal
    ));
    out.push("_return restore __rsx_pb_r".to_string());
    out.push("capture error `__rsx_pb_rc'".to_string());
    out.push("}".to_string());
    if spec.depvar_filter.is_some() {
        out.push("}".to_string());
    }
    out
}

/// Instrument one source file for multiple batched probes targeting it in a single pass.
pub fn instrument_source_batched(
    source: &[u8],
    indexed_specs: &[(usize, &EstimateProbeSpec)],
) -> Result<Vec<u8>, DifferentialError> {
    let lines = split_lines(source);
    let states = line_states(&lines);
    let eol_of = |idx: usize| -> &[u8] {
        match lines[idx].terminator {
            [] => b"\n",
            other => other,
        }
    };
    // Collect insertions keyed by 0-based line index; within each line index preserve slot order.
    let mut by_line: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for &(slot, spec) in indexed_specs {
        if !is_batchable_probe(spec) {
            return Err(probe_err(format!(
                "estimate {}: not eligible for single-pass batched probing",
                spec.name
            )));
        }
        let label = format!("estimate {}", spec.name);
        if spec.end_line > lines.len() || spec.start_line == 0 {
            return Err(probe_err(format!(
                "{label}: line range {}-{} is beyond {} ({} lines)",
                spec.start_line,
                spec.end_line,
                spec.source_relative_staging_path,
                lines.len()
            )));
        }
        let start_end = statement_end(&lines, &states, spec.start_line - 1, &label)?;
        let hook_end = statement_end(&lines, &states, spec.end_line - 1, &label)?;
        if hook_end < start_end {
            return Err(probe_err(format!(
                "{label}: the statement range ends before the estimation statement"
            )));
        }
        if spec.depvar_filter.is_some() {
            let mut identity_macro = spec.identity_macro.clone();
            if identity_macro.is_none()
                && spec
                    .source_relative_staging_path
                    .to_ascii_lowercase()
                    .ends_with(".ado")
            {
                let statement = statement_text(&lines, spec.start_line - 1, start_end);
                identity_macro = Some(loop_identity(&statement, &spec.command, &label)?);
            }
            let dv_source = identity_macro
                .as_ref()
                .map_or_else(|| "`e(depvar)'".to_string(), |m| format!("`{m}'"));
            by_line
                .entry(start_end)
                .or_default()
                .push(format!("global RSXPB_DV_{slot} `\"{dv_source}\"'"));
        }
        by_line
            .entry(hook_end)
            .or_default()
            .extend(batched_hook_statements(slot, spec));
    }

    let mut out = Vec::with_capacity(source.len() + indexed_specs.len() * 1024);
    for (idx, line) in lines.iter().enumerate() {
        out.extend_from_slice(line.body);
        out.extend_from_slice(line.terminator);
        if let Some(statements) = by_line.get(&idx) {
            if line.terminator.is_empty() {
                out.extend_from_slice(eol_of(idx));
            }
            let delimiter = states[idx].0;
            out.extend_from_slice(&render_statements(statements, delimiter, eol_of(idx)));
        }
    }
    Ok(out)
}

/// Ensure the harness defines `global RUSTATA_STAGE_ROOT "`c(pwd)'"` as its first logical line
/// (matching `clean_room.rs` static path resolution).
fn batched_probe_harness_script(harness_do_script: &str) -> String {
    let stage_line = format!("global {} \"`c(pwd)'\"", crate::bundles::STAGE_ROOT_GLOBAL);
    let first_code = harness_do_script
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('*') && !l.starts_with("//"));
    if first_code == Some(stage_line.as_str()) {
        harness_do_script.to_string()
    } else {
        format!("{stage_line}\n{harness_do_script}")
    }
}

/// Build one single-pass [`DiffCase`] capturing all `specs` (each must satisfy
/// [`is_batchable_probe`]) into per-slot JSON snapshots captured via `capture_output_files`.
pub fn build_batched_probe_case(
    staged: &StagedWorkflow,
    specs: &[EstimateProbeSpec],
) -> Result<DiffCase, DifferentialError> {
    if specs.is_empty() {
        return Err(probe_err("batched probe requires at least one spec"));
    }
    let mut case = crate::driver::VerifiedInputSnapshot::materialize(&staged.case)?.into_case();
    let mut by_file: BTreeMap<&str, Vec<(usize, &EstimateProbeSpec)>> = BTreeMap::new();
    for (idx, spec) in specs.iter().enumerate() {
        if !is_batchable_probe(spec) {
            return Err(probe_err(format!(
                "estimate {}: not eligible for single-pass batched probing",
                spec.name
            )));
        }
        by_file
            .entry(spec.source_relative_staging_path.as_str())
            .or_default()
            .push((idx + 1, spec));
    }
    for (path, file_specs) in by_file {
        let bytes: Vec<u8> = case.input_files.get(path).cloned().ok_or_else(|| {
            probe_err(format!(
                "batched probe: {path} is not an inline or verified staged input"
            ))
        })?;
        let instrumented = instrument_source_batched(&bytes, &file_specs)?;
        if let Some(pin) = case.pinned_sources.get(path).cloned() {
            let actual = crate::clean_room::sha256_hex(&bytes);
            if actual != pin.sha256 {
                return Err(probe_err(format!(
                    "batched probe: pinned source {path} hashes to {actual}, not its pin {}",
                    pin.sha256
                )));
            }
            case.pinned_sources.insert(
                path.to_string(),
                crate::schema::PinnedSource {
                    sha256: crate::clean_room::sha256_hex(&instrumented),
                    provenance: format!(
                        "{} (batched estimate-probe hook instrumentation of the pinned sha256 {})",
                        pin.provenance, pin.sha256
                    ),
                    community_ado: pin.community_ado,
                },
            );
            case.host_input_files.remove(path);
        }
        case.input_files.insert(path.to_string(), instrumented);
    }
    case.input_files.insert(
        BATCHED_PROBE_DUMPER_DO.to_string(),
        batched_probe_dumper_script().as_bytes().to_vec(),
    );
    case.do_script = batched_probe_harness_script(&staged.harness_do_script);
    case.case_id = format!("{}.probe_batch", case.case_id);
    case.expected_rc = 0;
    case.observation_sentinel_rc = None;
    case.checkpoint_expected_rcs.clear();
    case.required_scalars.clear();
    case.optional_scalars.clear();
    case.absent_scalars.clear();
    case.required_matrices.clear();
    case.optional_matrices.clear();
    case.absent_matrices.clear();
    case.require_sample = false;
    case.compare_dataset = false;
    case.row_order_invariant_dataset = false;
    case.output_decoders.clear();
    case.output_tolerances.clear();
    case.row_order_invariant_outputs.clear();
    case.capture_output_files = (1..=specs.len()).map(batched_probe_output_file).collect();
    case.validate().map_err(probe_err)?;
    crate::clean_room::validate_case(&case)?;
    Ok(case)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBatchedProbeSnapshot {
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    probe_sentinel_rc: Option<i32>,
    #[serde(default)]
    hit: Option<usize>,
    #[serde(default)]
    scalars: BTreeMap<String, ScalarValue>,
    #[serde(default)]
    matrices: BTreeMap<String, StripedMatrix>,
    #[serde(default)]
    sample_bits: Option<String>,
}

/// Parse one per-slot JSON snapshot written by [`BATCHED_PROBE_DUMPER_DO`] into a
/// [`CapturedObservation`] matching the exact schema of a single-hit probe. Fails closed on
/// double-fire errors, missing/mismatched sentinel or hit ordinal, corrupt JSON, or malformed
/// `sample_bits`.
pub fn parse_batched_probe_snapshot(
    bytes: &[u8],
    spec: &EstimateProbeSpec,
) -> Result<CapturedObservation, String> {
    if bytes.is_empty() {
        return Err("empty batched probe snapshot".to_string());
    }
    let raw: RawBatchedProbeSnapshot = serde_json::from_slice(bytes)
        .map_err(|err| format!("corrupt batched probe snapshot JSON: {err}"))?;
    if let Some(err) = raw.error {
        return Err(format!("batched probe hook failed closed: {err}"));
    }
    match raw.probe_sentinel_rc {
        Some(rc) if rc == PROBE_SENTINEL_RC => {}
        other => {
            return Err(format!(
                "batched probe sentinel_rc is {other:?}, expected {PROBE_SENTINEL_RC}"
            ));
        }
    }
    match raw.hit {
        Some(hit) if hit == spec.ordinal => {}
        other => {
            return Err(format!(
                "batched probe recorded hit {other:?}, expected {}",
                spec.ordinal
            ));
        }
    }
    let sample = match raw.sample_bits {
        None => None,
        Some(bits) => {
            let mut vec = Vec::with_capacity(bits.len());
            for b in bits.bytes() {
                match b {
                    b'0' => vec.push(false),
                    b'1' => vec.push(true),
                    other => {
                        return Err(format!(
                            "malformed sample_bits byte 0x{other:02x} in batched probe snapshot"
                        ));
                    }
                }
            }
            Some(vec)
        }
    };
    Ok(CapturedObservation {
        observed_rc: PROBE_SENTINEL_RC,
        scalars: raw.scalars,
        matrices: raw.matrices,
        sample,
        dataset: None,
        stdout: String::new(),
        output_files: BTreeMap::new(),
        completed: true,
    })
}

/// Evaluate every probe in a single-pass batched capture, running the exact same
/// [`evaluate_probe`] declared-shape + `compare_runs` parity checks on every slot.
#[must_use]
pub fn evaluate_batched_probes(
    staged: &StagedWorkflow,
    specs: &[EstimateProbeSpec],
    reference: &CapturedRun,
    candidate: &CapturedRun,
) -> Vec<ProbeOutcome> {
    let mut outcomes = Vec::with_capacity(specs.len());
    fn run_ok<'a>(run: &'a CapturedRun, label: &str) -> Result<&'a CapturedObservation, String> {
        if !run.eof_completed || run.eof_rc != 0 {
            return Err(format!(
                "{label}: batched probe run did not complete cleanly (eof_completed={}, eof_rc={})",
                run.eof_completed, run.eof_rc
            ));
        }
        let Some(obs) = run.checkpoints.first().filter(|o| o.completed) else {
            return Err(format!(
                "{label}: batched probe observation point was not reached"
            ));
        };
        if obs.observed_rc != 0 {
            return Err(format!(
                "{label}: batched probe run ended with _rc {}",
                obs.observed_rc
            ));
        }
        Ok(obs)
    }
    let (ref_obs, cand_obs) = match (run_ok(reference, "stata-se"), run_ok(candidate, "rustata")) {
        (Ok(r), Ok(c)) => (r, c),
        (r, c) => {
            let msg = [r.err(), c.err()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("; ");
            return specs
                .iter()
                .map(|_| ProbeOutcome {
                    detail: String::new(),
                    failures: vec![msg.clone()],
                })
                .collect();
        }
    };

    for (idx, spec) in specs.iter().enumerate() {
        let file = batched_probe_output_file(idx + 1);
        let parse_engine = |obs: &CapturedObservation, label: &str| {
            let Some(bytes) = obs.output_files.get(&file) else {
                return Err(format!(
                    "{label}: the probe hook did not fire at hit {} ({file} was not written)",
                    spec.ordinal
                ));
            };
            parse_batched_probe_snapshot(bytes, spec).map_err(|err| format!("{label}: {err}"))
        };
        match (
            parse_engine(ref_obs, "stata-se"),
            parse_engine(cand_obs, "rustata"),
        ) {
            (Ok(r_slot), Ok(c_slot)) => {
                let mut exp_case = staged.case.clone();
                let suffix: String = spec
                    .name
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || c == '_' {
                            c
                        } else {
                            '_'
                        }
                    })
                    .collect();
                exp_case.case_id = format!("{}.probe.{suffix}", exp_case.case_id);
                apply_single_probe_expectations(&mut exp_case, spec);
                outcomes.push(evaluate_probe(
                    spec,
                    &exp_case,
                    &CapturedRun::from_single(r_slot),
                    &CapturedRun::from_single(c_slot),
                ));
            }
            (r, c) => {
                let failures: Vec<String> = [r.err(), c.err()].into_iter().flatten().collect();
                outcomes.push(ProbeOutcome {
                    detail: String::new(),
                    failures,
                });
            }
        }
    }
    outcomes
}

/// Build the probe case for `spec` from a staged locked workflow.
pub fn build_probe_case(
    staged: &StagedWorkflow,
    spec: &EstimateProbeSpec,
) -> Result<DiffCase, DifferentialError> {
    let path = &spec.source_relative_staging_path;
    let mut case = crate::driver::VerifiedInputSnapshot::materialize(&staged.case)?.into_case();
    let bytes: Vec<u8> = case.input_files.get(path).cloned().ok_or_else(|| {
        probe_err(format!(
            "estimate {}: {path} is not an inline or verified staged input",
            spec.name
        ))
    })?;
    let instrumented = instrument_source(&bytes, spec)?;
    if let Some(pin) = case.pinned_sources.get(path).cloned() {
        // A pinned executable source (a community `.ado`) is probed through an instrumented
        // copy re-pinned to its new bytes for this probe case only; the parity run executes
        // the unmodified pinned bytes (and the execution trace proves it).
        let actual = crate::clean_room::sha256_hex(&bytes);
        if actual != pin.sha256 {
            return Err(probe_err(format!(
                "estimate {}: pinned source {path} hashes to {actual}, not its pin {}",
                spec.name, pin.sha256
            )));
        }
        case.pinned_sources.insert(
            path.clone(),
            crate::schema::PinnedSource {
                sha256: crate::clean_room::sha256_hex(&instrumented),
                provenance: format!(
                    "{} (estimate-probe hook instrumentation of the pinned sha256 {})",
                    pin.provenance, pin.sha256
                ),
                community_ado: pin.community_ado,
            },
        );
        case.host_input_files.remove(path);
    }
    case.input_files.insert(path.clone(), instrumented);
    case.do_script = probe_harness_script(&staged.harness_do_script)?;
    let suffix: String = spec
        .name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    case.case_id = format!("{}.probe.{suffix}", case.case_id);
    if spec.row_order_invariant && (spec.all_hits.is_some() || !spec.compares_dataset()) {
        return Err(probe_err(format!(
            "estimate {}: only a single-hit dataset checkpoint can be row-order-invariant",
            spec.name
        )));
    }
    apply_single_probe_expectations(&mut case, spec);
    case.validate().map_err(probe_err)?;
    crate::clean_room::validate_case(&case)?;
    Ok(case)
}

/// Result of one declared-estimate probe.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeOutcome {
    /// What was verified (shape of `e(b)`, sample size, scalar counts, ...).
    pub detail: String,
    /// Every problem found (empty when the probe passed).
    pub failures: Vec<String>,
}

impl ProbeOutcome {
    #[must_use]
    pub fn passed(&self) -> bool {
        self.failures.is_empty()
    }
}

fn scalar_text(obs: &CapturedObservation, key: &str) -> Option<String> {
    match obs.scalars.get(key)? {
        ScalarValue::String(s) => Some(s.clone()),
        _ => None,
    }
}

fn scalar_count(obs: &CapturedObservation, key: &str) -> Option<usize> {
    match obs.scalars.get(key)? {
        ScalarValue::Float(v) if *v >= 0.0 && v.fract() == 0.0 => Some(*v as usize),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Exact stripe matching
// ---------------------------------------------------------------------------------------------

/// One `#` component of a coefficient stripe term (`2.x`, `0b.x`, `1o.x`, `c.x`, `L.x`, `x`).
#[derive(Debug, Clone, PartialEq, Eq)]
struct StripeComponent {
    /// Factor level (`2` of `2.x`).
    level: Option<String>,
    /// Base level (`b`; `bn` — "no base" — is a plain level).
    base: bool,
    /// Omitted (`o`).
    omitted: bool,
    /// Continuous (`c.`).
    continuous: bool,
    /// Variable (with any time-series operator, e.g. `L.x`).
    var: String,
}

impl StripeComponent {
    fn parse(text: &str) -> Self {
        if let Some((prefix, rest)) = text.split_once('.')
            && !rest.is_empty()
        {
            let digits: String = prefix.chars().take_while(char::is_ascii_digit).collect();
            let flags = &prefix[digits.len()..];
            let factor = !digits.is_empty() && flags.chars().all(|c| matches!(c, 'b' | 'n' | 'o'));
            let annotated = digits.is_empty()
                && !flags.is_empty()
                && flags.chars().all(|c| matches!(c, 'c' | 'o'));
            if factor || annotated {
                return Self {
                    level: (!digits.is_empty()).then_some(digits),
                    base: flags.contains('b') && !flags.contains('n'),
                    omitted: flags.contains('o'),
                    continuous: flags.contains('c'),
                    var: rest.to_string(),
                };
            }
        }
        Self {
            level: None,
            base: false,
            omitted: false,
            continuous: false,
            var: text.to_string(),
        }
    }

    /// A bare variable (no level, no annotation).
    fn is_bare(&self) -> bool {
        self.level.is_none() && !self.base && !self.omitted && !self.continuous
    }

    /// An ESTIMATED column component: neither a base level (`0b.x`, `b.x`) nor omitted (`1o.x`,
    /// `o.x`). A no-base level (`1bn.x`) is estimated. A wildcard declaration (`x levels`, a bare
    /// interaction component) only ever claims estimated components: Stata keeps base and
    /// omitted columns in `e(b)` as structural zeros, so they never certify an estimated effect.
    fn is_estimated(&self) -> bool {
        !self.base && !self.omitted
    }

    /// A bare, unprefixed PLAIN variable: no level, no annotation and no time-series operator
    /// (`x`, never `2.x`, `c.x`, `L.x` or `o.x`).
    fn is_plain_variable(&self) -> bool {
        self.is_bare() && is_plain_name(&self.var)
    }

    /// The collinearity-omitted column `o.<var>` of a plain variable (no level, no base, no
    /// `c.`, no time-series operator).
    fn is_omitted_plain_variable(&self) -> bool {
        self.omitted
            && self.level.is_none()
            && !self.base
            && !self.continuous
            && is_plain_name(&self.var)
    }
}

/// A declared stripe term and the `e(b)` columns it may claim.
#[derive(Debug, Clone, PartialEq, Eq)]
enum DeclaredTerm {
    /// `X levels`: one single-component ESTIMATED factor-level column of `X` (any level that is
    /// neither the base `0b.x` nor omitted `1o.x`; `1bn.x` qualifies).
    Levels { var: String },
    /// An exact term (`2.x`, `x`, `eq:x`); in an interaction a bare component (`a#b`) stands
    /// for any ESTIMATED level / annotation of that variable (never a base `0b.` or omitted
    /// `1o.` component).
    Term {
        eq: Option<String>,
        components: Vec<StripeComponent>,
    },
}

impl DeclaredTerm {
    fn parse(term: &str) -> Result<Self, String> {
        let term = term.trim();
        if term.contains(char::is_whitespace) {
            return match term.split_whitespace().collect::<Vec<_>>().as_slice() {
                [var, "levels"] if is_plain_name(var) => Ok(Self::Levels {
                    var: (*var).to_string(),
                }),
                _ => Err(format!(
                    "declared stripe term {term:?} is neither a stripe term nor `<var> levels`"
                )),
            };
        }
        let (eq, name) = match term.split_once(':') {
            Some((eq, name)) => (Some(eq.to_string()), name),
            None => (None, term),
        };
        if name.is_empty() || name.split('#').any(str::is_empty) {
            return Err(format!("declared stripe term {term:?} is malformed"));
        }
        Ok(Self::Term {
            eq,
            components: name.split('#').map(StripeComponent::parse).collect(),
        })
    }

    /// The `e(b)` column `column` satisfies this declared term.
    ///
    /// A declared bare PLAIN variable (`x`: no level, no annotation, no time-series operator)
    /// is also satisfied by its collinearity-omitted column `o.x`: `regress` keeps a collinear
    /// plain regressor in `e(b)` as `o.x` (a zero coefficient), and the declared stripe names
    /// that column. Nothing else is relaxed: a base level (`0b.x`, `b.x`) never satisfies a
    /// declared term, an omitted FACTOR level (`2o.x`, `o.2.x`) never satisfies a declared level
    /// or variable, and a declared `2.x` / `c.x` / `L.x` still needs its exact column. The
    /// wildcards claim estimated components only ([`StripeComponent::is_estimated`]): `x levels`
    /// never matches `0b.x` / `1o.x`, and a bare interaction component (`a#b`) never matches a
    /// base or omitted component, so `reg y i.a##i.b` with a constant `b` (`1o.b`,
    /// `0b.a#1o.b`, `1.a#1o.b`) certifies neither `b levels` nor `a#b`. Parity
    /// (`compare_runs`) separately requires both engines' `e(b)` stripes to be identical, so a
    /// candidate can only report `o.x` where the reference does too.
    fn matches(&self, column: &(String, String)) -> bool {
        let (col_eq, col_name) = column;
        let col: Vec<StripeComponent> = col_name.split('#').map(StripeComponent::parse).collect();
        match self {
            Self::Levels { var } => {
                col.len() == 1
                    && col[0].level.is_some()
                    && col[0].is_estimated()
                    && col[0].var == *var
            }
            Self::Term { eq, components } => {
                if eq.as_ref().is_some_and(|eq| eq != col_eq) || components.len() != col.len() {
                    return false;
                }
                if let ([declared], [column]) = (components.as_slice(), col.as_slice())
                    && declared.is_plain_variable()
                    && column.is_omitted_plain_variable()
                {
                    return declared.var == column.var;
                }
                let interaction = components.len() > 1;
                components.iter().zip(&col).all(|(d, c)| {
                    if interaction && d.is_bare() {
                        d.var == c.var && c.is_estimated()
                    } else {
                        d == c
                    }
                })
            }
        }
    }
}

/// Assign every declared term its own `e(b)` column (maximum bipartite matching: a column never
/// satisfies two declared terms). Returns the declared terms left without a column.
fn unmatched_declared_terms(
    declared: &[&str],
    columns: &[(String, String)],
) -> Result<Vec<String>, String> {
    let parsed: Vec<DeclaredTerm> = declared
        .iter()
        .map(|t| DeclaredTerm::parse(t))
        .collect::<Result<_, _>>()?;
    let candidates: Vec<Vec<usize>> = parsed
        .iter()
        .map(|term| {
            (0..columns.len())
                .filter(|&c| term.matches(&columns[c]))
                .collect()
        })
        .collect();
    let mut owner: Vec<Option<usize>> = vec![None; columns.len()];
    fn augment(
        term: usize,
        candidates: &[Vec<usize>],
        owner: &mut [Option<usize>],
        seen: &mut [bool],
    ) -> bool {
        for &c in &candidates[term] {
            if seen[c] {
                continue;
            }
            seen[c] = true;
            if owner[c].is_none_or(|other| augment(other, candidates, owner, seen)) {
                owner[c] = Some(term);
                return true;
            }
        }
        false
    }
    let mut unmatched = Vec::new();
    for (term, text) in declared.iter().enumerate() {
        let mut seen = vec![false; columns.len()];
        if !augment(term, &candidates, &mut owner, &mut seen) {
            unmatched.push((*text).to_string());
        }
    }
    Ok(unmatched)
}

fn stripe_label(stripes: &[(String, String)]) -> String {
    stripes
        .iter()
        .map(|(eq, t)| {
            if eq.is_empty() {
                t.clone()
            } else {
                format!("{eq}:{t}")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

// ---------------------------------------------------------------------------------------------
// Declared-shape checks (each engine, fail closed)
// ---------------------------------------------------------------------------------------------

/// The `r()` / `e()` scalar inventory: names list, count and the values matrix agree.
fn check_inventory(
    obs: &CapturedObservation,
    label: &str,
    (names_key, count_key, values_key, class): (&str, &str, &str, &str),
    failures: &mut Vec<String>,
) -> Option<(Vec<String>, usize)> {
    let (Some(names), Some(count)) = (scalar_text(obs, names_key), scalar_count(obs, count_key))
    else {
        failures.push(format!("{label}: {class} scalar state was not captured"));
        return None;
    };
    let listed: Vec<String> = names.split_whitespace().map(str::to_string).collect();
    if listed.len() != count {
        failures.push(format!(
            "{label}: {class} names list {} scalars but the count is {count}",
            listed.len()
        ));
    }
    match obs.matrices.get(values_key) {
        Some(values) => {
            let columns: Vec<&str> = values.col_stripes.iter().map(|(_, n)| n.as_str()).collect();
            if values.rows != 1 || columns != listed {
                failures.push(format!(
                    "{label}: {class} values matrix is {}x{} over {columns:?}, not 1x{count} over {listed:?}",
                    values.rows, values.cols
                ));
            }
        }
        None if count == 0 => {}
        None => failures.push(format!(
            "{label}: the values of {count} {class} scalars were not captured"
        )),
    }
    Some((listed, count))
}

const R_INVENTORY: (&str, &str, &str, &str) = (
    PROBE_R_NAMES_KEY,
    PROBE_R_COUNT_KEY,
    PROBE_R_VALUES_MATRIX,
    "r()",
);
const E_INVENTORY: (&str, &str, &str, &str) = (
    PROBE_E_NAMES_KEY,
    PROBE_E_COUNT_KEY,
    PROBE_E_VALUES_MATRIX,
    "e()",
);

/// `e(b)` holds every declared term (exact levels, one column each) and `e(V)` is conformable.
fn check_coefficients(
    spec: &EstimateProbeSpec,
    label: &str,
    obs: &CapturedObservation,
    failures: &mut Vec<String>,
    detail: &mut Vec<String>,
) {
    let Some(b) = obs.matrices.get("e(b)") else {
        failures.push(format!("{label}: declared e(b) was not captured"));
        return;
    };
    if b.rows != 1 || b.cols == 0 || b.validate_shape().is_err() {
        failures.push(format!(
            "{label}: e(b) is {}x{}, not a non-empty row vector",
            b.rows, b.cols
        ));
        return;
    }
    match unmatched_declared_terms(&spec.matrix_terms(), &b.col_stripes) {
        Ok(unmatched) => {
            for term in unmatched {
                failures.push(format!(
                    "{label}: declared stripe term {term:?} has no e(b) column of its own ([{}])",
                    stripe_label(&b.col_stripes)
                ));
            }
        }
        Err(err) => failures.push(format!("{label}: {err}")),
    }
    detail.push(format!(
        "e(b) {}x{} [{}]",
        b.rows,
        b.cols,
        stripe_label(&b.col_stripes)
    ));
    match obs.matrices.get("e(V)") {
        Some(v) => {
            if v.rows != b.cols
                || v.cols != b.cols
                || v.validate_shape().is_err()
                || v.row_stripes != b.col_stripes
                || v.col_stripes != b.col_stripes
            {
                failures.push(format!(
                    "{label}: e(V) is {}x{} over [{}] x [{}], not conformable with e(b) 1x{} [{}]",
                    v.rows,
                    v.cols,
                    stripe_label(&v.row_stripes),
                    stripe_label(&v.col_stripes),
                    b.cols,
                    stripe_label(&b.col_stripes)
                ));
            } else {
                detail.push(format!("e(V) {}x{}", v.rows, v.cols));
            }
        }
        None => failures.push(format!(
            "{label}: e(V) was not captured (an estimation result requires a conformable e(V))"
        )),
    }
}

/// Every declared `e(<term>)` result matrix of an `estpost tabstat` was captured (and for
/// `columns(statistics)`, every declared variable appears in the posted statistic matrix stripes).
fn check_stat_matrices(
    spec: &EstimateProbeSpec,
    label: &str,
    obs: &CapturedObservation,
    failures: &mut Vec<String>,
    detail: &mut Vec<String>,
) {
    let stat = spec.stat_matrices();
    let declared_vars = spec.matrix_terms();
    let by_stats = spec.stat_matrices_by_statistics();
    let mut captured = Vec::new();
    for (copy, term) in &stat {
        match obs.matrices.get(copy) {
            Some(m) if m.rows > 0 && m.cols > 0 && m.validate_shape().is_ok() => {
                if by_stats {
                    let col_names: std::collections::BTreeSet<&str> =
                        m.col_stripes.iter().map(|(_, n)| n.as_str()).collect();
                    let missing: Vec<&str> = declared_vars
                        .iter()
                        .copied()
                        .filter(|v| !col_names.contains(v))
                        .collect();
                    if !missing.is_empty() {
                        failures.push(format!(
                            "{label}: e({term}) colstripe is missing declared terms {missing:?}"
                        ));
                    }
                }
                captured.push(format!("e({term}) {}x{}", m.rows, m.cols));
            }
            _ => failures.push(format!(
                "{label}: declared e({term}) result matrix was not captured"
            )),
        }
    }
    let expected = spec.expected_stat_matrix_names();
    if stat.is_empty() || stat.len() != expected.len() {
        failures.push(format!(
            "{label}: estpost tabstat expects {} result matrices but {} are probed",
            expected.len(),
            stat.len()
        ));
    }
    detail.push(captured.join(", "));
}

/// `r(C)` is the square correlation matrix over exactly the declared terms (rows and columns).
fn check_correlation(
    spec: &EstimateProbeSpec,
    label: &str,
    obs: &CapturedObservation,
    failures: &mut Vec<String>,
    detail: &mut Vec<String>,
) {
    let Some(c) = obs.matrices.get("r(C)") else {
        failures.push(format!("{label}: declared r(C) was not captured"));
        return;
    };
    let declared = spec.matrix_terms();
    let names = |stripes: &[(String, String)]| -> Vec<String> {
        stripes.iter().map(|(_, n)| n.clone()).collect()
    };
    if c.validate_shape().is_err()
        || c.rows != declared.len()
        || c.cols != declared.len()
        || names(&c.row_stripes) != declared
        || names(&c.col_stripes) != declared
    {
        failures.push(format!(
            "{label}: r(C) is {}x{} over [{}] x [{}], not the declared {}x{} over {declared:?}",
            c.rows,
            c.cols,
            stripe_label(&c.row_stripes),
            stripe_label(&c.col_stripes),
            declared.len(),
            declared.len()
        ));
        return;
    }
    detail.push(format!(
        "r(C) {}x{} [{}]",
        c.rows,
        c.cols,
        declared.join(" ")
    ));
}

/// Check one engine's single-hit probe observation against the declared estimate.
fn check_declared_shape(
    spec: &EstimateProbeSpec,
    label: &str,
    obs: &CapturedObservation,
    failures: &mut Vec<String>,
) -> String {
    let mut detail = Vec::new();
    if obs.observed_rc != PROBE_SENTINEL_RC {
        failures.push(format!(
            "{label}: the probe hook did not fire at hit {} (run ended with _rc {})",
            spec.ordinal, obs.observed_rc
        ));
        return String::new();
    }
    match spec.family {
        ResultFamily::Coefficients => {
            check_coefficients(spec, label, obs, failures, &mut detail);
        }
        ResultFamily::StatMatrices => {
            check_stat_matrices(spec, label, obs, failures, &mut detail);
        }
        ResultFamily::Correlation => {
            check_correlation(spec, label, obs, failures, &mut detail);
        }
        ResultFamily::Returned | ResultFamily::Dataset => {}
    }
    let r = check_inventory(obs, label, R_INVENTORY, failures);
    let e = check_inventory(obs, label, E_INVENTORY, failures);
    if let Some((names, count)) = &r {
        for result in spec.r_results() {
            if !names.iter().any(|n| n == result) {
                failures.push(format!(
                    "{label}: declared r({result}) is not among the captured r() scalars"
                ));
            }
        }
        detail.push(format!("{count} r() scalars"));
    }
    if let Some((_, count)) = &e {
        if spec.posts_estimation_results() && *count == 0 {
            failures.push(format!(
                "{label}: the e() scalar inventory is empty (an estimation result posts e() scalars)"
            ));
        }
        detail.push(format!("{count} e() scalars"));
    }
    if spec.posts_estimation_results() {
        match &obs.sample {
            Some(sample) if !sample.is_empty() => {
                let used = sample.iter().filter(|s| **s).count();
                if spec.family == ResultFamily::Coefficients && used == 0 {
                    failures.push(format!(
                        "{label}: e(sample) marks no observation for an estimation result"
                    ));
                }
                detail.push(format!("e(sample) {used}/{} obs", sample.len()));
            }
            Some(_) => failures.push(format!("{label}: e(sample) is empty")),
            None => failures.push(format!(
                "{label}: e(sample) was not captured (an estimation result requires e(sample) parity)"
            )),
        }
    }
    if spec.compares_dataset() {
        match &obs.dataset {
            Some(ds) => {
                for term in &spec.stripe {
                    if !ds.variables.iter().any(|v| v.name == *term) {
                        failures.push(format!(
                            "{label}: declared variable {term} is not in the captured dataset"
                        ));
                    }
                }
                detail.push(format!(
                    "dataset {} obs x {} vars",
                    ds.n_obs,
                    ds.variables.len()
                ));
            }
            None => failures.push(format!("{label}: dataset checkpoint was not captured")),
        }
    }
    detail.join(", ")
}

fn finite_integer(cell: NumericCell) -> Option<usize> {
    match cell {
        NumericCell::Finite(v) if v >= 1.0 && v.fract() == 0.0 && v < 1e9 => Some(v as usize),
        _ => None,
    }
}

/// Check one engine's all-hit loop probe observation: every hit recorded, each consecutive
/// group of `|range|` hits covering the declared range exactly once.
fn check_all_hits(
    spec: &EstimateProbeSpec,
    range: &HitRange,
    label: &str,
    obs: &CapturedObservation,
    failures: &mut Vec<String>,
) -> String {
    if obs.observed_rc != 0 {
        failures.push(format!(
            "{label}: the all-hit loop probe run ended with _rc {}",
            obs.observed_rc
        ));
        return String::new();
    }
    let Some(hits) = scalar_count(obs, PROBE_HITS_KEY).filter(|h| *h >= 1) else {
        failures.push(format!(
            "{label}: the loop statement was never reached (no hit recorded)"
        ));
        return String::new();
    };
    let (Some(names), Some(count)) = (
        scalar_text(obs, PROBE_R_NAMES_KEY),
        scalar_count(obs, PROBE_R_COUNT_KEY),
    ) else {
        failures.push(format!("{label}: the hit-1 r() inventory was not captured"));
        return String::new();
    };
    let inventory: Vec<&str> = names.split_whitespace().collect();
    if inventory.len() != count {
        failures.push(format!(
            "{label}: r() names list {} scalars but the count is {count}",
            inventory.len()
        ));
        return String::new();
    }
    for result in spec.r_results() {
        if !inventory.contains(&result) {
            failures.push(format!(
                "{label}: declared r({result}) is not among the hit-1 r() scalars {inventory:?}"
            ));
        }
    }
    let range_text = scalar_text(obs, PROBE_RANGE_KEY).unwrap_or_default();
    let measures: Vec<&str> = range_text.split_whitespace().collect();
    if measures.first() != Some(&range.first.as_str())
        || measures.last() != Some(&range.last.as_str())
    {
        failures.push(format!(
            "{label}: the declared range {}..{} expanded to {measures:?}",
            range.first, range.last
        ));
        return String::new();
    }
    let drift_text = scalar_text(obs, PROBE_DRIFT_KEY).unwrap_or_default();
    let Some(drift) = drift_text.strip_prefix(PROBE_DRIFT_PREFIX) else {
        failures.push(format!(
            "{label}: the r() inventory drift record was not captured"
        ));
        return String::new();
    };
    let drifted: Vec<&str> = drift.split(';').filter(|e| !e.is_empty()).collect();
    let blocks = hits.div_ceil(PROBE_HIT_BLOCK_ROWS);
    if blocks > PROBE_HIT_BLOCK_CAP {
        failures.push(format!(
            "{label}: {hits} hits exceed the probe capacity of {} hits",
            PROBE_HIT_BLOCK_CAP * PROBE_HIT_BLOCK_ROWS
        ));
        return String::new();
    }
    let mut columns: Vec<(String, String)> = vec![(String::new(), PROBE_POS_COLUMN.to_string())];
    columns.extend(inventory.iter().map(|n| (String::new(), (*n).to_string())));
    let mut block_matrices: Vec<&StripedMatrix> = Vec::with_capacity(blocks);
    for k in 1..=PROBE_HIT_BLOCK_CAP {
        let name = hit_block_name(k);
        match (k <= blocks, obs.matrices.get(&name)) {
            (true, Some(m)) => {
                if m.rows != PROBE_HIT_BLOCK_ROWS
                    || m.cols != columns.len()
                    || m.validate_shape().is_err()
                    || m.col_stripes != columns
                {
                    failures.push(format!(
                        "{label}: hit block {name} is {}x{} over [{}], not {PROBE_HIT_BLOCK_ROWS}x{} over [{}]",
                        m.rows,
                        m.cols,
                        stripe_label(&m.col_stripes),
                        columns.len(),
                        stripe_label(&columns)
                    ));
                    return String::new();
                }
                block_matrices.push(m);
            }
            (true, None) => {
                failures.push(format!(
                    "{label}: hit block {name} (hits {}..) was not captured",
                    (k - 1) * PROBE_HIT_BLOCK_ROWS + 1
                ));
                return String::new();
            }
            (false, Some(_)) => {
                failures.push(format!(
                    "{label}: hit block {name} exists beyond the {hits} recorded hits"
                ));
            }
            (false, None) => {}
        }
    }
    let width = columns.len();
    let mut positions = Vec::with_capacity(hits);
    for hit in 0..hits {
        let m = block_matrices[hit / PROBE_HIT_BLOCK_ROWS];
        let row = hit % PROBE_HIT_BLOCK_ROWS;
        match finite_integer(m.values[row * width]).filter(|p| *p <= measures.len()) {
            Some(p) => positions.push(p),
            None => {
                failures.push(format!(
                    "{label}: hit {} summarized a variable outside the declared range {}..{} (position {})",
                    hit + 1,
                    range.first,
                    range.last,
                    m.values[row * width]
                ));
                return String::new();
            }
        }
    }
    if let Some(last) = block_matrices.last() {
        let used = hits - (blocks - 1) * PROBE_HIT_BLOCK_ROWS;
        if last.values[used * width..]
            .iter()
            .any(|cell| !matches!(cell, NumericCell::Missing(_)))
        {
            failures.push(format!(
                "{label}: the last hit block holds values past hit {hits}"
            ));
        }
    }
    // A hit whose r() inventory differs from hit 1 may lack a declared result ONLY when it
    // summarized no observation (`r(N) == 0`, e.g. an empty group: the result is undefined and
    // its recorded cell is missing); both engines must agree on every drift (parity).
    let cell = |hit: usize, column: &str| -> Option<NumericCell> {
        let j = columns.iter().position(|(_, n)| n == column)?;
        let m = block_matrices.get((hit - 1) / PROBE_HIT_BLOCK_ROWS)?;
        m.values
            .get(((hit - 1) % PROBE_HIT_BLOCK_ROWS) * width + j)
            .copied()
    };
    let mut empty_hits = 0usize;
    for entry in &drifted {
        let parsed = entry
            .strip_prefix('h')
            .and_then(|e| e.split_once('='))
            .and_then(|(h, n)| h.parse::<usize>().ok().map(|h| (h, n)))
            .filter(|(h, _)| (2..=hits).contains(h));
        let Some((hit, names)) = parsed else {
            failures.push(format!(
                "{label}: malformed r() inventory drift entry {entry:?}"
            ));
            return String::new();
        };
        let missing: Vec<&str> = spec
            .r_results()
            .into_iter()
            .filter(|result| !names.split_whitespace().any(|n| n == *result))
            .collect();
        if missing.is_empty() {
            continue;
        }
        let empty = names.split_whitespace().any(|n| n == "N")
            && cell(hit, "N") == Some(NumericCell::Finite(0.0))
            && missing
                .iter()
                .all(|result| matches!(cell(hit, result), Some(NumericCell::Missing(_))));
        if empty {
            empty_hits += 1;
        } else {
            for result in missing {
                failures.push(format!(
                    "{label}: declared r({result}) is missing at hit {hit} ({names:?}), which summarized observations"
                ));
            }
        }
    }
    let per_iteration = measures.len();
    if hits % per_iteration != 0 {
        failures.push(format!(
            "{label}: {hits} hits are not whole iterations over the {per_iteration} declared measures"
        ));
        return String::new();
    }
    let iterations = hits / per_iteration;
    for (g, group) in positions.chunks(per_iteration).enumerate() {
        let mut sorted = group.to_vec();
        sorted.sort_unstable();
        if sorted.iter().enumerate().any(|(i, p)| *p != i + 1) {
            failures.push(format!(
                "{label}: loop iteration {} does not cover each of the {per_iteration} declared measures exactly once (positions {group:?})",
                g + 1
            ));
            return String::new();
        }
    }
    format!(
        "all {hits} hits verified ({iterations} loop iterations x {per_iteration} declared measures {}..{}; {count} r() scalars per hit [{}]; {} inventory drifts, {empty_hits} of them empty-sample hits with the declared result undefined)",
        range.first,
        range.last,
        inventory.join(" "),
        drifted.len()
    )
}

/// Evaluate a probe: both engines reached the observation point, each matches the declared
/// stripe / results / loop coverage, and the candidate matches the reference under
/// [`compare_runs`] (with every required observable enforced).
#[must_use]
pub fn evaluate_probe(
    spec: &EstimateProbeSpec,
    case: &DiffCase,
    reference: &CapturedRun,
    candidate: &CapturedRun,
) -> ProbeOutcome {
    let mut failures = Vec::new();
    let mut detail = String::new();
    match (reference.checkpoints.first(), candidate.checkpoints.first()) {
        (Some(r), Some(c)) if r.completed && c.completed => match &spec.all_hits {
            Some(range) => {
                detail = check_all_hits(spec, range, "stata-se", r, &mut failures);
                check_all_hits(spec, range, "rustata", c, &mut failures);
            }
            None => {
                detail = check_declared_shape(spec, "stata-se", r, &mut failures);
                check_declared_shape(spec, "rustata", c, &mut failures);
            }
        },
        _ => failures.push("probe observation point was not reached in both engines".to_string()),
    }
    if let Err(report) = compare_runs(case, reference, candidate) {
        failures.push(format!("parity: {report}"));
    }
    ProbeOutcome { detail, failures }
}

#[cfg(test)]
mod stripe_match_tests {
    use super::unmatched_declared_terms;

    fn columns(names: &[&str]) -> Vec<(String, String)> {
        names
            .iter()
            .map(|n| (String::new(), (*n).to_string()))
            .collect()
    }

    fn unmatched(declared: &[&str], cols: &[&str]) -> Vec<String> {
        unmatched_declared_terms(declared, &columns(cols)).expect("declared terms parse")
    }

    /// W3-1 (`e4guhx`): a collinear PLAIN regressor is kept in `e(b)` as `o.<var>` by both
    /// engines, and the declared bare variable claims that column.
    #[test]
    fn declared_plain_variable_matches_its_omitted_column() {
        let declared = ["male_imp_flag", "age_sq_imp_flag", "age_sq_imp", "_cons"];
        let cols = ["male_imp_flag", "o.age_sq_imp_flag", "age_sq_imp", "_cons"];
        assert!(unmatched(&declared, &cols).is_empty());
        // The omitted column is still ONE column: it never satisfies two declared terms.
        assert_eq!(
            unmatched(&["x", "x"], &["o.x"]),
            vec!["x".to_string()],
            "one o.x column cannot satisfy two declared x terms"
        );
        // ... and it only ever stands for its own variable.
        assert_eq!(unmatched(&["x"], &["o.y"]), vec!["x".to_string()]);
        assert_eq!(unmatched(&["x"], &["o.xx"]), vec!["x".to_string()]);
    }

    /// Base levels and omitted FACTOR levels never satisfy a declared term (W2-B P0 #3 stays
    /// closed), and the relaxation never reaches levels, `c.`, operators or interactions.
    #[test]
    fn base_and_factor_level_omissions_stay_rejected() {
        for (declared, cols) in [
            // `b.` is always rejected.
            (&["x"][..], &["b.x"][..]),
            (&["x"][..], &["0b.x"][..]),
            (&["x"][..], &["ob.x"][..]),
            (&["x"][..], &["bo.x"][..]),
            (&["2.x"][..], &["2b.x"][..]),
            // Omitted factor levels: `<level>o.<var>` and `o.<level>.<var>`.
            (&["x"][..], &["2o.x"][..]),
            (&["x"][..], &["o.2.x"][..]),
            (&["2.x"][..], &["2o.x"][..]),
            (&["2.x"][..], &["o.2.x"][..]),
            (&["2.x"][..], &["o.x"][..]),
            (&["x levels"][..], &["o.x"][..]),
            // `c.` / time-series operators are not plain variables.
            (&["x"][..], &["co.x"][..]),
            (&["c.x"][..], &["o.x"][..]),
            (&["L.x"][..], &["o.L.x"][..]),
            (&["L.x"][..], &["oL.x"][..]),
            (&["x"][..], &["o.L.x"][..]),
            // The `o.x` relaxation is single-component only: an omitted interaction column never
            // stands in for a declared plain variable (interaction components keep their own
            // pre-existing bare-component rule).
            (&["x"][..], &["o.x#z"][..]),
            (&["x"][..], &["o.x#o.z"][..]),
            // Equation-qualified declarations keep their equation.
            (&["eq1:x"][..], &["o.x"][..]),
        ] {
            let cols: Vec<(String, String)> = cols
                .iter()
                .map(|n| (String::new(), (*n).to_string()))
                .collect();
            let left = unmatched_declared_terms(declared, &cols).expect("declared terms parse");
            assert_eq!(
                left.len(),
                declared.len(),
                "{declared:?} must not be satisfied by {cols:?}"
            );
        }
        // Positive controls: the exact columns still match.
        assert!(unmatched(&["2.x", "3.x"], &["1b.x", "2.x", "3.x"]).is_empty());
        assert!(unmatched(&["x", "_cons"], &["x", "_cons"]).is_empty());
        assert!(
            unmatched_declared_terms(&["eq1:x"], &[("eq1".to_string(), "o.x".to_string())])
                .expect("parse")
                .is_empty(),
            "an equation-qualified plain variable matches its own equation's o.x"
        );
    }

    /// `reg y i.treat##i.region` with a constant `region` leaves
    /// live stata-se with `1o.region` and only base / omitted `treat#region` columns. The
    /// wildcards `region levels` and `treat#region` must not certify those structural zeros.
    #[test]
    fn wildcards_never_claim_base_or_omitted_components() {
        let constant_region = [
            "0b.treat",
            "1.treat",
            "0b.region",
            "1o.region",
            "0b.treat#0b.region",
            "0b.treat#1o.region",
            "1o.treat#0b.region",
            "1.treat#1o.region",
            "_cons",
        ];
        assert_eq!(
            unmatched(&["region levels"], &constant_region),
            vec!["region levels".to_string()],
            "1o.region / 0b.region are not estimated levels"
        );
        assert_eq!(
            unmatched(&["treat#region"], &constant_region),
            vec!["treat#region".to_string()],
            "every treat#region column holds a base or omitted component"
        );
        // A partially-exact interaction keeps the rule for its bare component.
        assert_eq!(
            unmatched(&["1.treat#region"], &constant_region),
            vec!["1.treat#region".to_string()]
        );
        // The estimated treat effect is still certified.
        assert!(unmatched(&["treat levels", "_cons"], &constant_region).is_empty());
        for (declared, cols) in [
            (&["region levels"][..], &["1o.region"][..]),
            (&["region levels"][..], &["0b.region"][..]),
            (&["region levels"][..], &["b.region"][..]),
            (&["region levels"][..], &["2bo.region"][..]),
            (&["treat#region"][..], &["0b.treat#1o.region"][..]),
            (&["treat#region"][..], &["1.treat#1o.region"][..]),
            (&["treat#region"][..], &["1o.treat#1.region"][..]),
            (&["treat#region"][..], &["0b.treat#0b.region"][..]),
            (&["treat#region"][..], &["1.treat#0b.region"][..]),
            (&["treat#c.age"][..], &["0b.treat#co.age"][..]),
            (&["treat#c.age"][..], &["1o.treat#c.age"][..]),
        ] {
            assert_eq!(
                unmatched(declared, cols).len(),
                declared.len(),
                "{declared:?} must not be satisfied by {cols:?}"
            );
        }
        // Estimated components still satisfy the wildcards: plain and no-base (`bn.`) levels,
        // estimated interactions (W2-4 `further_treatment levels` /
        // `further_treatment#basic_treatment` on `i.a##i.b` with both factors varying), and
        // continuous interaction components.
        assert!(unmatched(&["g levels"], &["1bn.g"]).is_empty());
        assert!(unmatched(&["g levels", "g levels"], &["1bn.g", "2bn.g"]).is_empty());
        assert!(unmatched(&["g#h"], &["1bn.g#1bn.h"]).is_empty());
        let varying = [
            "0b.further_treatment",
            "1.further_treatment",
            "0b.basic_treatment",
            "1.basic_treatment",
            "0b.further_treatment#0b.basic_treatment",
            "0b.further_treatment#1o.basic_treatment",
            "1o.further_treatment#0b.basic_treatment",
            "1.further_treatment#1.basic_treatment",
            "_cons",
        ];
        assert!(
            unmatched(
                &[
                    "further_treatment levels",
                    "further_treatment#basic_treatment",
                    "_cons"
                ],
                &varying
            )
            .is_empty()
        );
        assert!(unmatched(&["treat#c.age"], &["0b.treat#c.age", "1.treat#c.age"]).is_empty());
        // The single bare plain-variable exception is unchanged.
        assert!(unmatched(&["age_sq_imp_flag"], &["o.age_sq_imp_flag"]).is_empty());
    }

    #[test]
    fn estpost_tabstat_option_parser_handles_unicode_and_rejects_excess_stats() {
        use super::{
            CapturedObservation, EstimateProbeSpec, NumericCell, ResultFamily, StripedMatrix,
            check_stat_matrices, estpost_tabstat_stat_column_names, probe_spec,
        };
        // Comma inside `inlist(...)` and multi-byte UTF-8 ("Québec") must not split early or panic.
        let cmd = r#"estpost tabstat x y if inlist(g,"Québec","Paris"), columns(statistics) statistics(mean sd)"#;
        assert_eq!(
            estpost_tabstat_stat_column_names(cmd),
            Some(vec!["mean".to_string(), "sd".to_string()])
        );
        // Unicode in options and multi-part `;` commands must also parse cleanly.
        let cmd2 = r#"use foo, clear; estpost tabstat x, title("Québec") c(s) s(n med q)"#;
        assert_eq!(
            estpost_tabstat_stat_column_names(cmd2),
            Some(vec![
                "count".to_string(),
                "p50".to_string(),
                "p25".to_string(),
                "p75".to_string(),
            ])
        );
        // 17 distinct supported statistics exceed PROBE_STAT_MATRIX_CAP (16) and must fail closed.
        let seventeen = "estpost tabstat x, columns(statistics) statistics(mean sd count sum max min range variance cv semean skewness kurtosis p1 p5 p10 p25 p50)";
        let parsed = estpost_tabstat_stat_column_names(seventeen).unwrap();
        assert_eq!(parsed.len(), 17);
        assert_eq!(parsed[16], "p50");
        let locked = crate::bundles::LockedExpectedEstimate {
            estimate: crate::bundles::ExpectedEstimate {
                name: "too_many_stats".to_string(),
                source_line: "a.do:1".to_string(),
                command: seventeen.to_string(),
                depvar: None,
                sample: "all".to_string(),
                vce: None,
                coefficient_stripe: vec!["x".to_string()],
            },
            source_relative_staging_path: "a.do".to_string(),
            source_line_start: 1,
            row_order_invariant: false,
        };
        let err = probe_spec(&locked).unwrap_err();
        assert!(
            err.to_string().contains("at most 16 plain names (got 17)"),
            "expected cap error, got {err}"
        );
        // Direct check_stat_matrices also fails closed if spec has >16 stats without probe_spec.
        let direct_spec = EstimateProbeSpec {
            name: "direct_17".to_string(),
            source_relative_staging_path: "a.do".to_string(),
            start_line: 1,
            end_line: 1,
            depvar_filter: None,
            ordinal: 1,
            restore: None,
            stripe: vec!["x".to_string()],
            command: seventeen.to_string(),
            family: ResultFamily::StatMatrices,
            all_hits: None,
            identity_macro: None,
            extra_e_matrices: Vec::new(),
            row_order_invariant: false,
        };
        let mut obs = CapturedObservation::empty_completed(0);
        for (copy, _) in direct_spec.stat_matrices() {
            obs.matrices.insert(
                copy,
                StripedMatrix {
                    rows: 1,
                    cols: 1,
                    row_stripes: vec![(String::new(), "r1".to_string())],
                    col_stripes: vec![(String::new(), "x".to_string())],
                    values: vec![NumericCell::Finite(1.0)],
                },
            );
        }
        let mut failures = Vec::new();
        let mut detail = Vec::new();
        check_stat_matrices(&direct_spec, "candidate", &obs, &mut failures, &mut detail);
        assert!(
            failures
                .iter()
                .any(|f| f.contains("expects 17 result matrices but 16 are probed")),
            "expected count mismatch failure, got {failures:?}"
        );
        // Space before `(` (`statistics (mean sd ...)`) and repeated `statistics(...)` options
        // must both parse completely without bypassing the 16-matrix cap.
        let spaced = "estpost tabstat x, columns (statistics) statistics (mean sd count sum max min range variance cv semean skewness kurtosis p1 p5 p10 p25 p50)";
        assert_eq!(estpost_tabstat_stat_column_names(spaced).unwrap().len(), 17);
        let repeated = "estpost tabstat x, columns(statistics) statistics(mean sd count sum max min range variance cv semean skewness kurtosis p1 p5 p10 p25) statistics(p50)";
        assert_eq!(
            estpost_tabstat_stat_column_names(repeated).unwrap().len(),
            17
        );
    }
}
