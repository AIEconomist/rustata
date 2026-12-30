//! Narrows an `if` condition down to a few rows before it is computed.
//!
//! `id == 7 & y > 0` can hold only where `id` is 7. In a loop over groups, the data find these rows
//! without a look at every row ([`StataDataset::search_column`]), and the whole condition is then
//! computed for them alone.

use std::ops::Range;

use super::RowSelection;
use crate::dataset::{ColumnData, EqualRows, StataDataset};
use crate::runtime::expr::{
    BinaryOp, BoundEvalCtx, BoundNumExpr, EqTarget, Expr, FLAT_BLOCK_LEN, extract_eq_predicate,
};
use crate::session::StataSession;

/// More than this part of all rows: reading every row in blocks is as fast.
const LARGE_PART: usize = 4;
/// Less than this part of all rows: no other part of the condition is asked for fewer.
const SMALL_PART: usize = 64;

/// What a condition says about the rows in which it can hold.
#[derive(Debug, Clone)]
pub(crate) enum Narrowing {
    /// This column has one of these values.
    Equal {
        column: usize,
        values: Vec<EqTarget>,
    },
    Either(Box<Self>, Box<Self>),
    /// Each of the two is enough.
    Both(Box<Self>, Box<Self>),
}

impl Narrowing {
    /// `None` for a condition that says nothing the data can find.
    pub(crate) fn of(condition: &Expr, session: &StataSession) -> Option<Self> {
        let data = session.dataset();
        match condition {
            Expr::Binary {
                op: BinaryOp::And,
                left,
                right,
            } => match (Self::of(left, session), Self::of(right, session)) {
                // A `byte` has few values, so many rows have the same one.
                (Some(left), Some(right)) if left.is_about_bytes(data) => {
                    Some(Self::Both(Box::new(right), Box::new(left)))
                }
                (Some(left), Some(right)) => Some(Self::Both(Box::new(left), Box::new(right))),
                (left, right) => left.or(right),
            },
            Expr::Binary {
                op: BinaryOp::Or,
                left,
                right,
            } => Some(Self::of(left, session)?.or(Self::of(right, session)?)),
            Expr::Binary {
                op: BinaryOp::Eq, ..
            } => {
                let equal = extract_eq_predicate(condition, session, None)?;
                let column = equal.col_idx;
                let is_marker = data.variables()[column].nonzero_bound().is_some();
                let zero = matches!(equal.target, EqTarget::Num(value) if !value.is_truthy());
                // The marker of a running command has few questions to answer, and the rows with 1
                // are many.
                let useful = equal.extra_filter.is_none() && (zero || !is_marker);
                useful.then(|| Self::Equal {
                    column,
                    values: vec![equal.target],
                })
            }
            Expr::Call { name, args } if name.eq_ignore_ascii_case("inlist") => {
                let (Expr::Ident(_), values) = args.split_first()? else {
                    return None;
                };
                let equal = |value: &Expr| {
                    let equal = Expr::Binary {
                        op: BinaryOp::Eq,
                        left: Box::new(args[0].clone()),
                        right: Box::new(value.clone()),
                    };
                    Self::of(&equal, session)
                };
                let first = equal(values.first()?)?;
                values[1..]
                    .iter()
                    .try_fold(first, |all, value| Some(all.or(equal(value)?)))
            }
            _ => None,
        }
    }

    fn or(self, other: Self) -> Self {
        match (self, other) {
            (
                Self::Equal { column, mut values },
                Self::Equal {
                    column: same,
                    values: more,
                },
            ) if column == same => {
                values.extend(more);
                Self::Equal { column, values }
            }
            (left, right) => Self::Either(Box::new(left), Box::new(right)),
        }
    }

    fn is_about_bytes(&self, data: &StataDataset) -> bool {
        matches!(self, Self::Equal { column, .. }
            if matches!(data.variables()[*column].data(), ColumnData::Byte(_)))
    }

    /// The rows outside of which the condition does not hold, or `None` if the data do not know
    /// them yet or they are too many to be of use.
    fn rows(&self, data: &StataDataset) -> Option<RowSelection> {
        match self {
            Self::Equal { column, values } => {
                let search = data.search_column(*column)?;
                let rows = |value: &EqTarget| match value {
                    EqTarget::Num(value) => search.number(*value).into(),
                    EqTarget::Bytes(value) => search.text(value).into(),
                };
                match values.as_slice() {
                    [value] => Some(rows(value)),
                    values => all_of(values.iter().map(rows), data.n_obs()),
                }
            }
            Self::Either(left, right) => {
                // Both are asked, because the data prepare a column after a few questions.
                let (left, right) = (left.rows(data), right.rows(data));
                all_of([left?, right?].into_iter(), data.n_obs())
            }
            Self::Both(left, right) => match left.rows(data) {
                Some(left) if left.count() * SMALL_PART <= data.n_obs() => Some(left),
                Some(left) => match right.rows(data) {
                    Some(right) if right.count() < left.count() => Some(right),
                    _ => Some(left),
                },
                None => right.rows(data),
            },
        }
    }

    /// The rows in which `condition` holds, if the data find them quickly.
    pub(crate) fn selected(
        &self,
        condition: &BoundNumExpr,
        session: &StataSession,
        window: Range<usize>,
        allowed: Option<&[bool]>,
    ) -> Option<RowSelection> {
        let data = session.dataset();
        let rows = self.rows(data)?;
        if rows.count() * LARGE_PART > data.n_obs() {
            return None;
        }
        let rows = within(rows, window, allowed);
        Some(rows_where(condition, session, &rows))
    }
}

/// The rows in which `condition` holds, in `window` and with `allowed[row]`, if the data find them
/// without a look at every row.
pub(super) fn find_rows(
    session: &StataSession,
    condition: &Expr,
    window: Range<usize>,
    allowed: Option<&[bool]>,
) -> Option<RowSelection> {
    let narrowing = Narrowing::of(condition, session)?;
    if let Narrowing::Equal { values, .. } = &narrowing
        && values.len() == 1
        && matches!(condition, Expr::Binary { op, .. } if *op == BinaryOp::Eq)
    {
        return Some(within(narrowing.rows(session.dataset())?, window, allowed));
    }
    let bound = BoundNumExpr::compile(condition, session, None, false)?;
    narrowing.selected(&bound, session, window, allowed)
}

impl From<EqualRows> for RowSelection {
    fn from(rows: EqualRows) -> Self {
        match rows {
            EqualRows::Range(start, end) => Self::Range(start, end),
            EqualRows::List(rows) => Self::Indexed(rows),
        }
    }
}

/// The rows that are in any of `parts`; `None` if they are many.
fn all_of(parts: impl Iterator<Item = RowSelection>, n_obs: usize) -> Option<RowSelection> {
    let parts: Vec<RowSelection> = parts.filter(|part| !part.is_empty()).collect();
    let count: usize = parts.iter().map(RowSelection::count).sum();
    if count * LARGE_PART > n_obs {
        return None;
    }
    let mut all = Vec::with_capacity(count);
    for part in &parts {
        part.for_each_row(|row| all.push(row));
    }
    if parts.len() > 1 {
        all.sort_unstable();
        all.dedup();
    }
    Some(RowSelection::Vec(all))
}

/// Those of `rows` that are in `window` and allowed.
fn within(rows: RowSelection, window: Range<usize>, allowed: Option<&[bool]>) -> RowSelection {
    let keep = |rows: &[usize]| -> RowSelection {
        let start = rows.partition_point(|&row| row < window.start);
        let end = rows.partition_point(|&row| row < window.end);
        let rows = rows[start..end.max(start)].iter().copied();
        let allowed = rows.filter(|&row| allowed.is_none_or(|allowed| allowed[row]));
        RowSelection::Vec(allowed.collect())
    };
    let rows = match rows {
        RowSelection::Range(start, end) => {
            let (start, end) = (start.max(window.start), end.min(window.end));
            match allowed {
                None => RowSelection::Range(start, end.max(start)),
                Some(_) => keep(&(start..end).collect::<Vec<_>>()),
            }
        }
        RowSelection::Indexed(list) => {
            let rows = list.as_slice();
            let inside = |row: Option<&usize>| row.is_none_or(|row| window.contains(row));
            if allowed.is_none() && inside(rows.first()) && inside(rows.last()) {
                RowSelection::Indexed(list)
            } else {
                keep(rows)
            }
        }
        RowSelection::Vec(rows) => keep(&rows),
        rows => rows,
    };
    if rows.is_empty() {
        RowSelection::Range(0, 0)
    } else {
        rows
    }
}

/// Those of `rows` in which `condition` holds.
fn rows_where(
    condition: &BoundNumExpr,
    session: &StataSession,
    rows: &RowSelection,
) -> RowSelection {
    let context = BoundEvalCtx::from_session(session);
    let columns = condition.prepare_cols(&context);
    let mut values = [0.0; FLAT_BLOCK_LEN];
    let mut kept = Vec::with_capacity(rows.count());
    if let RowSelection::Range(start, end) = *rows {
        for start in (start..end).step_by(FLAT_BLOCK_LEN) {
            let values = &mut values[..FLAT_BLOCK_LEN.min(end - start)];
            condition.eval_block_packed_prepared(&columns, &context, start, values);
            let holds = values
                .iter()
                .enumerate()
                .filter(|(_, value)| **value != 0.0);
            kept.extend(holds.map(|(i, _)| start + i));
        }
    } else {
        let mut block = Vec::with_capacity(FLAT_BLOCK_LEN);
        let mut compute = |block: &mut Vec<usize>| {
            let values = &mut values[..block.len()];
            condition.eval_rows_packed_prepared(&columns, &context, block, values);
            let holds = block.iter().zip(values).filter(|(_, value)| **value != 0.0);
            kept.extend(holds.map(|(row, _)| *row));
            block.clear();
        };
        rows.for_each_row(|row| {
            block.push(row);
            if block.len() == FLAT_BLOCK_LEN {
                compute(&mut block);
            }
        });
        if !block.is_empty() {
            compute(&mut block);
        }
    }
    if kept.is_empty() {
        RowSelection::Range(0, 0)
    } else {
        RowSelection::Vec(kept)
    }
}
