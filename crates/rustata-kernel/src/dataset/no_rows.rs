//! What a variable is where a command needs one value and there are no observations, as in
//! `` forvalues i = 1/`=y' ``.
//!
//! Black-box Stata 19.5 reads the first row all the same, and finds what is left there:
//! - 0, or `""` for text, in data that never had a row (`set obs 0`, then `generate y = 30`);
//! - after `drop` or `keep`, the first row as it was before: with y = 31, 32, 33, `drop if y > 0`
//!   leaves `` `=y' `` at 31, and `keep in 2` before it at 32;
//! - after a `use ... if` that keeps nothing, the last row of the file.
//!
//! `y[1]` is missing in all of them. A variable made after the rows went holds whatever its memory
//! held before; it is missing here, and so is every variable after `merge, keep()`, `joinby` and
//! `sample 0`, where Stata has a row of its own choice. Stata does not survive reading a `strL`
//! whose rows are gone.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::{StataDataset, StataNum, StataValue, StataVariable};
use crate::session::StataMissing;

/// The row that was left when the data lost all of theirs, by variable; nothing in data that never
/// had one. Two data sets are equal whatever they had before.
#[derive(Debug, Clone, Default)]
pub(crate) struct FormerRow(Option<Arc<BTreeMap<String, StataValue>>>);

impl PartialEq for FormerRow {
    fn eq(&self, _other: &Self) -> bool {
        true
    }
}

impl FormerRow {
    /// Row `row` of `data`.
    pub(super) fn of(data: &StataDataset, row: usize) -> Self {
        let cells = data.variables().iter().filter_map(|var| {
            let value = var.data().get(row)?;
            Some((var.name.to_string(), value))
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

    pub(super) fn rename(&mut self, old: &str, new: &str) {
        if let Some(cells) = &mut self.0
            && let Some(value) = Arc::make_mut(cells).remove(old)
        {
            Arc::make_mut(cells).insert(new.to_string(), value);
        }
    }

    pub(super) fn forget(&mut self, name: &str) {
        if let Some(cells) = &mut self.0 {
            Arc::make_mut(cells).remove(name);
        }
    }
}

impl StataDataset {
    /// The value of `var`, one of these variables, where the first row counts and there is none.
    pub(crate) fn value_without_rows(&self, var: &StataVariable) -> StataValue {
        let is_numeric = var.storage_type().is_numeric();
        match &self.former_row.0 {
            None if is_numeric => StataValue::Numeric(StataNum::Finite(0.0)),
            Some(cells) => match cells.get(&*var.name) {
                Some(value) if !matches!(value, StataValue::StrL(_)) => value.clone(),
                None if is_numeric => StataValue::Numeric(StataNum::Missing(StataMissing::Dot)),
                _ => StataValue::Str(String::new()),
            },
            None => StataValue::Str(String::new()),
        }
    }

    /// These rows went in a way that does not tell what is left of them (`merge, keep(match)`): a
    /// variable is missing then, not 0.
    pub(crate) fn note_unknown_former_row(&mut self) {
        self.former_row.0.get_or_insert_default();
    }

    /// Let `row` be what is left of the rows that are gone.
    pub(crate) fn set_former_row(&mut self, row: FormerRow) {
        self.former_row = row;
    }
}
