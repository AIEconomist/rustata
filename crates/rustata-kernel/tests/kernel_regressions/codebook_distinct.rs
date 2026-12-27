//! `codebook` counts distinct values.

use rustata_kernel::{
    ColumnData, PackedDouble, StataMissing, StataSession, StataVariable, StrLValue,
};

/// The `unique values` line of `codebook <args>`.
fn counts(session: &mut StataSession, args: &str) -> String {
    session.clear_output();
    session.run_script(&format!("codebook {args}\n")).unwrap();
    let line = session.output().lines().nth(1).expect("a count line");
    line.trim().to_string()
}

#[test]
fn codebook_tells_neighbouring_doubles_and_binary_text_apart() {
    let mut s = StataSession::new(".");
    s.run_script("set obs 6\n").unwrap();
    let doubles = [
        PackedDouble::finite(0.0),
        PackedDouble::finite(-0.0),
        PackedDouble::finite(0.0),
        PackedDouble::finite(f64::from_bits(1.0_f64.to_bits() + 1)),
        PackedDouble::finite(1.0),
        PackedDouble::missing(StataMissing::A),
    ];
    let text = |t: &str| StrLValue::Text(t.to_string());
    let longs = vec![
        text("ab"),
        StrLValue::Binary(b"ab".to_vec()),
        text("ab"),
        text(""),
        text("AB"),
        text("ab "),
    ];
    for (name, data) in [
        ("x", ColumnData::Double(doubles.into_iter().collect())),
        ("l", ColumnData::StrL(longs)),
        (
            "s",
            ColumnData::fixed_strings(4, ["ab", "ab", "", "é", "ab ", "AB"]),
        ),
    ] {
        s.dataset_mut()
            .add_variable(StataVariable::new(name, data))
            .unwrap();
    }
    // `-0` is `0`.
    assert_eq!(counts(&mut s, "x"), "unique values: 3    missing .: 1/6");
    assert_eq!(counts(&mut s, "l"), "unique values: 5    missing .: 0/6");
    assert_eq!(counts(&mut s, "s"), "unique values: 5    missing .: 0/6");
    // Only the rows of the sample count.
    assert_eq!(
        counts(&mut s, "x in 3/6"),
        "unique values: 3    missing .: 1/4"
    );
}

/// A million different values in random order take a moment. Inserting each one into a sorted
/// list, as `codebook` once did, moves terabytes.
#[test]
fn codebook_of_an_all_distinct_column_is_not_quadratic() {
    let mut s = StataSession::new(".");
    s.run_script(
        "set seed 1\nset obs 1000000\ngen double x = runiform()\nreplace x = .b in 1/10\n",
    )
    .unwrap();
    assert_eq!(
        counts(&mut s, "x"),
        "unique values: 999990    missing .: 10/1000000"
    );
}
