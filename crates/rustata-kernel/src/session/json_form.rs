//! `serde(with)` helpers for values of a session that plain JSON cannot hold. The browser keeps a copy
//! of the session as JSON, and `estimates save` writes its files that way.
//!
//! What JSON can hold looks as it does without them, so older versions and this one read each
//! other's files.

use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;

use serde::de::{Deserialize, Deserializer, Error, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::ser::{Serialize, SerializeMap, Serializer};

/// NaN is `null`, which `serde_json` writes but does not read, and an infinity is a text.
struct Number(f64);

impl Serialize for Number {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.0 {
            f64::INFINITY => serializer.serialize_str("inf"),
            f64::NEG_INFINITY => serializer.serialize_str("-inf"),
            finite_or_nan => serializer.serialize_f64(finite_or_nan),
        }
    }
}

impl<'de> Deserialize<'de> for Number {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct NumberVisitor;
        impl Visitor<'_> for NumberVisitor {
            type Value = Number;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a number, null, \"inf\" or \"-inf\"")
            }

            fn visit_f64<E: Error>(self, v: f64) -> Result<Number, E> {
                Ok(Number(v))
            }

            fn visit_i64<E: Error>(self, v: i64) -> Result<Number, E> {
                Ok(Number(v as f64))
            }

            fn visit_u64<E: Error>(self, v: u64) -> Result<Number, E> {
                Ok(Number(v as f64))
            }

            fn visit_unit<E: Error>(self) -> Result<Number, E> {
                Ok(Number(f64::NAN))
            }

            fn visit_str<E: Error>(self, v: &str) -> Result<Number, E> {
                match v {
                    "inf" => Ok(Number(f64::INFINITY)),
                    "-inf" => Ok(Number(f64::NEG_INFINITY)),
                    _ => Err(E::invalid_value(serde::de::Unexpected::Str(v), &self)),
                }
            }
        }
        deserializer.deserialize_any(NumberVisitor)
    }
}

/// For a `f64`.
pub(crate) mod number {
    use super::*;

    pub(crate) fn serialize<S: Serializer>(value: &f64, serializer: S) -> Result<S::Ok, S::Error> {
        Number(*value).serialize(serializer)
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<f64, D::Error> {
        Ok(Number::deserialize(deserializer)?.0)
    }
}

/// For a `Vec<f64>`.
pub(crate) mod numbers {
    use super::*;

    pub(crate) fn serialize<S: Serializer>(
        values: &[f64],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(values.iter().map(|&v| Number(v)))
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<f64>, D::Error> {
        let values = Vec::<Number>::deserialize(deserializer)?;
        Ok(values.into_iter().map(|Number(v)| v).collect())
    }
}

/// For a `Vec<Vec<f64>>`.
pub(crate) mod number_rows {
    use super::*;

    struct Row<'a>(&'a [f64]);

    impl Serialize for Row<'_> {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            numbers::serialize(self.0, serializer)
        }
    }

    pub(crate) fn serialize<S: Serializer>(
        rows: &[Vec<f64>],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(rows.iter().map(|row| Row(row)))
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<Vec<f64>>, D::Error> {
        let rows = Vec::<Vec<Number>>::deserialize(deserializer)?;
        let row = |row: Vec<Number>| row.into_iter().map(|Number(v)| v).collect();
        Ok(rows.into_iter().map(row).collect())
    }
}

/// For a map whose keys are no texts: a list of `[key, number]`, or `{}` without entries.
pub(crate) mod number_map {
    use super::*;

    pub(crate) fn serialize<K: Serialize, S: Serializer>(
        map: &BTreeMap<K, f64>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        if map.is_empty() {
            return serializer.serialize_map(Some(0))?.end();
        }
        serializer.collect_seq(map.iter().map(|(key, &v)| (key, Number(v))))
    }

    pub(crate) fn deserialize<'de, K, D>(deserializer: D) -> Result<BTreeMap<K, f64>, D::Error>
    where
        K: Deserialize<'de> + Ord,
        D: Deserializer<'de>,
    {
        struct MapVisitor<K>(PhantomData<K>);
        impl<'de, K: Deserialize<'de> + Ord> Visitor<'de> for MapVisitor<K> {
            type Value = BTreeMap<K, f64>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a list of [key, number]")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut pairs: A) -> Result<Self::Value, A::Error> {
                let mut map = BTreeMap::new();
                while let Some((key, Number(v))) = pairs.next_element()? {
                    map.insert(key, v);
                }
                Ok(map)
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                match map.next_entry::<IgnoredAny, IgnoredAny>()? {
                    None => Ok(BTreeMap::new()),
                    Some(_) => Err(A::Error::custom("expected a list of [key, number]")),
                }
            }
        }
        deserializer.deserialize_any(MapVisitor(PhantomData))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(serde::Serialize, serde::Deserialize)]
    struct Holder {
        #[serde(with = "number")]
        one: f64,
        #[serde(with = "numbers")]
        many: Vec<f64>,
        #[serde(with = "number_rows")]
        rows: Vec<Vec<f64>>,
        #[serde(with = "number_map")]
        map: BTreeMap<(i64, String), f64>,
    }

    #[test]
    fn every_number_comes_back_with_its_bits() {
        let many = vec![
            0.0,
            -0.0,
            0.1,
            -7.0,
            f64::MIN_POSITIVE / 4.0,
            f64::MAX,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ];
        let map = many
            .iter()
            .zip(1i64..)
            .map(|(&v, i)| ((i, "a".repeat(i as usize)), v));
        for &one in &many {
            let holder = Holder {
                one,
                many: many.clone(),
                rows: vec![vec![], many.clone(), vec![one]],
                map: map.clone().collect(),
            };
            let text = serde_json::to_string(&holder).unwrap();
            let value: serde_json::Value = serde_json::from_str(&text).unwrap();
            for back in [
                serde_json::from_str::<Holder>(&text).unwrap(),
                serde_json::from_value(value).unwrap(),
            ] {
                assert_eq!(back.one.to_bits(), one.to_bits());
                let bits = |values: &[f64]| values.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
                assert_eq!(bits(&back.many), bits(&many));
                let rows = back.rows.iter().map(|row| bits(row)).collect::<Vec<_>>();
                assert_eq!(rows, [vec![], bits(&many), vec![one.to_bits()]]);
                assert!(back.map.keys().eq(holder.map.keys()));
                assert_eq!(
                    bits(&back.map.into_values().collect::<Vec<_>>()),
                    bits(&many)
                );
            }
        }
    }

    #[test]
    fn what_json_can_hold_looks_as_without_helpers() {
        let (one, many) = (0.1, vec![-0.0, 2.0, 1e-7, f64::NAN]);
        let rows = vec![many.clone(), vec![]];
        let text = format!(
            r#"{{"one":{},"many":{},"rows":{},"map":{}}}"#,
            serde_json::to_string(&one).unwrap(),
            serde_json::to_string(&many).unwrap(),
            serde_json::to_string(&rows).unwrap(),
            serde_json::to_string(&BTreeMap::<String, f64>::new()).unwrap(),
        );
        let map = BTreeMap::new();
        let holder = Holder {
            one,
            many,
            rows,
            map,
        };
        assert_eq!(serde_json::to_string(&holder).unwrap(), text);
    }

    #[test]
    fn older_text_is_read_and_other_text_is_not() {
        let read = |one: &str, many: &str, map: &str| {
            let text = format!(r#"{{"one":{one},"many":{many},"rows":[{many}],"map":{map}}}"#);
            serde_json::from_str::<Holder>(&text)
        };
        let old = read("3", "[1.5,-2,null]", "{}").unwrap();
        assert_eq!((old.one, old.many[1], old.map.len()), (3.0, -2.0, 0));
        assert!(old.many[2].is_nan() && old.rows[0][2].is_nan());
        assert!(read("\"x\"", "[]", "[]").is_err());
        assert!(read("true", "[]", "[]").is_err());
        assert!(read("1", "{}", "[]").is_err());
        assert!(read("1", "[]", r#"{"a":1}"#).is_err());
        assert!(read("1", "[]", "[[[1],2]]").is_err());
    }
}
