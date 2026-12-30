//! The parts of a session that repetitions of a program on several threads may not use, or not
//! change: see [`super::watch`].
//!
//! These types note by themselves when somebody does. So whoever reads or changes such a part, now
//! or in a function that is yet to be written, need not think of it.

use std::cell::Cell;
use std::ops::{Deref, DerefMut};

/// A part that only the session itself has. A copy for repetitions goes without it, so none of them
/// may even look.
#[derive(Debug)]
pub struct Kept<T> {
    value: T,
    touched: Cell<bool>,
}

/// A part that repetitions may read, but not change.
#[derive(Debug, Clone)]
pub struct Fixed<T> {
    value: T,
    touched: Cell<bool>,
}

impl<T> Deref for Kept<T> {
    type Target = T;

    fn deref(&self) -> &T {
        self.touched.set(true);
        &self.value
    }
}

impl<T> DerefMut for Kept<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.touched.set(true);
        &mut self.value
    }
}

// Whoever has a clone can look at it without a note here.
impl<T: Clone> Clone for Kept<T> {
    fn clone(&self) -> Self {
        (**self).clone().into()
    }
}

impl<T> Deref for Fixed<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.value
    }
}

impl<T> DerefMut for Fixed<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.touched.set(true);
        &mut self.value
    }
}

// A new part takes the place of an old one, which changes the session.
impl<T> From<T> for Kept<T> {
    fn from(value: T) -> Self {
        let touched = Cell::new(true);
        Self { value, touched }
    }
}

impl<T> From<T> for Fixed<T> {
    fn from(value: T) -> Self {
        let touched = Cell::new(true);
        Self { value, touched }
    }
}

impl<T: Default> Default for Kept<T> {
    fn default() -> Self {
        T::default().into()
    }
}

impl<T: Default> Default for Fixed<T> {
    fn default() -> Self {
        T::default().into()
    }
}

/// What [`super::watch`] asks both types.
pub(super) trait Held {
    fn touched(&self) -> &Cell<bool>;

    /// Whether anybody has used the part in a way that repetitions may not.
    fn was_touched(&self) -> bool {
        self.touched().get()
    }

    fn note(&self, touched: bool) {
        self.touched().set(touched);
    }
}

impl<T> Held for Kept<T> {
    fn touched(&self) -> &Cell<bool> {
        &self.touched
    }
}

impl<T> Held for Fixed<T> {
    fn touched(&self) -> &Cell<bool> {
        &self.touched
    }
}

impl<T> Kept<T> {
    /// The part, for [`super::watch`].
    pub(super) const fn unnoted_mut(&mut self) -> &mut T {
        &mut self.value
    }
}

#[cfg(test)]
mod tests {
    use super::{Fixed, Held, Kept};

    #[test]
    fn whoever_uses_a_part_is_noted() {
        let mut kept = Kept::from(vec![1]);
        let mut fixed = Fixed::from(vec![1]);
        let uses: [fn(&mut Kept<Vec<i32>>); 6] = [
            |part| _ = part.len(),
            |part| _ = part.clone(),
            |part| part.push(2),
            |part| **part = Vec::new(),
            |part| *part = Kept::default(),
            |part| _ = std::mem::take(part),
        ];
        for (i, uses) in uses.iter().enumerate() {
            kept.note(false);
            uses(&mut kept);
            assert!(kept.was_touched(), "{i}");
        }
        let changes: [fn(&mut Fixed<Vec<i32>>); 4] = [
            |part| part.push(2),
            |part| **part = Vec::new(),
            |part| *part = Fixed::default(),
            |part| _ = std::mem::take(part),
        ];
        for (i, changes) in changes.iter().enumerate() {
            fixed.note(false);
            assert!(fixed.is_empty() || !fixed.clone().is_empty());
            assert!(!fixed.was_touched());
            changes(&mut fixed);
            assert!(fixed.was_touched(), "{i}");
        }
    }
}
