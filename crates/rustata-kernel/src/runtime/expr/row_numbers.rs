//! The numbers of an expression for commands that ask row by row.

use super::{BoundEvalCtx, BoundNumExpr, Expr, eval_expr};
use crate::dataset::{ColumnData, StataNum};
use crate::session::{SessionError, StataMissing, StataSession};

/// The numbers of an expression in the rows of a sample, in any order. All are computed at once
/// where that can neither fail nor draw random numbers.
pub(crate) enum RowNumbers<'a> {
    /// The expression is a numeric variable.
    Column(&'a ColumnData),
    /// One number for each row of the data.
    All(Vec<StataNum>),
    OneByOne(&'a Expr, &'a StataSession),
}

impl<'a> RowNumbers<'a> {
    /// `sample` has a mark for each row of the data; only marked rows may be asked for.
    pub(crate) fn new(session: &'a StataSession, expr: &'a Expr, sample: Option<&[bool]>) -> Self {
        let Some(bound) = BoundNumExpr::compile(expr, session, None, false) else {
            return Self::OneByOne(expr, session);
        };
        if let BoundNumExpr::Col(place) = bound {
            return Self::Column(session.dataset().variables()[place].data());
        }
        let ctx = BoundEvalCtx::from_session(session);
        Self::All(bound.eval_pure_vec(&ctx, sample, session.processors()))
    }

    #[inline]
    pub(crate) fn at(&self, row: usize) -> Result<StataNum, SessionError> {
        match self {
            Self::Column(column) => Ok(column
                .get_num(row)
                .unwrap_or(StataNum::Missing(StataMissing::Dot))),
            Self::All(numbers) => Ok(numbers[row]),
            Self::OneByOne(expr, session) => eval_expr(expr, session, Some(row))?.as_num(),
        }
    }
}
