use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::io::Cursor;

use dta::stata::dta::byte_order::ByteOrder;
use dta::stata::dta::dta_writer::DtaWriter;
use dta::stata::dta::header::Header;
use dta::stata::dta::release::Release;
use dta::stata::dta::schema::Schema;
use dta::stata::dta::value::Value;
use dta::stata::dta::variable::Variable;
use dta::stata::dta::variable_type::VariableType;
use rustata_kernel::{
    CHAR_TARGET_DTA, CHAR_TS_PANEL, CHAR_TS_VAR, ColumnData, FixedStrColumn, MAX_STATA_BYTE,
    MAX_STATA_DOUBLE, MAX_STATA_FLOAT, MAX_STATA_INT, MAX_STATA_LONG, MIN_STATA_BYTE,
    MIN_STATA_INT, MIN_STATA_LONG, PackedByte, PackedCol, PackedDouble, PackedFloat, PackedInt,
    PackedLong, StataDataset, StataMissing, StataNum, StataSession, StataStorageType, StataValue,
    StataVariable, StrLValue, TypedNum, read_dta, write_dta, write_dta_checked,
};
use tempfile::TempDir;

#[test]
fn numeric_storage_coercion_overflow_and_float_rounding_match_stata() {
    // Byte: -127..=100, fractional truncation toward zero, out-of-range -> `.`, missing tags preserved.
    assert_eq!(StataNum::Finite(1.9).to_byte(), TypedNum::Finite(1));
    assert_eq!(StataNum::Finite(-1.9).to_byte(), TypedNum::Finite(-1));
    assert_eq!(
        StataNum::Finite(f64::from(MIN_STATA_BYTE)).to_byte(),
        TypedNum::Finite(MIN_STATA_BYTE)
    );
    assert_eq!(
        StataNum::Finite(f64::from(MAX_STATA_BYTE)).to_byte(),
        TypedNum::Finite(MAX_STATA_BYTE)
    );
    assert_eq!(
        StataNum::Finite(101.0).to_byte(),
        TypedNum::Missing(StataMissing::Dot)
    );
    assert_eq!(
        StataNum::Finite(-128.0).to_byte(),
        TypedNum::Missing(StataMissing::Dot)
    );
    assert_eq!(
        StataNum::Missing(StataMissing::M).to_byte(),
        TypedNum::Missing(StataMissing::M)
    );

    // Int: -32767..=32740.
    assert_eq!(
        StataNum::Finite(f64::from(MIN_STATA_INT)).to_int(),
        TypedNum::Finite(MIN_STATA_INT)
    );
    assert_eq!(
        StataNum::Finite(f64::from(MAX_STATA_INT)).to_int(),
        TypedNum::Finite(MAX_STATA_INT)
    );
    assert_eq!(
        StataNum::Finite(32_741.0).to_int(),
        TypedNum::Missing(StataMissing::Dot)
    );
    assert_eq!(
        StataNum::Finite(-32_768.0).to_int(),
        TypedNum::Missing(StataMissing::Dot)
    );
    assert_eq!(
        StataNum::Missing(StataMissing::A).to_int(),
        TypedNum::Missing(StataMissing::A)
    );

    // Long: -2147483647..=2147483620.
    assert_eq!(
        StataNum::Finite(f64::from(MIN_STATA_LONG)).to_long(),
        TypedNum::Finite(MIN_STATA_LONG)
    );
    assert_eq!(
        StataNum::Finite(f64::from(MAX_STATA_LONG)).to_long(),
        TypedNum::Finite(MAX_STATA_LONG)
    );
    assert_eq!(
        StataNum::Finite(f64::from(MAX_STATA_LONG) + 1.0).to_long(),
        TypedNum::Missing(StataMissing::Dot)
    );
    assert_eq!(
        StataNum::Finite(f64::from(i32::MIN)).to_long(),
        TypedNum::Missing(StataMissing::Dot)
    );

    // Float: rounds to f32 precision and overflows above MAX_STATA_FLOAT to `.`.
    let high_prec = 1.0_f64 / 3.0_f64;
    let rounded = StataNum::Finite(high_prec).to_float();
    assert_eq!(rounded, TypedNum::Finite(high_prec as f32));
    assert_ne!(f64::from(high_prec as f32), high_prec);
    assert_eq!(
        StataNum::Finite(f64::from(MAX_STATA_FLOAT)).to_float(),
        TypedNum::Finite(MAX_STATA_FLOAT)
    );
    assert_eq!(
        StataNum::Finite(2.0e38).to_float(),
        TypedNum::Missing(StataMissing::Dot)
    );
    assert_eq!(
        StataNum::Finite(-2.0e38).to_float(),
        TypedNum::Missing(StataMissing::Dot)
    );
    assert_eq!(
        StataNum::Missing(StataMissing::Z).to_float(),
        TypedNum::Missing(StataMissing::Z)
    );

    // Double: overflows above MAX_STATA_DOUBLE to `.`.
    assert_eq!(
        StataNum::Finite(MAX_STATA_DOUBLE).to_double(),
        TypedNum::Finite(MAX_STATA_DOUBLE)
    );
    assert_eq!(
        StataNum::Finite(1.0e308).to_double(),
        TypedNum::Missing(StataMissing::Dot)
    );
    assert_eq!(
        StataNum::from_f64(f64::NAN),
        StataNum::Missing(StataMissing::Dot)
    );
    assert_eq!(
        StataNum::from_f64(f64::INFINITY),
        StataNum::Missing(StataMissing::Dot)
    );
}

// Good test, 2026-12-10: a change to number-times-string arithmetic broke other type rules.
#[test]
fn total_numeric_order_arithmetic_missing_propagation_and_type_mismatch_rc_109() {
    // Total numeric order: finite < . < .a < .b < ... < .z.
    let chain = [
        StataNum::Finite(-1e9),
        StataNum::Finite(-0.0),
        StataNum::Finite(0.0),
        StataNum::Finite(1e9),
        StataNum::Missing(StataMissing::Dot),
        StataNum::Missing(StataMissing::A),
        StataNum::Missing(StataMissing::B),
        StataNum::Missing(StataMissing::M),
        StataNum::Missing(StataMissing::Z),
    ];
    assert_eq!(chain[1].cmp_stata(chain[2]), Ordering::Equal);
    assert_eq!(chain[0].cmp_stata(chain[1]), Ordering::Less);
    for pair in chain[2..].windows(2) {
        assert_eq!(
            pair[0].cmp_stata(pair[1]),
            Ordering::Less,
            "expected {:?} < {:?}",
            pair[0],
            pair[1]
        );
    }

    // Arithmetic missing propagation and division by zero -> `.`.
    assert_eq!(
        StataNum::Finite(1.0) + StataNum::Missing(StataMissing::Dot),
        StataNum::Missing(StataMissing::Dot)
    );
    assert_eq!(
        StataNum::Missing(StataMissing::A) + StataNum::Finite(1.0),
        StataNum::Missing(StataMissing::Dot)
    );
    assert_eq!(
        -StataNum::Missing(StataMissing::B),
        StataNum::Missing(StataMissing::Dot)
    );
    assert_eq!(
        StataNum::Finite(5.0) / StataNum::Finite(0.0),
        StataNum::Missing(StataMissing::Dot)
    );

    // String order: "" < non-empty lexicographically, and `+` concatenates strings.
    let empty = StataValue::Str(String::new());
    let alpha = StataValue::Str("alpha".to_string());
    let beta = StataValue::StrL(StrLValue::Text("beta".to_string()));
    assert_eq!(empty.cmp_stata(&alpha).unwrap(), Ordering::Less);
    assert_eq!(alpha.cmp_stata(&beta).unwrap(), Ordering::Less);
    assert_eq!(
        alpha.add_stata(&StataValue::Str("!".to_string())).unwrap(),
        StataValue::Str("alpha!".to_string())
    );

    // Mixed string/numeric operations return Stata type mismatch `_rc = 109`.
    let num = StataValue::Numeric(StataNum::Finite(1.0));
    assert_eq!(num.add_stata(&alpha).unwrap_err().rc(), 109);
    assert_eq!(num.sub_stata(&alpha).unwrap_err().rc(), 109);
    // ...except `number * string`, which repeats the string `floor(number)` times (black-box
    // Stata 19.5: `3*"ab"` = "ababab", `"ab"*0` = ""); string * string stays r(109).
    assert_eq!(num.mul_stata(&alpha).unwrap(), alpha);
    assert_eq!(
        StataValue::Numeric(StataNum::Finite(2.5))
            .mul_stata(&StataValue::Str("ab".to_string()))
            .unwrap(),
        StataValue::Str("abab".to_string())
    );
    assert_eq!(
        StataValue::Str("ab".to_string())
            .mul_stata(&StataValue::Numeric(StataNum::Missing(StataMissing::Dot)))
            .unwrap(),
        StataValue::Str(String::new())
    );
    assert_eq!(
        StataValue::Numeric(StataNum::Finite(2.0))
            .mul_stata(&beta)
            .unwrap(),
        StataValue::StrL(StrLValue::Text("betabeta".to_string()))
    );
    assert_eq!(alpha.mul_stata(&beta).unwrap_err().rc(), 109);
    assert_eq!(num.div_stata(&alpha).unwrap_err().rc(), 109);
    assert_eq!(num.cmp_stata(&alpha).unwrap_err().rc(), 109);
    assert_eq!(num.eq_stata(&alpha).unwrap_err().rc(), 109);
    assert_eq!(alpha.neg_stata().unwrap_err().rc(), 109);
    assert_eq!(alpha.not_stata().unwrap_err().rc(), 109);

    // Column assignment type mismatch -> `_rc = 109`, and `str#` width truncation.
    let mut num_col = ColumnData::empty_of_type(StataStorageType::Byte, 2);
    assert_eq!(num_col.set_value(0, alpha.clone()).unwrap_err().rc(), 109);

    let mut str_col = ColumnData::empty_of_type(StataStorageType::Str(4), 2);
    assert_eq!(str_col.set_value(0, num).unwrap_err().rc(), 109);
    str_col
        .set_value(0, StataValue::Str("abcdef".to_string()))
        .unwrap();
    assert_eq!(str_col.get(0), Some(StataValue::Str("abcd".to_string())));
    // Black-box Stata 19.5: `gen str4 x = "ab" + char(0) + "cd"` keeps what stands before the byte.
    let binary = StrLValue::Binary(b"ab\0cd".to_vec());
    str_col.set_value(1, StataValue::StrL(binary)).unwrap();
    assert_eq!(str_col.get(1), Some(StataValue::Str("ab".to_string())));
}

#[test]
fn permute_rows_and_retain_rows_update_active_and_all_stored_sample_masks() {
    let mut ds = StataDataset::with_obs(5);
    ds.add_variable(StataVariable::new(
        "id",
        ColumnData::Long(
            vec![
                PackedLong::finite(10),
                PackedLong::finite(20),
                PackedLong::finite(30),
                PackedLong::finite(40),
                PackedLong::finite(50),
            ]
            .into(),
        ),
    ))
    .unwrap();
    ds.add_variable(StataVariable::new(
        "tag",
        ColumnData::StrL(vec![
            StrLValue::Text("r0".into()),
            StrLValue::Text("r1".into()),
            StrLValue::Binary(vec![0, 2, 255]),
            StrLValue::Text("r3".into()),
            StrLValue::Text("r4".into()),
        ]),
    ))
    .unwrap();
    ds.set_sort_keys(vec!["id".to_string()]);

    // Attach active e(sample) and two stored _est_* masks.
    ds.set_active_sample(Some(vec![true, false, true, false, true]))
        .unwrap();
    ds.set_stored_sample("m1", vec![true, true, false, false, true])
        .unwrap();
    ds.set_stored_sample("m2", vec![false, false, true, true, false])
        .unwrap();

    // Invalid permutations and masks must fail cleanly without mutating state.
    assert!(ds.permute_rows(&[0, 1, 2, 3]).is_err());
    assert!(ds.permute_rows(&[0, 0, 2, 3, 4]).is_err());
    assert!(ds.permute_rows(&[0, 1, 2, 3, 5]).is_err());
    assert!(ds.retain_rows(&[true, false]).is_err());
    assert_eq!(ds.sort_keys(), ["id"]);

    // Arbitrary permutation must clear stale sort_keys while updating columns and all masks.
    ds.permute_rows(&[4, 2, 0, 3, 1]).unwrap();
    assert!(ds.sort_keys().is_empty());
    assert_eq!(ds.n_obs(), 5);
    assert_eq!(
        ds.variable("id").unwrap().data().get(0),
        Some(StataValue::Numeric(StataNum::Finite(50.0)))
    );
    assert_eq!(
        ds.variable("tag").unwrap().data().get(1),
        Some(StataValue::StrL(StrLValue::Binary(vec![0, 2, 255])))
    );
    assert_eq!(
        ds.active_sample(),
        Some([true, true, true, false, false].as_slice())
    );
    assert_eq!(
        ds.stored_sample("m1"),
        Some([true, false, true, false, true].as_slice())
    );
    assert_eq!(
        ds.stored_sample("m2"),
        Some([false, true, false, true, false].as_slice())
    );

    // Filter rows: retain indices 0, 1, 3 (ids 50, 30, 40).
    ds.retain_rows(&[true, true, false, true, false]).unwrap();
    assert_eq!(ds.n_obs(), 3);
    assert_eq!(
        ds.variable("id").unwrap().data(),
        &ColumnData::Long(
            vec![
                PackedLong::finite(50),
                PackedLong::finite(30),
                PackedLong::finite(40),
            ]
            .into()
        )
    );
    assert_eq!(ds.active_sample(), Some([true, true, false].as_slice()));
    assert_eq!(
        ds.stored_sample("m1"),
        Some([true, false, false].as_slice())
    );
    assert_eq!(ds.stored_sample("m2"), Some([false, true, true].as_slice()));
}

#[test]
fn validation_drop_sort_prefix_set_obs_dirty_use_and_save_option_checks() {
    // 1. Out-of-range byte rejected at insertion; strL text with a zero byte becomes binary.
    let mut ds = StataDataset::with_obs(1);
    assert!(PackedByte::try_finite(101).is_none());
    assert_eq!(
        ds.add_variable(StataVariable::new(
            "bad_byte",
            ColumnData::Byte(PackedCol::from(vec![PackedByte::from_raw(i8::MIN)])),
        ))
        .unwrap_err()
        .rc(),
        198
    );
    let with_zero = || ColumnData::StrL(vec![StrLValue::Text("x\0y".to_string())]);
    let as_binary = ColumnData::StrL(vec![StrLValue::Binary(b"x\0y".to_vec())]);
    ds.add_variable(StataVariable::new("strl", with_zero()))
        .unwrap();
    assert_eq!(*ds.variable("strl").unwrap().data(), as_binary);
    ds.replace_variable_data("strl", with_zero()).unwrap();
    assert_eq!(*ds.variable("strl").unwrap().data(), as_binary);

    // 2. Dropping y after sort x y preserves ["x"]; dropping last var resets n_obs and label.
    let mut ds2 = StataDataset::with_obs(3);
    ds2.set_dataset_label(Some("Will clear on last drop".to_string()));
    ds2.add_variable(StataVariable::new(
        "x",
        ColumnData::Byte(
            vec![
                PackedByte::finite(1),
                PackedByte::finite(1),
                PackedByte::finite(2),
            ]
            .into(),
        ),
    ))
    .unwrap();
    ds2.add_variable(StataVariable::new(
        "y",
        ColumnData::Byte(
            vec![
                PackedByte::finite(10),
                PackedByte::finite(20),
                PackedByte::finite(10),
            ]
            .into(),
        ),
    ))
    .unwrap();
    ds2.set_sort_keys(vec!["x".to_string(), "y".to_string()]);
    assert_eq!(ds2.set_obs(2).unwrap_err().rc(), 198);

    ds2.remove_variable("y").unwrap();
    assert_eq!(ds2.sort_keys(), ["x"]);
    assert_eq!(ds2.n_obs(), 3);

    ds2.remove_variable("x").unwrap();
    assert_eq!(ds2.n_obs(), 0);
    assert_eq!(ds2.dataset_label(), None);
    assert!(ds2.sort_keys().is_empty());

    // 3. One-column sorted dataset saves and reloads 0-based sort_order accurately.
    let tmp = TempDir::new().unwrap();
    let single_path = tmp.path().join("single.dta");
    let mut single = StataDataset::with_obs(2);
    single
        .add_variable(StataVariable::new(
            "only_col",
            ColumnData::Long(vec![PackedLong::finite(1), PackedLong::finite(2)].into()),
        ))
        .unwrap();
    single.set_sort_keys(vec!["only_col".to_string()]);
    write_dta(&single, &single_path).expect("1-column sorted dataset saves cleanly");
    let reloaded_single = read_dta(&single_path).expect("reloads 1-column sorted dataset");
    assert_eq!(reloaded_single.sort_keys(), ["only_col"]);
    assert!(!reloaded_single.is_dirty());

    // 4. Consecutive `use` without `clear` succeeds when dataset is clean; fails with r(4) if dirty.
    let mut session = StataSession::new(tmp.path());
    session.eval("use \"single.dta\"").unwrap();
    session.eval("use \"single.dta\"").unwrap();
    session
        .dataset_mut()
        .set_cell("only_col", 0, StataValue::Numeric(StataNum::Finite(9.0)))
        .unwrap();
    assert_eq!(session.eval("use \"single.dta\"").unwrap_err().rc(), 4);
    session.eval("use \"single.dta\", clear").unwrap();

    // 5. `save` rejects unknown options (r(198)) before modifying target, and rejects overwrite without replace (r(602)).
    let original_bytes = std::fs::read(&single_path).unwrap();
    assert_eq!(
        session
            .eval("save \"single.dta\", replace bogus")
            .unwrap_err()
            .rc(),
        198
    );
    assert_eq!(std::fs::read(&single_path).unwrap(), original_bytes);
    assert_eq!(session.eval("save \"single.dta\"").unwrap_err().rc(), 602);
    assert_eq!(
        write_dta_checked(&single, &single_path, false)
            .unwrap_err()
            .rc(),
        602
    );
}

#[test]
fn pre_v118_transcoding_widening_and_v118_raw_fixed_string_bytes_round_trip() {
    let tmp = TempDir::new().unwrap();

    // 1. Pre-V118 (Stata 12 / V115 Windows-1252) str1 holding 0xE9 ('é') widens to str2 in UTF-8
    //    and saves cleanly to V118 without r(603).
    let v115_path = tmp.path().join("v115_latin1.dta");
    {
        let header = Header::builder(Release::V115, ByteOrder::LittleEndian).build();
        let schema = Schema::builder()
            .add_variable(Variable::builder(VariableType::FixedString(1), "s").format("%9s"))
            .build()
            .unwrap();
        let mut rw = DtaWriter::new()
            .from_writer(Cursor::new(Vec::<u8>::new()))
            .write_header(header)
            .unwrap()
            .write_schema(schema)
            .unwrap()
            .into_record_writer()
            .unwrap();
        rw.write_record(&[Value::string("é")]).unwrap();
        let bytes = rw
            .into_long_string_writer()
            .unwrap()
            .into_value_label_writer()
            .unwrap()
            .finish()
            .unwrap()
            .into_inner();
        std::fs::write(&v115_path, bytes).unwrap();
    }

    let loaded_v115 = read_dta(&v115_path).expect("reads pre-V118 Windows-1252 str1");
    assert_eq!(
        loaded_v115.variable("s").unwrap().storage_type(),
        StataStorageType::Str(2)
    );
    assert_eq!(
        loaded_v115.variable("s").unwrap().data().get(0),
        Some(StataValue::Str("é".to_string()))
    );
    let resaved_v118 = tmp.path().join("resaved_from_v115.dta");
    write_dta(&loaded_v115, &resaved_v118).expect("resaves widened UTF-8 str2 cleanly to V118");
    let reloaded_v118 = read_dta(&resaved_v118).unwrap();
    assert_eq!(
        reloaded_v118.variable("s").unwrap().data().get(0),
        Some(StataValue::Str("é".to_string()))
    );

    // 2. V118 raw non-UTF-8 str1 byte `[0xC3]` (from Stata's `gen str1 s = "é"`) round-trips cleanly.
    let mut raw_ds = StataDataset::with_obs(2);
    let mut raw_col = FixedStrColumn::with_capacity(1, 2);
    raw_col.push_bytes(&[0xC3]);
    raw_col.push_bytes(b"a");
    raw_ds
        .add_variable(StataVariable::new("s", ColumnData::Str(raw_col)))
        .unwrap();
    let raw_path = tmp.path().join("raw_str1.dta");
    write_dta(&raw_ds, &raw_path).expect("writes V118 raw non-UTF-8 str1");
    let reloaded_raw = read_dta(&raw_path).expect("reads V118 raw non-UTF-8 str1 without r(610)");
    assert_eq!(
        reloaded_raw.variable("s").unwrap().data().get(0),
        Some(StataValue::StrBytes(vec![0xC3]))
    );
    assert_eq!(
        reloaded_raw.variable("s").unwrap().data().get(1),
        Some(StataValue::Str("a".to_string()))
    );
}

#[test]
fn dta_round_trip_preserves_all_types_missings_strl_labels_and_characteristics() {
    let mut ds = StataDataset::with_obs(5);
    ds.set_dataset_label(Some("Roundtrip </header><map> Label".to_string()));

    ds.add_variable(StataVariable::with_metadata(
        "panel_id",
        Some("Panel identifier".to_string()),
        "%8.0g",
        Some("panel_lbl".to_string()),
        ColumnData::Byte(
            vec![
                PackedByte::finite(1),
                PackedByte::finite(1),
                PackedByte::finite(2),
                PackedByte::finite(2),
                PackedByte::missing(StataMissing::A),
            ]
            .into(),
        ),
    ))
    .unwrap();

    ds.add_variable(StataVariable::with_metadata(
        "time_id",
        Some("Time period".to_string()),
        "%8.0g",
        None,
        ColumnData::Int(
            vec![
                PackedInt::finite(1),
                PackedInt::finite(2),
                PackedInt::finite(1),
                PackedInt::finite(2),
                PackedInt::missing(StataMissing::Z),
            ]
            .into(),
        ),
    ))
    .unwrap();

    ds.add_variable(StataVariable::with_metadata(
        "long_x",
        None,
        "%12.0g",
        None,
        ColumnData::Long(
            vec![
                PackedLong::finite(-1_000_000),
                PackedLong::finite(0),
                PackedLong::finite(2_000_000),
                PackedLong::MISSING_DOT,
                PackedLong::missing(StataMissing::M),
            ]
            .into(),
        ),
    ))
    .unwrap();

    ds.add_variable(StataVariable::with_metadata(
        "flt_x",
        Some("Single precision".to_string()),
        "%9.3f",
        None,
        ColumnData::Float(
            vec![
                PackedFloat::finite(1.5_f32),
                PackedFloat::finite(-2.25_f32),
                PackedFloat::MISSING_DOT,
                PackedFloat::missing(StataMissing::A),
                PackedFloat::finite(0.0_f32),
            ]
            .into(),
        ),
    ))
    .unwrap();

    ds.add_variable(StataVariable::with_metadata(
        "dbl_x",
        Some("Double precision".to_string()),
        "%16.8f",
        None,
        ColumnData::Double(
            vec![
                PackedDouble::finite(std::f64::consts::PI),
                PackedDouble::finite(-1.234_567_890_123_45),
                PackedDouble::missing(StataMissing::B),
                PackedDouble::missing(StataMissing::M),
                PackedDouble::missing(StataMissing::Z),
            ]
            .into(),
        ),
    ))
    .unwrap();

    ds.add_variable(StataVariable::with_metadata(
        "s_fixed",
        Some("Fixed string".to_string()),
        "%12s",
        None,
        ColumnData::fixed_strings(12, ["alpha", "", "gamma", "delta", "omega"]),
    ))
    .unwrap();

    ds.add_variable(StataVariable::with_metadata(
        "s_long",
        Some("Long text and binary".to_string()),
        "%9s",
        None,
        ColumnData::StrL(vec![
            StrLValue::Text("hello long string".into()),
            StrLValue::Text(String::new()),
            StrLValue::Binary(vec![0x00, 0x01, 0x7F, 0x80, 0xFF]),
            StrLValue::Text("hello long string".into()), // duplicate dedup check
            StrLValue::Text("unicode café €".into()),
        ]),
    ))
    .unwrap();

    let mut vlab = BTreeMap::new();
    vlab.insert(1, "North".to_string());
    vlab.insert(2, "South".to_string());
    ds.define_value_label("panel_lbl", vlab);

    ds.set_ts_panel(Some("panel_id".to_string()));
    ds.set_ts_var(Some("time_id".to_string()));
    ds.set_characteristic(CHAR_TARGET_DTA, "note1", "contains <value_labels> safely");
    ds.set_characteristic("dbl_x", "note1", "variable characteristic");
    ds.set_sort_keys(vec!["panel_id".to_string(), "time_id".to_string()]);

    let tmp = TempDir::new().unwrap();
    let dta_path = tmp.path().join("roundtrip.dta");
    write_dta(&ds, &dta_path).expect("write_dta succeeds");

    let loaded = read_dta(&dta_path).expect("read_dta succeeds");
    assert_eq!(loaded.dataset_label(), ds.dataset_label());
    assert_eq!(loaded.n_obs(), ds.n_obs());
    assert_eq!(loaded.variables(), ds.variables());
    assert_eq!(loaded.value_labels(), ds.value_labels());
    assert_eq!(loaded.characteristics(), ds.characteristics());
    assert_eq!(loaded.ts_panel(), Some("panel_id"));
    assert_eq!(loaded.ts_var(), Some("time_id"));
    assert_eq!(loaded.sort_keys(), ds.sort_keys());
    assert_eq!(
        loaded.characteristic(CHAR_TARGET_DTA, CHAR_TS_PANEL),
        Some("panel_id")
    );
    assert_eq!(
        loaded.characteristic(CHAR_TARGET_DTA, CHAR_TS_VAR),
        Some("time_id")
    );
}

#[test]
fn dta_spoofed_header_rejects_without_oom() {
    let mut ds = StataDataset::with_obs(2);
    ds.add_variable(StataVariable::new(
        "x",
        ColumnData::Byte(vec![PackedByte::finite(1), PackedByte::finite(2)].into()),
    ))
    .unwrap();
    let tmp = TempDir::new().unwrap();
    let valid_path = tmp.path().join("valid.dta");
    write_dta(&ds, &valid_path).unwrap();
    let valid_bytes = std::fs::read(&valid_path).unwrap();

    // 1. Spoof `<N>` to 10 billion rows on a <1 KB file: must reject with rc=610 instantly.
    let mut spoof_n = valid_bytes.clone();
    let n_pos = spoof_n
        .windows(3)
        .position(|w| w == b"<N>")
        .expect("<N> tag")
        + 3;
    spoof_n[n_pos..n_pos + 8].copy_from_slice(&10_000_000_000u64.to_le_bytes());
    let p_n = tmp.path().join("spoof_n.dta");
    std::fs::write(&p_n, &spoof_n).unwrap();
    let err_n = read_dta(&p_n).expect_err("spoofed <N> must fail");
    assert_eq!(err_n.rc(), 610);

    // 2. Spoof `<K>` to 50,000 vars on a <1 KB file: must reject with rc=610 instantly.
    let mut spoof_k = valid_bytes.clone();
    let k_pos = spoof_k
        .windows(3)
        .position(|w| w == b"<K>")
        .expect("<K> tag")
        + 3;
    spoof_k[k_pos..k_pos + 2].copy_from_slice(&50_000u16.to_le_bytes());
    let p_k = tmp.path().join("spoof_k.dta");
    std::fs::write(&p_k, &spoof_k).unwrap();
    let err_k = read_dta(&p_k).expect_err("spoofed <K> must fail");
    assert_eq!(err_k.rc(), 610);

    // 3. Spoof `<map>` EOF offset beyond actual file length.
    let mut spoof_eof = valid_bytes.clone();
    let map_pos = spoof_eof
        .windows(5)
        .position(|w| w == b"<map>")
        .expect("<map> tag")
        + 5;
    let fake_eof = (valid_bytes.len() as u64) + 1024;
    spoof_eof[map_pos + 13 * 8..map_pos + 14 * 8].copy_from_slice(&fake_eof.to_le_bytes());
    let p_eof = tmp.path().join("spoof_eof.dta");
    std::fs::write(&p_eof, &spoof_eof).unwrap();
    let err_eof = read_dta(&p_eof).expect_err("spoofed <map> EOF must fail");
    assert_eq!(err_eof.rc(), 610);

    // 4. Truncated `<data>` bytes.
    let p_trunc = tmp.path().join("trunc.dta");
    std::fs::write(&p_trunc, &valid_bytes[..valid_bytes.len() - 20]).unwrap();
    let err_trunc = read_dta(&p_trunc).expect_err("truncated DTA must fail");
    assert_eq!(err_trunc.rc(), 610);
}

#[test]
fn dta_streaming_multithread_bit_identical_msf_v117_v119_and_raw_bytes() {
    let n = 10_000usize;
    let mut ds = StataDataset::with_obs(n);
    // Raw non-UTF-8 bytes in dataset label, variable label, value label, characteristic, str16, str64.
    ds.set_dataset_label_bytes(Some(b"Caf\xe9 </header><map>".to_vec()));

    let mut b_vals = Vec::with_capacity(n);
    let mut i_vals = Vec::with_capacity(n);
    let mut l_vals = Vec::with_capacity(n);
    let mut f_vals = Vec::with_capacity(n);
    let mut d_vals = Vec::with_capacity(n);
    let mut s16 = FixedStrColumn::with_capacity(16, n);
    let mut s64 = FixedStrColumn::with_capacity(64, n);
    let mut sl_vals = Vec::with_capacity(n);

    for r in 0..n {
        if r < StataMissing::ALL.len() {
            let tag = StataMissing::ALL[r];
            b_vals.push(PackedByte::missing(tag));
            i_vals.push(PackedInt::missing(tag));
            l_vals.push(PackedLong::missing(tag));
            f_vals.push(PackedFloat::missing(tag));
            d_vals.push(PackedDouble::missing(tag));
        } else {
            b_vals.push(PackedByte::finite(((r % 200) as i16 - 100) as i8));
            i_vals.push(PackedInt::finite(((r % 40_000) as i32 - 20_000) as i16));
            l_vals.push(PackedLong::finite(r as i32 * 13 - 50_000));
            f_vals.push(PackedFloat::finite((r as f32) * 0.25 - 100.0));
            d_vals.push(PackedDouble::finite((r as f64) * 0.125 - 500.5));
        }
        match r % 4 {
            0 => {
                s16.push_bytes(&[0xC3, b'a']);
                s64.push_bytes(b"arena_wide_row_exceeding_32_bytes_with_\xc3_raw_byte");
                sl_vals.push(StrLValue::Text(format!("long_text_{r}")));
            }
            1 => {
                s16.push_bytes(b"");
                s64.push_bytes(b"");
                sl_vals.push(StrLValue::Text(String::new()));
            }
            2 => {
                s16.push_bytes(b"plain_ascii");
                s64.push_bytes(b"short_in_arena");
                sl_vals.push(StrLValue::Binary(vec![0x00, 0x01, (r % 251) as u8, 0xFF]));
            }
            _ => {
                s16.push_bytes("é".as_bytes());
                s64.push_bytes("unicode_café_€_value_long_enough_for_arena_storage".as_bytes());
                sl_vals.push(StrLValue::Text(String::new()));
            }
        }
    }

    ds.add_variable(StataVariable::with_metadata(
        "b",
        None,
        "%8.0g",
        Some("raw_vlab".to_string()),
        ColumnData::Byte(b_vals.into()),
    ))
    .unwrap();
    ds.set_variable_label_bytes("b", Some(b"Var\xe9".to_vec()))
        .unwrap();
    ds.add_variable(StataVariable::new("i", ColumnData::Int(i_vals.into())))
        .unwrap();
    ds.add_variable(StataVariable::new("l", ColumnData::Long(l_vals.into())))
        .unwrap();
    ds.add_variable(StataVariable::new("f", ColumnData::Float(f_vals.into())))
        .unwrap();
    ds.add_variable(StataVariable::new("d", ColumnData::Double(d_vals.into())))
        .unwrap();
    ds.add_variable(StataVariable::new("s16", ColumnData::Str(s16)))
        .unwrap();
    ds.add_variable(StataVariable::new("s64", ColumnData::Str(s64)))
        .unwrap();
    ds.add_variable(StataVariable::new("sl", ColumnData::StrL(sl_vals)))
        .unwrap();

    let mut vlab_entries = BTreeMap::new();
    vlab_entries.insert(1, "One".to_string());
    vlab_entries.insert(2, "Deuxé".to_string());
    let mut vlab_raw = BTreeMap::new();
    vlab_raw.insert(2, b"Deux\xe9".to_vec());
    ds.define_value_label_with_bytes("raw_vlab", vlab_entries, vlab_raw);
    ds.set_characteristic_bytes(CHAR_TARGET_DTA, "raw_note", b"Raw\xe9Char".to_vec());
    ds.set_sort_keys(vec!["l".to_string()]);

    let tmp = TempDir::new().unwrap();
    let p1 = tmp.path().join("out_1t.dta");
    let p4 = tmp.path().join("out_4t.dta");

    let mut s1 = StataSession::new(tmp.path());
    s1.set_processors(1).unwrap();
    s1.set_dataset(ds.clone());
    s1.fs_write_dta(s1.dataset(), &p1, true).unwrap();

    let mut s4 = StataSession::new(tmp.path());
    s4.set_processors(4).unwrap();
    s4.set_dataset(ds.clone());
    s4.fs_write_dta(s4.dataset(), &p4, true).unwrap();

    // 1t and 4t writes must be 100% byte-for-byte identical.
    assert_eq!(std::fs::read(&p1).unwrap(), std::fs::read(&p4).unwrap());

    // Atomic no-clobber r(602) leaves file intact and removes any temp file.
    let err602 = write_dta_checked(&ds, &p1, false).expect_err("existing file without replace");
    assert_eq!(err602.rc(), 602);
    for entry in std::fs::read_dir(tmp.path()).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(
            !name.contains(".rustata-tmp-"),
            "stray temp file left behind: {name}"
        );
    }

    // 1t and 4t reads must reproduce the exact dataset (including raw non-UTF-8 metadata).
    let r1 = s1.fs_read_dta(&p1).unwrap();
    let r4 = s4.fs_read_dta(&p4).unwrap();
    assert_eq!(r1.variables(), ds.variables());
    assert_eq!(r4.variables(), ds.variables());
    assert_eq!(r1.dataset_label_raw_bytes(), ds.dataset_label_raw_bytes());
    assert_eq!(
        r1.variable("b").unwrap().label_raw_bytes(),
        ds.variable("b").unwrap().label_raw_bytes()
    );
    assert_eq!(
        r1.value_label_entry_bytes("raw_vlab", 2),
        ds.value_label_entry_bytes("raw_vlab", 2)
    );
    assert_eq!(
        r1.characteristic_raw_bytes(CHAR_TARGET_DTA, "raw_note"),
        ds.characteristic_raw_bytes(CHAR_TARGET_DTA, "raw_note")
    );
    assert_eq!(r1.sort_keys(), ds.sort_keys());

    // Streaming reader also handles Big-Endian (MSF) V117 (Windows-1252) & V118 & V119.
    for (release, bo, fname) in [
        (Release::V117, ByteOrder::BigEndian, "v117_msf.dta"),
        (Release::V118, ByteOrder::BigEndian, "v118_msf.dta"),
        (Release::V119, ByteOrder::LittleEndian, "v119_lsf.dta"),
        (Release::V119, ByteOrder::BigEndian, "v119_msf.dta"),
    ] {
        let header = Header::builder(release, bo)
            .dataset_label("MultiRel")
            .build();
        let schema = Schema::builder()
            .add_variable(Variable::builder(VariableType::Long, "id").format("%12.0g"))
            .add_variable(Variable::builder(VariableType::Double, "val").format("%10.0g"))
            .add_variable(Variable::builder(VariableType::FixedString(1), "s").format("%1s"))
            .build()
            .unwrap();
        let mut rw = DtaWriter::new()
            .from_writer(Cursor::new(Vec::<u8>::new()))
            .write_header(header)
            .unwrap()
            .write_schema(schema)
            .unwrap()
            .into_record_writer()
            .unwrap();
        let s_val = if release == Release::V117 { "é" } else { "x" };
        rw.write_record(&[
            Value::Long(dta::stata::stata_long::StataLong::Present(42)),
            Value::Double(dta::stata::stata_double::StataDouble::Present(3.25)),
            Value::string(s_val),
        ])
        .unwrap();
        let bytes = rw
            .into_long_string_writer()
            .unwrap()
            .into_value_label_writer()
            .unwrap()
            .finish()
            .unwrap()
            .into_inner();
        let fpath = tmp.path().join(fname);
        std::fs::write(&fpath, bytes).unwrap();
        let loaded = read_dta(&fpath).unwrap_or_else(|e| panic!("failed {fname}: {e}"));
        assert_eq!(loaded.n_obs(), 1);
        assert_eq!(loaded.dataset_label(), Some("MultiRel"));
        assert_eq!(
            loaded.variable("id").unwrap().data().get(0),
            Some(StataValue::Numeric(StataNum::Finite(42.0)))
        );
        assert_eq!(
            loaded.variable("val").unwrap().data().get(0),
            Some(StataValue::Numeric(StataNum::Finite(3.25)))
        );
        assert_eq!(
            loaded.variable("s").unwrap().data().get(0),
            Some(StataValue::Str(s_val.to_string()))
        );
    }

    // Tiny `.dta` files (< 640 bytes total, e.g. 0-var `save, emptyok` tempfiles) must never be
    // rejected as truncated `<header>/<map>` by `ensure_head_bytes`.
    for (n_rows, with_var) in [(0usize, false), (5, false), (0, true), (1, true)] {
        let mut tiny = StataDataset::with_obs(n_rows);
        if with_var {
            let vals: Vec<PackedByte> = (0..n_rows).map(|i| PackedByte::finite(i as i8)).collect();
            tiny.add_variable(StataVariable::new("x", ColumnData::Byte(vals.into())))
                .unwrap();
        }
        let tiny_path = tmp.path().join(format!("tiny_{n_rows}_{with_var}.dta"));
        write_dta(&tiny, &tiny_path).unwrap();
        let file_size = std::fs::metadata(&tiny_path).unwrap().len();
        if !with_var {
            assert!(
                file_size < 640,
                "expected <640B 0-var file, got {file_size} bytes"
            );
        }
        let reloaded = read_dta(&tiny_path)
            .unwrap_or_else(|e| panic!("tiny ({n_rows}, {with_var}) failed: {e}"));
        assert_eq!(reloaded.n_obs(), n_rows);
        assert_eq!(reloaded.n_vars(), usize::from(with_var));
    }
}

#[test]
fn dta_v117_strict_cp1252_multi_strl_ov_order_dedup_and_streaming_save_path() {
    let tmp = TempDir::new().unwrap();

    // 1. V117 strict Windows-1252 decoding: UTF-8-looking CP1252 byte sequence `0xC2 0xA3` ("Â£")
    // must round-trip as "Â£", never silently collapse to "£" via UTF-8-first decoding.
    {
        let mut s = StataSession::new(tmp.path());
        s.set_output_enabled(false);
        s.eval(
            r#"
            clear all
            set obs 2
            gen str4 s = "Â£"
            replace s = "café" in 2
            label variable s "Â£ varlabel"
            label data "Â£ dslabel"
            gen byte g = _n
            label define glbl 1 "Â£ one" 2 "two"
            label values g glbl
            char s[note1] "Â£ char"
            saveold "cp1252_v13.dta", version(13) replace
            use "cp1252_v13.dta", clear
            "#,
        )
        .unwrap();
        let ds = s.dataset();
        assert_eq!(
            ds.variable("s").unwrap().data().get(0),
            Some(StataValue::Str("Â£".to_string()))
        );
        assert_eq!(
            ds.variable("s").unwrap().data().get(1),
            Some(StataValue::Str("café".to_string()))
        );
        assert_eq!(
            ds.variable("s").unwrap().label.as_deref(),
            Some("Â£ varlabel")
        );
        assert_eq!(ds.dataset_label(), Some("Â£ dslabel"));
        assert_eq!(
            ds.value_labels()
                .get("glbl")
                .and_then(|m| m.get(&1))
                .map(String::as_str),
            Some("Â£ one")
        );
        assert_eq!(ds.characteristic("s", "note1"), Some("Â£ char"));
    }

    // 2. V118 multi-strL writer: GSO records must be in strict ascending observation-major `(o, v)`
    // order AND deduplicated across rows & columns (10,000 repeated 38-byte strings -> 1 GSO).
    {
        let n = 10_000usize;
        let payload = "repeated-strl-payload-thirty-eight-ch!".to_string();
        let mut ds = StataDataset::with_obs(n);
        let col_a: Vec<StrLValue> = (0..n)
            .map(|r| match r {
                0 => StrLValue::Text(String::new()),
                1 => StrLValue::Binary(vec![0x00, 0x01, 0xff]),
                _ => StrLValue::Text(payload.clone()),
            })
            .collect();
        let col_b: Vec<StrLValue> = (0..n)
            .map(|r| match r {
                0 => StrLValue::Text("only_b_row0".to_string()),
                1 => StrLValue::Binary(vec![0x00, 0x01, 0xff]),
                2 => StrLValue::Text("only_b_row2".to_string()),
                _ => StrLValue::Text(payload.clone()),
            })
            .collect();
        ds.add_variable(StataVariable::new("a", ColumnData::StrL(col_a)))
            .unwrap();
        ds.add_variable(StataVariable::new("b", ColumnData::StrL(col_b)))
            .unwrap();

        let p = tmp.path().join("multi_strl_dedup.dta");
        write_dta(&ds, &p).unwrap();
        let bytes = std::fs::read(&p).unwrap();
        assert!(
            bytes.len() < 200_000,
            "expected deduplicated 10k×2 strL file <200 KB, got {} bytes",
            bytes.len()
        );

        // Verify strict ascending `(o, v)` order of every GSO inside `<strls>...</strls>`.
        let open = bytes
            .windows(7)
            .position(|w| w == b"<strls>")
            .expect("<strls>")
            + 7;
        let close = bytes[open..]
            .windows(8)
            .position(|w| w == b"</strls>")
            .expect("</strls>")
            + open;
        let mut cur = open;
        let mut prev_ov: Option<(u64, u32)> = None;
        let mut gso_count = 0usize;
        while cur < close {
            assert_eq!(&bytes[cur..cur + 3], b"GSO");
            let v = u32::from_le_bytes(bytes[cur + 3..cur + 7].try_into().unwrap());
            let o = u64::from_le_bytes(bytes[cur + 7..cur + 15].try_into().unwrap());
            let len = u32::from_le_bytes(bytes[cur + 16..cur + 20].try_into().unwrap()) as usize;
            if let Some(prev) = prev_ov {
                assert!(
                    (o, v) > prev,
                    "GSO records must be strictly ascending in (o, v): prev={prev:?}, curr=({o}, {v})"
                );
            }
            prev_ov = Some((o, v));
            gso_count += 1;
            cur += 20 + len;
        }
        assert_eq!(
            gso_count, 4,
            "expected exactly 4 unique GSOs across 20,000 cells"
        );

        let reloaded = read_dta(&p).unwrap();
        assert_eq!(reloaded.variables(), ds.variables());
    }

    // 3. Streaming `session.save_dta_path`: drops orphan value labels, enforces atomic r(602),
    // and returns exact file size.
    {
        let mut s = StataSession::new(tmp.path());
        s.set_output_enabled(false);
        s.eval(
            r#"
            clear all
            set obs 5
            gen byte x = _n
            label define used 1 "one"
            label define orphan 1 "orphan"
            label values x used
            "#,
        )
        .unwrap();
        let target = tmp.path().join("typed_stream.dta");
        let (saved_path, size) = s.save_dta_path(&target, false).unwrap();
        assert_eq!(std::fs::metadata(&saved_path).unwrap().len(), size);
        let err = s.save_dta_path(&target, false).unwrap_err();
        assert_eq!(err.rc(), 602);
        let loaded = read_dta(&saved_path).unwrap();
        assert!(loaded.value_labels().contains_key("used"));
        assert!(!loaded.value_labels().contains_key("orphan"));
    }
}
