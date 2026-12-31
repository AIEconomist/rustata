//! What a variable is where a command needs one value and there are no observations, as in
//! `` forvalues i = 1/`=y' ``.
//!
//! Black-box Stata 19.5 reads the first row all the same, and finds what is left there:
//! - 0, or `""` for text, in data that never had a row (`set obs 0`, then `generate y = 30`);
//! - after `drop` or `keep`, the first row as it was before: with y = 31, 32, 33, `drop if y > 0`
//!   leaves `` `=y' `` at 31, and `keep in 2` before it at 32;
//! - after a `use ... if` that keeps nothing, the last row of the file.
//!
//! `y[1]` is missing in all of them. Where Stata finds what its memory happened to hold, a variable
//! is missing here: made after the rows went; dropped, moved or changed in type since then, with
//! every variable behind it; and after `merge, keep()`, `joinby` and `sample 0`. Stata does not
//! survive reading a `strL` whose rows are gone.

use std::sync::Arc;

use super::{StataDataset, StataNum, StataStorageType, StataValue, StataVariable};
use crate::session::StataMissing;

#[derive(Debug, Clone, PartialEq)]
struct Cell {
    name: String,
    storage_type: StataStorageType,
    value: StataValue,
}

/// The row that was left when the data lost all of theirs, in the order of its variables; nothing
/// in data that never had one. Two data sets are equal whatever they had before.
#[derive(Debug, Clone, Default)]
pub(crate) struct FormerRow(Option<Arc<Vec<Cell>>>);

impl PartialEq for FormerRow {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl FormerRow {
    /// Row `row` of `data`.
    pub(super) fn of(data: &StataDataset, row: usize) -> Self {
        let cells = data.variables().iter().map_while(|var| {
            Some(Cell {
                name: var.name.to_string(),
                storage_type: var.storage_type(),
                value: var.data().get(row)?,
            })
        });
        Self(Some(Arc::new(cells.collect())))
    }

    /// The last row of `data`, if they have one.
    pub(crate) fn last_of(data: &StataDataset) -> Self {
        let last = data.n_obs().checked_sub(1);
        last.map(|row| Self::of(data, row)).unwrap_or_default()
    }

    pub(super) fn is_the_same(&self, other: &Self) -> bool {
        self.0 == other.0
    }

    fn position(&self, name: &str) -> Option<usize> {
        self.0.as_ref()?.iter().position(|cell| cell.name == name)
    }

    pub(super) fn rename(&mut self, old: &str, new: &str) {
        if let Some(at) = self.position(old)
            && let Some(cells) = &mut self.0
        {
            Arc::make_mut(cells)[at].name = new.to_string();
        }
    }

    /// The variable `name` is dropped: those behind it move to other places in memory.
    pub(super) fn remove(&mut self, name: &str) {
        if let Some(at) = self.position(name)
            && let Some(cells) = &mut self.0
        {
            Arc::make_mut(cells).truncate(at);
        }
    }
}

impl StataDataset {
    /// The value of `var`, one of these variables, where the first row counts and there is none.
    pub(crate) fn value_without_rows(&self, var: &StataVariable) -> StataValue {
        let is_numeric = var.storage_type().is_numeric();
        let Some(cells) = &self.former_row.0 else {
            return if is_numeric {
                StataValue::Numeric(StataNum::Finite(0.0))
            } else {
                StataValue::Str(String::new())
            };
        };
        // Its place in memory follows from the types of the variables up to it.
        let mut in_place = (self.variables().iter().zip(cells.iter()))
            .take_while(|(v, cell)| v.name == cell.name && v.storage_type() == cell.storage_type);
        match in_place.find(|(v, _)| v.name == var.name) {
            Some((_, cell)) if !matches!(cell.value, StataValue::StrL(_)) => cell.value.clone(),
            None if is_numeric => StataValue::Numeric(StataNum::Missing(StataMissing::Dot)),
            _ => StataValue::Str(String::new()),
        }
    }

    pub(crate) fn former_row(&self) -> FormerRow {
        self.former_row.clone()
    }

    /// Let `row` be what is left of the rows that are gone.
    pub(crate) fn set_former_row(&mut self, row: FormerRow) {
        self.former_row = row;
    }

    /// It is unknown what is left of the rows: every variable is missing, not 0.
    pub(crate) fn forget_former_row(&mut self) {
        self.former_row = FormerRow(Some(Arc::default()));
    }
}
