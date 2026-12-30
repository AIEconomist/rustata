//! Labels, characteristics and stored samples on their way from one data set into another.
//!
//! `append`, `merge` and others build a new data set that keeps most of these. The types here
//! share them with the data set they come from (see [`Shared`]), so that taking them over costs
//! only what a command adds.

use std::collections::{BTreeMap, BTreeSet};

use super::Shared;

/// The value labels of a data set.
#[derive(Debug, Clone, Default)]
pub(crate) struct ValueLabels {
    pub(super) texts: Shared<BTreeMap<String, BTreeMap<i32, String>>>,
    /// The bytes of texts that are not UTF-8.
    pub(super) raw_bytes: Shared<BTreeMap<String, BTreeMap<i32, Vec<u8>>>>,
}

impl ValueLabels {
    pub(crate) fn contains(&self, name: &str) -> bool {
        self.texts.contains_key(name)
    }

    /// Adds the labels of `other` whose names are free.
    pub(crate) fn add_missing(&mut self, other: &Self) {
        for (name, texts) in other.texts.iter() {
            if self.contains(name) {
                continue;
            }
            self.define(name, texts.clone());
            if let Some(raw_bytes) = other.raw_bytes.get(name) {
                self.raw_bytes.insert(name.clone(), raw_bytes.clone());
            }
        }
    }

    /// Defines the label `name`, in place of one that is there.
    pub(crate) fn define(&mut self, name: &str, texts: BTreeMap<i32, String>) {
        self.raw_bytes.remove(name);
        self.texts.insert(name.to_string(), texts);
    }
}

/// The target of a characteristic (`_dta` or a variable) and its name.
type CharacteristicKey = (String, String);

/// The names and values of what `characteristics` has for `target`, in the order of their names.
pub(crate) fn of_target<'a, V>(
    characteristics: &'a BTreeMap<CharacteristicKey, V>,
    target: &str,
) -> impl Iterator<Item = (&'a str, &'a V)> {
    let from_target = if characteristics.is_empty() {
        characteristics.range(..)
    } else {
        characteristics.range((target.to_string(), String::new())..)
    };
    from_target
        .take_while(move |((of, _), _)| of == target)
        .map(|((_, name), value)| (name.as_str(), value))
}

/// The characteristics of a data set and its variables.
#[derive(Debug, Clone, Default)]
pub(crate) struct Characteristics {
    pub(super) texts: Shared<BTreeMap<CharacteristicKey, String>>,
    /// The bytes of texts that are not UTF-8.
    pub(super) raw_bytes: Shared<BTreeMap<CharacteristicKey, Vec<u8>>>,
}

impl Characteristics {
    /// The bytes of the characteristic `key` with this text.
    fn bytes<'a>(&'a self, key: &CharacteristicKey, text: &'a str) -> &'a [u8] {
        self.raw_bytes
            .get(key)
            .map_or(text.as_bytes(), Vec::as_slice)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&CharacteristicKey, &[u8])> {
        let texts = self.texts.iter();
        texts.map(|(key, text)| (key, self.bytes(key, text)))
    }

    /// The names and bytes of what `target` has.
    pub(crate) fn of_target(&self, target: &str) -> impl Iterator<Item = (&str, &[u8])> {
        let texts = of_target(&self.texts, target);
        let key = (target.to_string(), String::new());
        texts.map(move |(name, text)| {
            if self.raw_bytes.is_empty() {
                return (name, text.as_bytes());
            }
            let key = (key.0.clone(), name.to_string());
            (name, self.bytes(&key, text))
        })
    }

    pub(crate) fn contains(&self, key: &CharacteristicKey) -> bool {
        self.texts.contains_key(key)
    }

    /// Sets the characteristic `key`; one without a text does not exist.
    pub(crate) fn set(&mut self, key: CharacteristicKey, raw: Vec<u8>) {
        self.raw_bytes.remove(&key);
        if raw.is_empty() {
            self.texts.remove(&key);
            return;
        }
        let text = String::from_utf8(raw).unwrap_or_else(|err| {
            let raw = err.into_bytes();
            let text = String::from_utf8_lossy(&raw).into_owned();
            self.raw_bytes.insert(key.clone(), raw);
            text
        });
        self.texts.insert(key, text);
    }

    /// Drops the characteristics of the targets that `keep` does not want.
    pub(crate) fn keep_targets(&mut self, mut keep: impl FnMut(&str) -> bool) {
        let mut dropped: BTreeSet<String> = BTreeSet::new();
        let mut last = None;
        for (target, _) in self.texts.keys() {
            // Those of one target follow each other.
            if last != Some(target) && !keep(target) {
                dropped.insert(target.clone());
            }
            last = Some(target);
        }
        if !dropped.is_empty() {
            let kept = self.texts.iter();
            let kept = kept.filter(|((target, _), _)| !dropped.contains(target));
            let kept = kept.map(|(key, text)| (key.clone(), text.clone()));
            self.texts = Shared::from(kept.collect::<BTreeMap<_, _>>());
        }
        // Bytes without a text belong to nothing any more, whoever dropped the text.
        let texts = &self.texts;
        if self.raw_bytes.keys().any(|key| !texts.contains_key(key)) {
            self.raw_bytes.retain(|key, _| texts.contains_key(key));
        }
    }
}

impl From<BTreeMap<CharacteristicKey, Vec<u8>>> for Characteristics {
    fn from(entries: BTreeMap<CharacteristicKey, Vec<u8>>) -> Self {
        let mut characteristics = Self::default();
        for (key, raw) in entries {
            characteristics.set(key, raw);
        }
        characteristics
    }
}

/// The estimation samples of stored models: marks of the rows for each name.
#[derive(Debug, Clone, Default)]
pub(crate) struct StoredSamples {
    pub(super) in_sample: Shared<BTreeMap<String, Vec<bool>>>,
    /// Marks of the rows that are neither in nor out, where a sample has such rows.
    pub(super) missing: Shared<BTreeMap<String, Vec<bool>>>,
}

impl StoredSamples {
    /// The samples for a data set with the rows `rows` of this one; a row without a source is
    /// neither in nor out.
    pub(crate) fn pick(&self, rows: &[Option<usize>]) -> Self {
        let pick = |mask: &[bool], new_row: bool| -> Vec<bool> {
            rows.iter()
                .map(|row| row.map_or(new_row, |row| mask[row]))
                .collect()
        };
        let any_new = rows.iter().any(Option::is_none);
        let mut picked = Self::default();
        for (name, mask) in self.in_sample.iter() {
            picked.in_sample.insert(name.clone(), pick(mask, false));
            let missing = match self.missing.get(name) {
                Some(missing) => pick(missing, true),
                None if any_new => rows.iter().map(Option::is_none).collect(),
                None => continue,
            };
            if missing.contains(&true) {
                picked.missing.insert(name.clone(), missing);
            }
        }
        picked
    }

    /// Follows a data set of `old_n` rows that grows to `new_n`; the new rows are neither in nor
    /// out.
    pub(crate) fn add_rows(&mut self, old_n: usize, new_n: usize) {
        if self.in_sample.is_empty() || old_n == new_n {
            return;
        }
        for (name, mask) in self.in_sample.iter_mut() {
            mask.resize(new_n, false);
            let missing = self.missing.entry(name.clone());
            let missing = missing.or_insert_with(|| vec![false; old_n]);
            missing.resize(new_n, true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_leave_with_their_text() {
        let key = |target: &str| (target.to_string(), "note1".to_string());
        let not_utf8 = b"caf\xe9".to_vec();
        let mut chars = Characteristics::default();
        for target in ["x", "y", "z"] {
            chars.set(key(target), not_utf8.clone());
        }
        // Someone else took the text of `x` away.
        chars.texts.remove(&key("x"));
        let before = chars.clone();
        chars.keep_targets(|target| target != "z");
        assert_eq!(chars.raw_bytes.keys().collect::<Vec<_>>(), [&key("y")]);
        assert_eq!(
            chars.iter().collect::<Vec<_>>(),
            [(&key("y"), &not_utf8[..])]
        );
        assert_eq!(before.raw_bytes.len(), 3);
        // Nothing to drop: both stay shared.
        let same = chars.clone();
        chars.keep_targets(|_| true);
        assert!(chars.texts.is_shared_with(&same.texts));
        assert!(chars.raw_bytes.is_shared_with(&same.raw_bytes));
    }
}
