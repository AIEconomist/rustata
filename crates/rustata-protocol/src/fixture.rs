//! Versioned wire-fixture support shared by protocol tests and transports.
//!
//! Fixture expectations are JSON values matched structurally against actual values:
//! - objects must have exactly the same keys (no missing, no extra);
//! - arrays must have the same length and match element-wise;
//! - numbers match within a relative tolerance of `1e-9` (absolute `1e-12` near zero);
//! - the sentinel strings `"$any"`, `"$number"`, `"$string"`, `"$bool"`, `"$array"`,
//!   `"$object"`, `"$null"` and `"$nonempty_string"` match by kind;
//! - a string starting with `"$contains:"` matches any string containing the remainder.

use serde_json::Value;

/// Relative tolerance for numeric comparisons.
pub const NUMERIC_TOLERANCE: f64 = 1e-9;

fn numbers_match(expected: f64, actual: f64) -> bool {
    if expected == actual {
        return true;
    }
    let scale = expected.abs().max(actual.abs());
    (expected - actual).abs() <= (NUMERIC_TOLERANCE * scale).max(1e-12)
}

fn sentinel_match(sentinel: &str, actual: &Value) -> Option<bool> {
    if let Some(needle) = sentinel.strip_prefix("$contains:") {
        return Some(actual.as_str().is_some_and(|text| text.contains(needle)));
    }
    Some(match sentinel {
        "$any" => true,
        "$number" => actual.is_number(),
        "$string" => actual.is_string(),
        "$nonempty_string" => actual.as_str().is_some_and(|text| !text.is_empty()),
        "$bool" => actual.is_boolean(),
        "$array" => actual.is_array(),
        "$object" => actual.is_object(),
        "$null" => actual.is_null(),
        _ => return None,
    })
}

/// Match `actual` against `expected`, returning the first mismatch with its JSON path.
pub fn match_value(expected: &Value, actual: &Value) -> Result<(), String> {
    match_at("$", expected, actual)
}

fn match_at(path: &str, expected: &Value, actual: &Value) -> Result<(), String> {
    let mismatch = || {
        Err(format!(
            "{path}: expected {}, got {}",
            short(expected),
            short(actual)
        ))
    };
    match expected {
        Value::String(text) if text.starts_with('$') => match sentinel_match(text, actual) {
            Some(true) => Ok(()),
            Some(false) => mismatch(),
            None => {
                if actual.as_str() == Some(text) {
                    Ok(())
                } else {
                    mismatch()
                }
            }
        },
        Value::Number(number) => match (number.as_f64(), actual.as_f64()) {
            (Some(e), Some(a)) if numbers_match(e, a) => Ok(()),
            _ => mismatch(),
        },
        Value::Array(items) => {
            let Some(actual_items) = actual.as_array() else {
                return mismatch();
            };
            if items.len() != actual_items.len() {
                return Err(format!(
                    "{path}: expected {} elements, got {} ({})",
                    items.len(),
                    actual_items.len(),
                    short(actual)
                ));
            }
            items
                .iter()
                .zip(actual_items)
                .enumerate()
                .try_for_each(|(i, (e, a))| match_at(&format!("{path}[{i}]"), e, a))
        }
        Value::Object(fields) => {
            let Some(actual_fields) = actual.as_object() else {
                return mismatch();
            };
            if let Some(extra) = actual_fields.keys().find(|key| !fields.contains_key(*key)) {
                return Err(format!(
                    "{path}: unexpected key {extra:?} in {}",
                    short(actual)
                ));
            }
            fields
                .iter()
                .try_for_each(|(key, e)| match actual_fields.get(key) {
                    Some(a) => match_at(&format!("{path}.{key}"), e, a),
                    None => Err(format!("{path}: missing key {key:?} in {}", short(actual))),
                })
        }
        _ => {
            if expected == actual {
                Ok(())
            } else {
                mismatch()
            }
        }
    }
}

fn short(value: &Value) -> String {
    let text = value.to_string();
    if text.len() > 400 {
        let mut cut = 400;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        format!("{}...", &text[..cut])
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn exact_keys_and_sentinels() {
        assert!(match_value(&json!({"a": 1, "b": "$any"}), &json!({"a": 1.0, "b": [1]})).is_ok());
        assert!(match_value(&json!({"a": 1}), &json!({"a": 1, "b": 2})).is_err());
        assert!(match_value(&json!({"a": 1, "b": 2}), &json!({"a": 1})).is_err());
        assert!(match_value(&json!("$number"), &json!("x")).is_err());
        assert!(match_value(&json!("$contains:lo w"), &json!("hello world")).is_ok());
        assert!(match_value(&json!(0.1), &json!(0.1 + 1e-15)).is_ok());
        assert!(match_value(&json!(0.1), &json!(0.1001)).is_err());
        assert!(match_value(&json!([1, 2]), &json!([1])).is_err());
        assert!(match_value(&json!("$literal"), &json!("$literal")).is_ok());
    }
}
