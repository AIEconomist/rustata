//! Estimation sample construction, Stata weight validation, and bijective row-index maps.

use std::collections::HashSet;

use crate::commands::{InRange, RowSelection, eval_row_selection};
use crate::dataset::{ColumnData, StataNum};
use crate::runtime::expr::{BoundEvalCtx, BoundNumExpr, eval_expr, parse_expr};
use crate::session::{SessionError, StataSession};

/// Stata weight kinds supported by the command parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeightKind {
    /// `[fw=...]` / `[fweight=...]` frequency weights (positive integers).
    Frequency,
    /// `[aw=...]` / `[aweight=...]` analytic weights.
    Analytic,
    /// `[pw=...]` / `[pweight=...]` sampling/probability weights.
    Probability,
    /// `[iw=...]` / `[iweight=...]` importance weights (not supported by every command -> `_rc = 199`).
    Importance,
}

impl WeightKind {
    /// Canonical Stata `e(wtype)` label.
    #[must_use]
    pub const fn stata_name(self) -> &'static str {
        match self {
            Self::Frequency => "fweight",
            Self::Analytic => "aweight",
            Self::Probability => "pweight",
            Self::Importance => "iweight",
        }
    }

    /// Parse a Stata weight-type keyword (`fw`, `fweight`, `aw`, `aweight`, `pw`, `pweight`,
    /// `iw`, `iweight`, or bare `w`/`weight` which resolves to `default_kind`).
    #[must_use]
    pub fn parse_with_default(raw: &str, default_kind: Self) -> Option<Self> {
        let lower = raw.trim().to_ascii_lowercase();
        if "fweight".starts_with(&lower) && lower.len() >= 2 {
            Some(Self::Frequency)
        } else if "aweight".starts_with(&lower) && lower.len() >= 2 {
            Some(Self::Analytic)
        } else if "pweight".starts_with(&lower) && lower.len() >= 2 {
            Some(Self::Probability)
        } else if "iweight".starts_with(&lower) && lower.len() >= 2 {
            Some(Self::Importance)
        } else if "weight".starts_with(&lower) && !lower.is_empty() {
            Some(default_kind)
        } else {
            None
        }
    }

    /// Parse a Stata weight-type keyword, defaulting bare `[w=exp]` / `[weight=exp]` to
    /// `aweight` (the Stata default for regression, summarize, collapse, and correlate).
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        Self::parse_with_default(raw, Self::Analytic)
    }
}

/// Parsed `[wtype = exp]` clause.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeightSpec {
    pub kind: WeightKind,
    /// Weight expression (typically a variable name, e.g. `w`, or a numeric expression).
    pub expr: String,
}

impl WeightSpec {
    /// Canonical Stata `e(wexp)` string (`"= <expr>"`).
    #[must_use]
    pub fn stata_wexp(&self) -> String {
        format!("= {}", self.expr.trim())
    }
}

/// Remove every empty weight clause (`[]`, `[ ]`) from a command body: one standing alone
/// (preceded by start-of-text, whitespace or `)`, followed by end-of-text, whitespace or `,`),
/// outside quotes and parentheses. Black-box Stata 19.5 treats it as "no weight" (so
/// `regress y x [`weight'`exp']` runs unweighted when no weight was given), while a malformed
/// nonempty clause (`[fw]`, `[=w]`, `[foo=w]`) stays an error. `None` when nothing changed.
#[must_use]
pub fn strip_empty_weight_clauses(body: &str) -> Option<String> {
    let bytes = body.as_bytes();
    let mut out = String::with_capacity(body.len());
    let mut changed = false;
    let mut in_quotes = false;
    let mut compound = 0usize;
    let mut paren = 0usize;
    let mut i = 0usize;
    let mut copied = 0usize;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"`\"") {
            compound += 1;
            i += 2;
            continue;
        }
        if compound > 0 {
            if bytes[i..].starts_with(b"\"'") {
                compound -= 1;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        match bytes[i] {
            b'"' => in_quotes = !in_quotes,
            b'(' if !in_quotes => paren += 1,
            b')' if !in_quotes => paren = paren.saturating_sub(1),
            b'[' if !in_quotes && paren == 0 => {
                let before_ok =
                    i == 0 || bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b')';
                let mut j = i + 1;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                let closes = j < bytes.len() && bytes[j] == b']';
                let after_ok = closes
                    && (j + 1 == bytes.len()
                        || bytes[j + 1].is_ascii_whitespace()
                        || bytes[j + 1] == b',');
                if before_ok && after_ok {
                    out.push_str(&body[copied..i]);
                    copied = j + 1;
                    changed = true;
                    i = j + 1;
                    continue;
                }
            }
            _ => {}
        }
        i += 1;
    }
    if !changed {
        return None;
    }
    out.push_str(&body[copied..]);
    Some(out)
}

/// Extract a top-level `[wtype = exp]` bracketed weight clause from a command body
/// (before `, options`), returning `(remaining_body, Option<WeightSpec>)`.
///
/// Subscripts attached to an identifier (e.g. `x[_n-1]` inside an `if` clause) are NOT
/// treated as weight clauses; a bracketed clause is parsed as a weight only when it is
/// preceded by start-of-string or whitespace (or `)`). Bare `[w=exp]` / `[weight=exp]`
/// defaults to `WeightKind::Analytic`.
pub fn extract_weight_clause(body: &str) -> Result<(String, Option<WeightSpec>), SessionError> {
    extract_weight_clause_with_default(body, WeightKind::Analytic)
}

/// Extract a top-level `[wtype = exp]` clause, resolving bare `[w=exp]` / `[weight=exp]`
/// to `default_kind` (e.g. `WeightKind::Frequency` for `tabulate`, `logit`, `probit`, `glm`).
pub fn extract_weight_clause_with_default(
    body: &str,
    default_kind: WeightKind,
) -> Result<(String, Option<WeightSpec>), SessionError> {
    let stripped = strip_empty_weight_clauses(body);
    let body = stripped.as_deref().unwrap_or(body);
    let bytes = body.as_bytes();
    let mut paren_depth = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(len) = quoted_len_at(body, i) {
            i += len;
            continue;
        }
        if b == b'(' {
            paren_depth += 1;
            i += 1;
            continue;
        }
        if b == b')' {
            paren_depth = paren_depth.saturating_sub(1);
            i += 1;
            continue;
        }
        if b == b'[' && paren_depth == 0 {
            // Find matching `]`.
            let start = i;
            let mut depth = 1usize;
            let mut j = i + 1;
            while j < bytes.len() && depth > 0 {
                match bytes[j] {
                    b'[' => depth += 1,
                    b']' => depth -= 1,
                    _ => {}
                }
                j += quoted_len_at(body, j).unwrap_or(1);
            }
            let preceded_by_sep =
                i == 0 || bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b')';
            if depth != 0 {
                if preceded_by_sep {
                    return Err(SessionError::syntax("unterminated '[' in weight clause"));
                }
                i += 1;
                continue;
            }
            let inner = &body[start + 1..j - 1];
            // Accept both space-separated `[fw=w]` and tightly attached `x[fw=w]` (matching Stata),
            // while leaving variable subscripts like `x[_n-1]` untouched.
            let is_attached_weight = !preceded_by_sep && looks_like_weight_spec(inner);
            if preceded_by_sep || is_attached_weight {
                let spec = parse_weight_spec_with_default(inner, default_kind)?;
                let mut remaining = String::with_capacity(body.len());
                remaining.push_str(body[..start].trim_end());
                let tail = body[j..].trim_start();
                if !remaining.is_empty() && !tail.is_empty() {
                    remaining.push(' ');
                }
                // Without the weight, `x if~b` would no longer read as a qualifier.
                match tail.strip_prefix("if~") {
                    Some(condition) => remaining.extend(["if ~", condition]),
                    None => remaining.push_str(tail),
                }
                return Ok((remaining, Some(spec)));
            }
        }
        i += 1;
    }

    Ok((body.trim().to_string(), None))
}

/// The length of the quoted text that starts at byte `at`, up to the end when it is never closed.
fn quoted_len_at(body: &str, at: usize) -> Option<usize> {
    let rest = &body.as_bytes()[at..];
    (rest.starts_with(b"\"") || rest.starts_with(b"`\""))
        .then(|| crate::commands::quoted_len(&body[at..]).unwrap_or(rest.len()))
}

/// Extract a top-level raw `[wtype = exp]` substring from `body` without resolving bare `[w=exp]`
/// defaults. Used by prefix commands (e.g. `statsby`) that need to strip `[weight]` before
/// parsing `if`/`in` and then forward the original weight clause verbatim to the subcommand.
pub fn extract_raw_weight_clause(body: &str) -> (String, Option<String>) {
    let bytes = body.as_bytes();
    let mut paren_depth = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(len) = quoted_len_at(body, i) {
            i += len;
            continue;
        }
        if b == b'(' {
            paren_depth += 1;
            i += 1;
            continue;
        }
        if b == b')' {
            paren_depth = paren_depth.saturating_sub(1);
            i += 1;
            continue;
        }
        if b == b'[' && paren_depth == 0 {
            let start = i;
            let mut depth = 1usize;
            let mut j = i + 1;
            while j < bytes.len() && depth > 0 {
                match bytes[j] {
                    b'[' => depth += 1,
                    b']' => depth -= 1,
                    _ => {}
                }
                j += quoted_len_at(body, j).unwrap_or(1);
            }
            if depth != 0 {
                i += 1;
                continue;
            }
            let preceded_by_sep =
                i == 0 || bytes[i - 1].is_ascii_whitespace() || bytes[i - 1] == b')';
            let inner = &body[start + 1..j - 1];
            if looks_like_weight_spec(inner) && (preceded_by_sep || !inner.trim().is_empty()) {
                let raw_wt = body[start..j].to_string();
                let mut remaining = String::with_capacity(body.len());
                remaining.push_str(body[..start].trim_end());
                let tail = body[j..].trim_start();
                if !remaining.is_empty() && !tail.is_empty() {
                    remaining.push(' ');
                }
                remaining.push_str(tail);
                return (remaining, Some(raw_wt));
            }
        }
        i += 1;
    }

    (body.to_string(), None)
}

fn looks_like_weight_spec(inner: &str) -> bool {
    let Some(eq_pos) = inner.find('=') else {
        return false;
    };
    let wtype_raw = inner[..eq_pos].trim();
    WeightKind::parse(wtype_raw).is_some()
}

/// Parse the inner text of `[wtype = exp]` (without surrounding `[` and `]`), defaulting bare
/// `[w=exp]` / `[weight=exp]` to `aweight`.
pub fn parse_weight_spec(inner: &str) -> Result<WeightSpec, SessionError> {
    parse_weight_spec_with_default(inner, WeightKind::Analytic)
}

/// Parse the inner text of `[wtype = exp]`, resolving bare `[w=exp]` / `[weight=exp]` to
/// `default_kind`.
pub fn parse_weight_spec_with_default(
    inner: &str,
    default_kind: WeightKind,
) -> Result<WeightSpec, SessionError> {
    let trimmed = inner.trim();
    let eq_pos = trimmed.find('=').ok_or_else(|| {
        SessionError::syntax(format!("invalid weight specification `[{trimmed}]`"))
    })?;
    let wtype_raw = trimmed[..eq_pos].trim();
    let expr_raw = trimmed[eq_pos + 1..].trim();
    if expr_raw.is_empty() {
        return Err(SessionError::syntax("weight expression must not be empty"));
    }
    let kind = WeightKind::parse_with_default(wtype_raw, default_kind)
        .ok_or_else(|| SessionError::syntax(format!("unknown weight type `{wtype_raw}`")))?;
    Ok(WeightSpec {
        kind,
        expr: expr_raw.to_string(),
    })
}

/// Specification of all roles that determine the active estimation sample.
#[derive(Debug, Clone, Default)]
pub struct SampleRoleSpec {
    /// Optional `if` qualifier expression.
    pub if_expr: Option<String>,
    /// Optional `in` range qualifier.
    pub in_range: Option<InRange>,
    /// Model variables that must exist, be numeric, and be non-missing (depvar, indepvars,
    /// endog, instruments, continuous interactions, panel/time vars, etc.).
    pub required_numeric_vars: Vec<String>,
    /// Model variables that must exist and be non-missing of any type (numeric or string),
    /// e.g. absorbed fixed effects or cluster identifiers.
    pub required_any_type_vars: Vec<String>,
    /// Optional weight specification.
    pub weight: Option<WeightSpec>,
}

/// `n`-long mask that is `true` at every index of `rows`.
fn rows_mask(n: usize, rows: &[usize]) -> Vec<bool> {
    let mut mask = vec![false; n];
    for &r in rows {
        mask[r] = true;
    }
    mask
}

/// Bijective row-index map between original dataset rows (`0..original_n_obs`) and
/// the kept estimation rows (`0..n_kept`) after `if`/`in`, listwise missing exclusion,
/// and zero-weight exclusion.
#[derive(Debug, Clone)]
pub struct SampleIndexMap {
    original_n_obs: usize,
    kept_to_original: Vec<usize>,
    weights: Option<Vec<f64>>,
    weight_kind: Option<WeightKind>,
}

impl SampleIndexMap {
    /// Construct an unweighted [`SampleIndexMap`] directly from sorted original row indices.
    pub(crate) fn from_kept_rows(original_n_obs: usize, kept_to_original: Vec<usize>) -> Self {
        Self {
            original_n_obs,
            kept_to_original,
            weights: None,
            weight_kind: None,
        }
    }

    #[must_use]
    pub fn original_n_obs(&self) -> usize {
        self.original_n_obs
    }

    #[must_use]
    pub fn n_kept(&self) -> usize {
        self.kept_to_original.len()
    }

    /// Original dataset row index for each kept row (`kept_idx -> original_row`).
    #[must_use]
    pub fn kept_rows(&self) -> &[usize] {
        &self.kept_to_original
    }

    /// Weights aligned to kept rows (`len() == n_kept()`), all strictly positive.
    #[must_use]
    pub fn weights(&self) -> Option<&[f64]> {
        self.weights.as_deref()
    }

    #[must_use]
    pub fn weight_kind(&self) -> Option<WeightKind> {
        self.weight_kind
    }

    /// Sum of weights across kept rows (or `n_kept() as f64` if unweighted).
    #[must_use]
    pub fn weight_sum(&self) -> f64 {
        match &self.weights {
            Some(ws) => ws.iter().sum(),
            None => self.kept_to_original.len() as f64,
        }
    }

    /// Original-length boolean `e(sample)` mask prior to any solver-level drops.
    #[must_use]
    pub fn kept_mask(&self) -> Vec<bool> {
        rows_mask(self.original_n_obs, &self.kept_to_original)
    }

    /// Construct a [`SolverSampleMap`] by removing `dropped_kept_indices` (e.g., singleton
    /// or GLM-separation rows reported by `fixreg-core`), preserving exact bijective
    /// `solver <-> kept <-> original` mappings and producing the exact original-row
    /// `e(sample)` mask.
    pub fn project_solver_drops(
        &self,
        dropped_kept_indices: &[usize],
    ) -> Result<SolverSampleMap, SessionError> {
        let n_kept = self.kept_to_original.len();
        if dropped_kept_indices.is_empty() {
            return Ok(SolverSampleMap {
                original_n_obs: self.original_n_obs,
                n_kept,
                solver_to_kept: (0..n_kept).collect(),
                kept_to_solver: None,
                solver_to_original: self.kept_to_original.clone(),
                solver_weights: self.weights.clone(),
                weight_kind: self.weight_kind,
            });
        }
        let mut dropped = vec![false; n_kept];
        for &idx in dropped_kept_indices {
            if idx >= n_kept {
                return Err(SessionError::runtime(
                    198,
                    format!(
                        "solver dropped index {idx} out of bounds for kept sample of size {n_kept}"
                    ),
                ));
            }
            dropped[idx] = true;
        }

        let mut solver_to_kept = Vec::with_capacity(n_kept);
        let mut kept_to_solver = vec![usize::MAX; n_kept];
        let mut solver_to_original = Vec::with_capacity(n_kept);
        let mut solver_weights = self.weights.as_ref().map(|_| Vec::with_capacity(n_kept));

        for (kept_idx, &is_dropped) in dropped.iter().enumerate() {
            if is_dropped {
                continue;
            }
            let solver_idx = solver_to_kept.len();
            let orig_idx = self.kept_to_original[kept_idx];
            solver_to_kept.push(kept_idx);
            kept_to_solver[kept_idx] = solver_idx;
            solver_to_original.push(orig_idx);
            if let (Some(dst), Some(src)) = (&mut solver_weights, &self.weights) {
                dst.push(src[kept_idx]);
            }
        }

        Ok(SolverSampleMap {
            original_n_obs: self.original_n_obs,
            n_kept,
            solver_to_kept,
            kept_to_solver: Some(kept_to_solver),
            solver_to_original,
            solver_weights,
            weight_kind: self.weight_kind,
        })
    }
}

/// Bijective row-index map after solver-level drops (e.g., `fixreg-core` iterative
/// singletons or Poisson/logit separation drops).
#[derive(Debug, Clone)]
pub struct SolverSampleMap {
    original_n_obs: usize,
    n_kept: usize,
    solver_to_kept: Vec<usize>,
    /// `None` when no kept rows were dropped (`kept_idx -> Some(kept_idx)`); else `usize::MAX` sentinel.
    kept_to_solver: Option<Vec<usize>>,
    solver_to_original: Vec<usize>,
    solver_weights: Option<Vec<f64>>,
    weight_kind: Option<WeightKind>,
}

impl SolverSampleMap {
    #[must_use]
    pub fn original_n_obs(&self) -> usize {
        self.original_n_obs
    }

    #[must_use]
    pub fn n_kept(&self) -> usize {
        self.n_kept
    }

    #[must_use]
    pub fn n_solver(&self) -> usize {
        self.solver_to_original.len()
    }

    #[must_use]
    pub fn solver_to_kept(&self) -> &[usize] {
        &self.solver_to_kept
    }

    #[must_use]
    pub fn kept_to_solver(&self, kept_idx: usize) -> Option<usize> {
        if kept_idx >= self.n_kept {
            return None;
        }
        match &self.kept_to_solver {
            None => Some(kept_idx),
            Some(map) => {
                let v = map[kept_idx];
                (v != usize::MAX).then_some(v)
            }
        }
    }

    #[must_use]
    pub fn solver_to_original(&self) -> &[usize] {
        &self.solver_to_original
    }

    #[must_use]
    pub fn solver_weights(&self) -> Option<&[f64]> {
        self.solver_weights.as_deref()
    }

    #[must_use]
    pub fn weight_kind(&self) -> Option<WeightKind> {
        self.weight_kind
    }

    /// Exact original-row `e(sample)` boolean mask (`len() == original_n_obs()`).
    #[must_use]
    pub fn esample_mask(&self) -> Vec<bool> {
        rows_mask(self.original_n_obs, &self.solver_to_original)
    }

    /// Project a solver-aligned vector (`len() == n_solver()`) back into an original-row
    /// vector (`len() == original_n_obs()`), placing `None` on excluded/dropped rows.
    pub fn project_vector_to_original(
        &self,
        solver_values: &[f64],
    ) -> Result<Vec<Option<f64>>, SessionError> {
        if solver_values.len() != self.solver_to_original.len() {
            return Err(SessionError::runtime(
                198,
                format!(
                    "solver vector length {} does not match solver sample size {}",
                    solver_values.len(),
                    self.solver_to_original.len()
                ),
            ));
        }
        let mut out = vec![None; self.original_n_obs];
        for (&orig_idx, &val) in self.solver_to_original.iter().zip(solver_values.iter()) {
            out[orig_idx] = Some(val);
        }
        Ok(out)
    }
}

/// Build the estimation sample and bijective row-index map for a command.
///
/// Enforces:
/// 1. All referenced variables exist (`_rc = 111`) and numeric-role variables are numeric (`_rc = 109`).
/// 2. Active `if`/`in` mask evaluation using canonical Stata missing semantics.
/// 3. Weight validation across the active `if`/`in` sample:
///    - Missing weight -> exclude row.
///    - Negative weight (`w < 0`) -> **reject with `_rc = 402` (`negative weights encountered`)**.
///    - Zero weight (`w == 0`) -> exclude row cleanly from kept sample and `e(sample)`.
///    - Non-integer `[fw]` -> **reject with `_rc = 401` (`may not use noninteger frequency weights`)**.
/// 4. Listwise missing exclusion across all `required_numeric_vars` and `required_any_type_vars`.
pub fn build_estimation_sample(
    session: &StataSession,
    spec: &SampleRoleSpec,
) -> Result<SampleIndexMap, SessionError> {
    let ds = session.dataset();
    let n_obs = ds.n_obs();

    // Validate variable existence and types up front (deduplicated).
    let mut num_indices = Vec::new();
    let mut seen_num = HashSet::new();
    for name in &spec.required_numeric_vars {
        if !seen_num.insert(name.as_str()) {
            continue;
        }
        let idx = ds
            .variable_index(name)
            .ok_or_else(|| SessionError::runtime(111, format!("variable {name} not found")))?;
        if !ds.variables()[idx].storage_type().is_numeric() {
            return Err(SessionError::type_mismatch(format!(
                "variable {name} is string; numeric variable required"
            )));
        }
        num_indices.push(idx);
    }

    let mut any_indices = Vec::new();
    let mut seen_any = HashSet::new();
    for name in &spec.required_any_type_vars {
        if !seen_any.insert(name.as_str()) {
            continue;
        }
        let idx = ds
            .variable_index(name)
            .ok_or_else(|| SessionError::runtime(111, format!("variable {name} not found")))?;
        any_indices.push(idx);
    }

    let weight_ast = match &spec.weight {
        Some(w) => {
            let ast = parse_expr(&w.expr)?;
            let bound = BoundNumExpr::compile(&ast, session, None, false);
            Some((w.kind, ast, bound))
        }
        None => None,
    };

    let sel = eval_row_selection(session, spec.if_expr.as_deref(), spec.in_range.as_ref())?;
    let vars = ds.variables();
    // Fast path: unweighted full-sample estimation with no `if`/`in`/`by` restriction and
    // zero missing values in any required column — avoids `keep: Vec<bool>` and `original_to_kept`.
    if matches!(sel, RowSelection::All(_)) && weight_ast.is_none() {
        let mut all_present = true;
        for &col_idx in num_indices.iter().chain(any_indices.iter()) {
            let col = vars[col_idx].data();
            let has_miss = match col {
                ColumnData::Byte(v) => v.has_missing(),
                ColumnData::Int(v) => v.has_missing(),
                ColumnData::Long(v) => v.has_missing(),
                ColumnData::Float(v) => v.has_missing(),
                ColumnData::Double(v) => v.has_missing(),
                ColumnData::Str(c) => (0..n_obs).any(|r| c.is_row_empty(r)),
                ColumnData::StrL(vals) => vals.iter().any(crate::dataset::StrLValue::is_empty),
            };
            if has_miss {
                all_present = false;
                break;
            }
        }
        if all_present {
            return Ok(SampleIndexMap {
                original_n_obs: n_obs,
                kept_to_original: (0..n_obs).collect(),
                weights: None,
                weight_kind: None,
            });
        }
    }

    // Sparse candidate fast path: when selection is a contiguous range (such as a
    // `by:` group or `in`) or explicit row list, check listwise missingness and weights ONLY over
    // the candidate rows (`O(|cand|)` instead of `O(N)`) and avoid allocating `Vec<bool>` or
    // `vec![usize::MAX; n_obs]`.
    if !matches!(sel, RowSelection::All(_) | RowSelection::Mask(_)) {
        enum CandSource<'a> {
            Range(usize, usize),
            Slice(&'a [usize]),
        }
        let cand_owned: Vec<usize>;
        let cand_arc: crate::dataset::IndexedRows;
        let cand = match sel {
            RowSelection::Range(lo, hi) => CandSource::Range(lo, hi),
            RowSelection::Vec(v) => {
                cand_owned = v;
                CandSource::Slice(&cand_owned)
            }
            RowSelection::Indexed(a) => {
                cand_arc = a;
                CandSource::Slice(cand_arc.as_slice())
            }
            RowSelection::All(_) | RowSelection::Mask(_) => unreachable!(),
        };
        let cand_len = match cand {
            CandSource::Range(lo, hi) => hi.saturating_sub(lo),
            CandSource::Slice(s) => s.len(),
        };
        if cand_len == 0 {
            return Ok(SampleIndexMap {
                original_n_obs: n_obs,
                kept_to_original: Vec::new(),
                weights: weight_ast.as_ref().map(|_| Vec::new()),
                weight_kind: spec.weight.as_ref().map(|w| w.kind),
            });
        }
        let mut keep_local = vec![true; cand_len];
        for &col_idx in num_indices.iter().chain(any_indices.iter()) {
            let col = vars[col_idx].data();
            if col.known_num_has_missing() == Some(false) {
                continue;
            }
            macro_rules! filter_num_col {
                ($v:expr) => {{
                    if !$v.has_missing() {
                        continue;
                    }
                    match cand {
                        CandSource::Range(lo, hi) => {
                            for (k, cell) in keep_local.iter_mut().zip(&$v.as_slice()[lo..hi]) {
                                if *k && cell.is_missing() {
                                    *k = false;
                                }
                            }
                        }
                        CandSource::Slice(rows) => {
                            let s = $v.as_slice();
                            for (k, &row) in keep_local.iter_mut().zip(rows.iter()) {
                                if *k && s[row].is_missing() {
                                    *k = false;
                                }
                            }
                        }
                    }
                }};
            }
            match col {
                ColumnData::Byte(v) => filter_num_col!(v),
                ColumnData::Int(v) => filter_num_col!(v),
                ColumnData::Long(v) => filter_num_col!(v),
                ColumnData::Float(v) => filter_num_col!(v),
                ColumnData::Double(v) => filter_num_col!(v),
                ColumnData::Str(c) => match cand {
                    CandSource::Range(lo, hi) => {
                        for (k, row) in keep_local.iter_mut().zip(lo..hi) {
                            if *k && c.is_row_empty(row) {
                                *k = false;
                            }
                        }
                    }
                    CandSource::Slice(rows) => {
                        for (k, &row) in keep_local.iter_mut().zip(rows.iter()) {
                            if *k && c.is_row_empty(row) {
                                *k = false;
                            }
                        }
                    }
                },
                ColumnData::StrL(values) => match cand {
                    CandSource::Range(lo, hi) => {
                        for (k, s) in keep_local.iter_mut().zip(&values[lo..hi]) {
                            if *k && s.is_empty() {
                                *k = false;
                            }
                        }
                    }
                    CandSource::Slice(rows) => {
                        for (k, &row) in keep_local.iter_mut().zip(rows.iter()) {
                            if *k && values[row].is_empty() {
                                *k = false;
                            }
                        }
                    }
                },
            }
        }

        let mut kept_to_original = Vec::with_capacity(cand_len);
        let mut weights = weight_ast.as_ref().map(|_| Vec::with_capacity(cand_len));
        if let Some((kind, ast, bound)) = &weight_ast {
            let bound_ctx = bound.as_ref().map(|_| BoundEvalCtx::from_session(session));
            for (pos, &is_kept) in keep_local.iter().enumerate() {
                if !is_kept {
                    continue;
                }
                let row = match cand {
                    CandSource::Range(lo, _) => lo + pos,
                    CandSource::Slice(rows) => rows[pos],
                };
                let w_num = if let (Some(b), Some(ctx)) = (bound, &bound_ctx) {
                    b.eval_pure(ctx, row)
                } else {
                    eval_expr(ast, session, Some(row))?.as_num()?
                };
                match w_num {
                    StataNum::Missing(_) => continue,
                    StataNum::Finite(w) => {
                        if !w.is_finite() {
                            continue;
                        }
                        if w < 0.0 && *kind == WeightKind::Importance {
                            return Err(SessionError::not_implemented("negative iweights"));
                        }
                        if w < 0.0 {
                            return Err(SessionError::runtime(402, "negative weights encountered"));
                        }
                        if w == 0.0 {
                            continue;
                        }
                        if *kind == WeightKind::Frequency && w.fract() != 0.0 {
                            return Err(SessionError::runtime(
                                401,
                                "may not use noninteger frequency weights",
                            ));
                        }
                        kept_to_original.push(row);
                        if let Some(ws) = &mut weights {
                            ws.push(w);
                        }
                    }
                }
            }
        } else {
            for (pos, &is_kept) in keep_local.iter().enumerate() {
                if is_kept {
                    let row = match cand {
                        CandSource::Range(lo, _) => lo + pos,
                        CandSource::Slice(rows) => rows[pos],
                    };
                    kept_to_original.push(row);
                }
            }
        }

        return Ok(SampleIndexMap {
            original_n_obs: n_obs,
            kept_to_original,
            weights,
            weight_kind: spec.weight.as_ref().map(|w| w.kind),
        });
    }

    let mut keep = match sel {
        RowSelection::Mask(mask) => mask,
        other => other.to_mask(n_obs),
    };

    // Column-major listwise missingness pass: match `ColumnData` ONCE per variable so hot
    // sequential loops avoid per-cell enum dispatch and string cloning.
    for &col_idx in num_indices.iter().chain(any_indices.iter()) {
        let col = vars[col_idx].data();
        if col.known_num_has_missing() == Some(false) {
            continue;
        }
        match col {
            ColumnData::Byte(v) => {
                if !v.has_missing() {
                    continue;
                }
                for (k, cell) in keep.iter_mut().zip(v.iter()) {
                    if *k && cell.is_missing() {
                        *k = false;
                    }
                }
            }
            ColumnData::Int(v) => {
                if !v.has_missing() {
                    continue;
                }
                for (k, cell) in keep.iter_mut().zip(v.iter()) {
                    if *k && cell.is_missing() {
                        *k = false;
                    }
                }
            }
            ColumnData::Long(v) => {
                if !v.has_missing() {
                    continue;
                }
                for (k, cell) in keep.iter_mut().zip(v.iter()) {
                    if *k && cell.is_missing() {
                        *k = false;
                    }
                }
            }
            ColumnData::Float(v) => {
                if !v.has_missing() {
                    continue;
                }
                for (k, cell) in keep.iter_mut().zip(v.iter()) {
                    if *k && cell.is_missing() {
                        *k = false;
                    }
                }
            }
            ColumnData::Double(v) => {
                if !v.has_missing() {
                    continue;
                }
                for (k, cell) in keep.iter_mut().zip(v.iter()) {
                    if *k && cell.is_missing() {
                        *k = false;
                    }
                }
            }
            ColumnData::Str(col) => {
                for (row, k) in keep.iter_mut().enumerate() {
                    if *k && col.is_row_empty(row) {
                        *k = false;
                    }
                }
            }
            ColumnData::StrL(values) => {
                for (k, s) in keep.iter_mut().zip(values.iter()) {
                    if *k && s.is_empty() {
                        *k = false;
                    }
                }
            }
        }
    }

    let mut kept_to_original = Vec::with_capacity(n_obs);
    let mut weights = weight_ast.as_ref().map(|_| Vec::with_capacity(n_obs));

    if let Some((kind, ast, bound)) = &weight_ast {
        let bound_ctx = bound.as_ref().map(|_| BoundEvalCtx::from_session(session));
        for (row, &is_kept) in keep.iter().enumerate() {
            if !is_kept {
                continue;
            }
            let w_num = if let (Some(b), Some(ctx)) = (bound, &bound_ctx) {
                b.eval_pure(ctx, row)
            } else {
                eval_expr(ast, session, Some(row))?.as_num()?
            };
            match w_num {
                StataNum::Missing(_) => continue,
                StataNum::Finite(w) => {
                    if !w.is_finite() {
                        continue;
                    }
                    if w < 0.0 && *kind == WeightKind::Importance {
                        // Stata accepts negative iweights; Rustata's estimators do not yet.
                        return Err(SessionError::not_implemented("negative iweights"));
                    }
                    if w < 0.0 {
                        return Err(SessionError::runtime(402, "negative weights encountered"));
                    }
                    if w == 0.0 {
                        continue;
                    }
                    if *kind == WeightKind::Frequency && w.fract() != 0.0 {
                        return Err(SessionError::runtime(
                            401,
                            "may not use noninteger frequency weights",
                        ));
                    }
                    kept_to_original.push(row);
                    if let Some(ws) = &mut weights {
                        ws.push(w);
                    }
                }
            }
        }
    } else {
        for (row, &is_kept) in keep.iter().enumerate() {
            if is_kept {
                kept_to_original.push(row);
            }
        }
    }

    Ok(SampleIndexMap {
        original_n_obs: n_obs,
        kept_to_original,
        weights,
        weight_kind: spec.weight.as_ref().map(|w| w.kind),
    })
}
