//! Shared by the parity suites: the names a test compares, read from its do-file.

use rustata_stata_test::scalar_key;

/// Every `scalar NAME = ...` (optionally `capture`d) the script defines, as `scalar(NAME)` keys.
/// What is not a name (nothing, a macro, `define x`, `1a`) is left out.
pub fn script_scalars(script: &str) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for line in script.lines() {
        let line = line.trim();
        let line = line.strip_prefix("capture ").unwrap_or(line);
        let Some((name, _)) = line
            .strip_prefix("scalar ")
            .and_then(|rest| rest.split_once('='))
        else {
            continue;
        };
        let name = name.trim();
        let key = scalar_key::scalar(name);
        let is_name = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if is_name && !keys.contains(&key) {
            keys.push(key);
        }
    }
    keys
}

/// `keys`, once there are exactly `count` of them: without the count, deleting a `scalar` line and
/// recording again would drop a comparison unnoticed.
#[track_caller]
pub fn counted(count: usize, keys: Vec<String>) -> Vec<String> {
    assert_eq!(
        keys.len(),
        count,
        "the do-file defines another number of scalars than this test expects: {keys:?}"
    );
    keys
}
