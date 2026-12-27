use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use rustata_kernel::{
    ColumnData, FixedStrColumn, PackedByte, PackedDouble, PackedFloat, PackedInt, PackedLong,
    StataDataset, StataMissing, StataVariable, StrLValue, write_dta,
};
use rustata_stata_test::{
    CellValue, DiffCase, DifferentialEngine, ExecutionMode, GoldenStore, LocalStataEngine,
    MissingTag, NumericCell, RustataEngine, ScalarValue, assert_parity, run_case_from_env,
    scalar_key, should_update_golden,
};
use tempfile::TempDir;

fn workspace_fixture_path(filename: &str) -> PathBuf {
    let crate_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = crate_dir
        .parent()
        .and_then(|p| p.parent())
        .unwrap_or(&crate_dir);
    root.join("tests")
        .join("differential")
        .join("fixtures")
        .join(filename)
}

fn build_rich_rustata_dataset() -> StataDataset {
    let mut ds = StataDataset::with_obs(6);
    ds.set_dataset_label(Some("Rustata Bidirectional DTA Test".to_string()));

    ds.add_variable(StataVariable::with_metadata(
        "panel_id",
        Some("Panel ID".to_string()),
        "%8.0g",
        Some("panel_lbl".to_string()),
        ColumnData::Byte(
            vec![
                PackedByte::finite(1),
                PackedByte::finite(1),
                PackedByte::finite(1),
                PackedByte::finite(2),
                PackedByte::finite(2),
                PackedByte::finite(2),
            ]
            .into(),
        ),
    ))
    .unwrap();

    ds.add_variable(StataVariable::with_metadata(
        "time_id",
        Some("Time Period".to_string()),
        "%8.0g",
        None,
        ColumnData::Int(
            vec![
                PackedInt::finite(1),
                PackedInt::finite(2),
                PackedInt::finite(3),
                PackedInt::finite(1),
                PackedInt::finite(2),
                PackedInt::finite(3),
            ]
            .into(),
        ),
    ))
    .unwrap();

    ds.add_variable(StataVariable::with_metadata(
        "b_miss",
        Some("Byte missings".to_string()),
        "%8.0g",
        None,
        ColumnData::Byte(
            vec![
                PackedByte::finite(-127),
                PackedByte::finite(100),
                PackedByte::MISSING_DOT,
                PackedByte::missing(StataMissing::A),
                PackedByte::missing(StataMissing::M),
                PackedByte::missing(StataMissing::Z),
            ]
            .into(),
        ),
    ))
    .unwrap();

    ds.add_variable(StataVariable::with_metadata(
        "i_val",
        Some("Int column".to_string()),
        "%8.0g",
        None,
        ColumnData::Int(
            vec![
                PackedInt::finite(-32_767),
                PackedInt::finite(32_740),
                PackedInt::MISSING_DOT,
                PackedInt::missing(StataMissing::A),
                PackedInt::missing(StataMissing::M),
                PackedInt::missing(StataMissing::Z),
            ]
            .into(),
        ),
    ))
    .unwrap();

    ds.add_variable(StataVariable::with_metadata(
        "l_val",
        Some("Long column".to_string()),
        "%12.0g",
        None,
        ColumnData::Long(
            vec![
                PackedLong::finite(-2_147_483_647),
                PackedLong::finite(2_147_483_620),
                PackedLong::MISSING_DOT,
                PackedLong::missing(StataMissing::A),
                PackedLong::missing(StataMissing::M),
                PackedLong::missing(StataMissing::Z),
            ]
            .into(),
        ),
    ))
    .unwrap();

    ds.add_variable(StataVariable::with_metadata(
        "f_val",
        Some("Float column".to_string()),
        "%9.3f",
        None,
        ColumnData::Float(
            vec![
                PackedFloat::finite(1.25_f32),
                PackedFloat::finite(-3.5_f32),
                PackedFloat::MISSING_DOT,
                PackedFloat::missing(StataMissing::A),
                PackedFloat::missing(StataMissing::M),
                PackedFloat::missing(StataMissing::Z),
            ]
            .into(),
        ),
    ))
    .unwrap();

    ds.add_variable(StataVariable::with_metadata(
        "d_val",
        Some("Double column".to_string()),
        "%14.6f",
        None,
        ColumnData::Double(
            vec![
                PackedDouble::finite(std::f64::consts::PI),
                PackedDouble::finite(-123_456.789_012_345),
                PackedDouble::MISSING_DOT,
                PackedDouble::missing(StataMissing::A),
                PackedDouble::missing(StataMissing::M),
                PackedDouble::missing(StataMissing::Z),
            ]
            .into(),
        ),
    ))
    .unwrap();

    ds.add_variable(StataVariable::with_metadata(
        "s_fixed",
        Some("Fixed str14".to_string()),
        "%14s",
        None,
        ColumnData::fixed_strings(14, ["first", "", "third_row", "fourth", "fifth", "sixth"]),
    ))
    .unwrap();

    ds.add_variable(StataVariable::with_metadata(
        "s_long",
        Some("Long text and binary strL".to_string()),
        "%9s",
        None,
        ColumnData::StrL(vec![
            StrLValue::Text("long text payload one".into()),
            StrLValue::Text(String::new()),
            StrLValue::Binary(vec![0x00, 0x01, 0x02, b'R', b'U', 0xFE, 0xFF]),
            StrLValue::Text("long text payload one".into()),
            StrLValue::Text("utf8 résumé €".into()),
            StrLValue::Binary(vec![0xDE, 0xAD, 0xBE, 0xEF, 0x00]),
        ]),
    ))
    .unwrap();

    let mut panel_lbl = BTreeMap::new();
    panel_lbl.insert(1, "Region A".to_string());
    panel_lbl.insert(2, "Region B".to_string());
    ds.define_value_label("panel_lbl", panel_lbl);

    ds.set_ts_panel(Some("panel_id".to_string()));
    ds.set_ts_var(Some("time_id".to_string()));
    ds.set_characteristic("_dta", "note0", "1");
    ds.set_characteristic("_dta", "note1", "authored by rustata");
    ds.set_characteristic("d_val", "unit", "radians");
    ds.set_sort_keys(vec!["panel_id".to_string(), "time_id".to_string()]);

    ds
}

fn stata_authoring_script() -> &'static str {
    r#"
clear all
set obs 6
gen byte panel_id = cond(_n <= 3, 1, 2)
gen int time_id = mod(_n - 1, 3) + 1
gen byte b_miss = -127 in 1
replace b_miss = 100 in 2
replace b_miss = . in 3
replace b_miss = .a in 4
replace b_miss = .m in 5
replace b_miss = .z in 6
gen int i_val = -32767 in 1
replace i_val = 32740 in 2
replace i_val = . in 3
replace i_val = .a in 4
replace i_val = .m in 5
replace i_val = .z in 6
gen long l_val = -2147483647 in 1
replace l_val = 2147483620 in 2
replace l_val = . in 3
replace l_val = .a in 4
replace l_val = .m in 5
replace l_val = .z in 6
gen float f_val = 1.25 in 1
replace f_val = -3.5 in 2
replace f_val = . in 3
replace f_val = .a in 4
replace f_val = .m in 5
replace f_val = .z in 6
gen double d_val = 3.141592653589793 in 1
replace d_val = -123456.789012345 in 2
replace d_val = . in 3
replace d_val = .a in 4
replace d_val = .m in 5
replace d_val = .z in 6
gen str14 s_fixed = "first" in 1
replace s_fixed = "" in 2
replace s_fixed = "third_row" in 3
replace s_fixed = "fourth" in 4
replace s_fixed = "fifth" in 5
replace s_fixed = "sixth" in 6
gen strL s_long = "long text payload one" in 1
replace s_long = "" in 2
replace s_long = fileread("blob1.bin") in 3
replace s_long = "long text payload one" in 4
replace s_long = "utf8 résumé €" in 5
replace s_long = fileread("blob2.bin") in 6

label data "Stata Authored Bidirectional DTA"
label variable panel_id "Panel ID"
label variable time_id "Time Period"
label variable b_miss "Byte missings"
label variable i_val "Int column"
label variable l_val "Long column"
label variable f_val "Float column"
label variable d_val "Double column"
label variable s_fixed "Fixed str14"
label variable s_long "Long text and binary strL"

format f_val %9.3f
format d_val %14.6f
format s_fixed %14s

label define panel_lbl 1 "Region A" 2 "Region B"
label values panel_id panel_lbl

xtset panel_id time_id
char d_val[unit] "radians"

save "stata_authored.dta", replace
* @OBSERVE
"#
}

/// Zero-fill unused post-NUL padding bytes left by Stata's allocator in fixed-width V118 fields
/// and normalize `<timestamp>` so the committed synthetic fixture is deterministic and contains
/// zero uninitialized memory bytes.
fn normalize_v118_fixture_padding(bytes: &mut [u8]) {
    let find = |hay: &[u8], needle: &[u8]| -> Option<usize> {
        hay.windows(needle.len()).position(|w| w == needle)
    };
    let zero_after_nul = |slot: &mut [u8]| {
        if let Some(pos) = slot.iter().position(|&b| b == 0) {
            slot[pos..].fill(0);
        }
    };

    // 1. Normalize `<timestamp>` to deterministic ASCII text without changing length.
    if let Some(ts_open) = find(bytes, b"<timestamp>") {
        let len_pos = ts_open + b"<timestamp>".len();
        let ts_len = usize::from(bytes[len_pos]);
        let ts_slice = &mut bytes[len_pos + 1..len_pos + 1 + ts_len];
        let fixed = b"01 Jan 2026 00:00";
        if ts_slice.len() == fixed.len() {
            ts_slice.copy_from_slice(fixed);
        }
    }

    // Read all 14 `<map>` offsets upfront (little-endian V118).
    let map_pos = find(bytes, b"</header><map>").expect("V118 map") + b"</header>".len();
    let table = map_pos + b"<map>".len();
    let mut slots = [0usize; 14];
    for (idx, dst) in slots.iter_mut().enumerate() {
        let off = table + idx * 8;
        *dst = u64::from_le_bytes(bytes[off..off + 8].try_into().expect("8 bytes")) as usize;
    }

    let varnames_start = slots[3] + b"<varnames>".len();
    let varnames_end = slots[4] - b"</varnames>".len();
    for chunk in bytes[varnames_start..varnames_end].chunks_exact_mut(129) {
        zero_after_nul(chunk);
    }

    let formats_start = slots[5] + b"<formats>".len();
    let formats_end = slots[6] - b"</formats>".len();
    for chunk in bytes[formats_start..formats_end].chunks_exact_mut(57) {
        zero_after_nul(chunk);
    }

    let vlab_names_start = slots[6] + b"<value_label_names>".len();
    let vlab_names_end = slots[7] - b"</value_label_names>".len();
    for chunk in bytes[vlab_names_start..vlab_names_end].chunks_exact_mut(129) {
        zero_after_nul(chunk);
    }

    let vlabels_start = slots[7] + b"<variable_labels>".len();
    let vlabels_end = slots[8] - b"</variable_labels>".len();
    for chunk in bytes[vlabels_start..vlabels_end].chunks_exact_mut(321) {
        zero_after_nul(chunk);
    }

    // <characteristics>: each <ch> has u32 total_len, 129-byte target, 129-byte name, value, </ch>.
    let mut cur = slots[8] + b"<characteristics>".len();
    let ch_end = slots[9] - b"</characteristics>".len();
    while cur < ch_end {
        assert_eq!(&bytes[cur..cur + 4], b"<ch>");
        cur += 4;
        let payload_len = u32::from_le_bytes(bytes[cur..cur + 4].try_into().unwrap()) as usize;
        cur += 4;
        zero_after_nul(&mut bytes[cur..cur + 129]);
        zero_after_nul(&mut bytes[cur + 129..cur + 258]);
        cur += payload_len;
        assert_eq!(&bytes[cur..cur + 5], b"</ch>");
        cur += 5;
    }

    // <value_labels>: each <lbl> has u32 set_len, 129-byte name, 3-byte pad, payload, </lbl>.
    let mut cur = slots[11] + b"<value_labels>".len();
    let vl_end = slots[12] - b"</value_labels>".len();
    while cur < vl_end {
        assert_eq!(&bytes[cur..cur + 5], b"<lbl>");
        cur += 5;
        let set_len = u32::from_le_bytes(bytes[cur..cur + 4].try_into().unwrap()) as usize;
        cur += 4;
        zero_after_nul(&mut bytes[cur..cur + 129]);
        bytes[cur + 129..cur + 132].fill(0);
        cur += 132 + set_len;
        assert_eq!(&bytes[cur..cur + 6], b"</lbl>");
        cur += 6;
    }
}

fn assert_no_nonzero_post_nul_padding(bytes: &[u8]) {
    let mut copy = bytes.to_vec();
    normalize_v118_fixture_padding(&mut copy);
    assert_eq!(
        bytes,
        copy.as_slice(),
        "committed .dta fixture contains non-normalized padding or timestamp bytes"
    );
}

#[test]
fn rustata_writes_dta_stata_reads() {
    let ds = build_rich_rustata_dataset();
    let tmp = TempDir::new().expect("tempdir");
    let dta_path = tmp.path().join("from_rustata.dta");
    write_dta(&ds, &dta_path).expect("Rustata write_dta succeeds");
    let dta_bytes = fs::read(&dta_path).expect("read written .dta bytes");

    let case = DiffCase::new(
        "dataset_dta_rustata_writes_stata_reads",
        "use \"from_rustata.dta\", clear\n* @OBSERVE\n",
    )
    .with_input_file("from_rustata.dta", dta_bytes.clone())
    .compare_dataset(true);

    let store = GoldenStore::workspace_default();
    let obs = run_case_from_env(&case, &store)
        .expect("Stata/SE 19.5 and Rustata must agree identically on Rustata-written .dta");
    assert_eq!(
        obs.dataset.as_ref().unwrap().sort_keys,
        vec!["panel_id".to_string(), "time_id".to_string()]
    );

    // In live mode, also confirm Stata's own `xtset`, `: sortedby`, `by panel_id:`, and value
    // labels natively recognize our Rustata-written .dta (including a 1-column sorted file).
    if ExecutionMode::from_env().expect("mode") == ExecutionMode::Live {
        let stata = LocalStataEngine::from_env().expect("live Stata");
        let verify_meta_case = DiffCase::new(
            "dataset_dta_stata_xtset_verify",
            r#"
use "from_rustata.dta", clear
xtset
local sb : sortedby
local lbl1 : label (panel_id) 1
local lbl2 : label (panel_id) 2
by panel_id: gen byte grp_n = _N
scalar s_sb = "`sb'"
scalar s_lbl1 = "`lbl1'"
scalar s_lbl2 = "`lbl2'"
scalar s_grp1 = grp_n[1]
scalar s_grp4 = grp_n[4]
* @OBSERVE
"#,
        )
        .with_input_file("from_rustata.dta", dta_bytes)
        .require_scalars([
            scalar_key::r("panelvar"),
            scalar_key::r("timevar"),
            scalar_key::scalar("s_sb"),
            scalar_key::scalar("s_lbl1"),
            scalar_key::scalar("s_lbl2"),
            scalar_key::scalar("s_grp1"),
            scalar_key::scalar("s_grp4"),
        ]);

        let obs = stata.execute(&verify_meta_case).expect(
            "Stata must natively recognize xtset, sortedby, and value labels in Rustata .dta",
        );
        assert_eq!(obs.observed_rc, 0);
        assert_eq!(
            obs.scalars.get("r(panelvar)"),
            Some(&ScalarValue::String("panel_id".to_string()))
        );
        assert_eq!(
            obs.scalars.get("r(timevar)"),
            Some(&ScalarValue::String("time_id".to_string()))
        );
        assert_eq!(
            obs.scalars.get("scalar(s_sb)"),
            Some(&ScalarValue::String("panel_id time_id".to_string()))
        );
        assert_eq!(
            obs.scalars.get("scalar(s_lbl1)"),
            Some(&ScalarValue::String("Region A".to_string()))
        );
        assert_eq!(
            obs.scalars.get("scalar(s_lbl2)"),
            Some(&ScalarValue::String("Region B".to_string()))
        );
        assert_eq!(
            obs.scalars.get("scalar(s_grp1)"),
            Some(&ScalarValue::Float(3.0))
        );
        assert_eq!(
            obs.scalars.get("scalar(s_grp4)"),
            Some(&ScalarValue::Float(3.0))
        );

        // Verify 1-column sorted dataset (index 0) is natively recognized by Stata `: sortedby`.
        let mut single = StataDataset::with_obs(3);
        single
            .add_variable(StataVariable::new(
                "only_col",
                ColumnData::Long(
                    vec![
                        PackedLong::finite(1),
                        PackedLong::finite(1),
                        PackedLong::finite(2),
                    ]
                    .into(),
                ),
            ))
            .unwrap();
        single.set_sort_keys(vec!["only_col".to_string()]);
        let single_path = tmp.path().join("single_sorted.dta");
        write_dta(&single, &single_path).unwrap();
        let single_bytes = fs::read(&single_path).unwrap();
        let single_case = DiffCase::new(
            "dataset_dta_single_col_sortedby",
            "use \"single_sorted.dta\", clear\nlocal sb : sortedby\nscalar s_sb = \"`sb'\"\n* @OBSERVE\n",
        )
        .with_input_file("single_sorted.dta", single_bytes)
        .require_scalars([scalar_key::scalar("s_sb")]);
        let single_obs = stata.execute(&single_case).unwrap();
        assert_eq!(
            single_obs.scalars.get("scalar(s_sb)"),
            Some(&ScalarValue::String("only_col".to_string()))
        );
    }
}

#[test]
fn stata_writes_dta_rustata_reads() {
    let mode = ExecutionMode::from_env().expect("valid RUSTATA_STATA_MODE");
    let fixture_path = workspace_fixture_path("stata_rich_types.dta");
    let store = GoldenStore::workspace_default();

    let dta_bytes = match mode {
        ExecutionMode::Live => {
            let stata = LocalStataEngine::from_env().expect("live Stata");
            let author_case = DiffCase::new("dataset_dta_stata_author", stata_authoring_script())
                .with_input_file("blob1.bin", vec![0x00, 0x01, 0x02, b'R', b'U', 0xFE, 0xFF])
                .with_input_file("blob2.bin", vec![0xDE, 0xAD, 0xBE, 0xEF, 0x00])
                .capture_output_files(["stata_authored.dta"]);
            let authored = stata
                .execute(&author_case)
                .expect("Stata must author rich .dta fixture");
            let mut bytes = authored
                .output_files
                .get("stata_authored.dta")
                .expect("stata_authored.dta captured")
                .clone();
            normalize_v118_fixture_padding(&mut bytes);

            if should_update_golden() {
                if let Some(parent) = fixture_path.parent() {
                    fs::create_dir_all(parent).expect("create fixtures dir");
                }
                fs::write(&fixture_path, &bytes).expect("write clean-room .dta fixture");
            }
            bytes
        }
        ExecutionMode::GoldenOnly => {
            let bytes = fs::read(&fixture_path).unwrap_or_else(|e| {
                panic!(
                    "missing committed .dta fixture {}: {e}",
                    fixture_path.display()
                )
            });
            assert_no_nonzero_post_nul_padding(&bytes);
            bytes
        }
    };

    let read_case = DiffCase::new(
        "dataset_dta_stata_writes_rustata_reads",
        "use \"stata_authored.dta\", clear\n* @OBSERVE\n",
    )
    .with_input_file("stata_authored.dta", dta_bytes.clone())
    .compare_dataset(true);

    let obs = run_case_from_env(&read_case, &store)
        .expect("Rustata must read Stata-authored .dta identically to Stata/SE 19.5");
    assert_eq!(
        obs.dataset.as_ref().unwrap().sort_keys,
        vec!["panel_id".to_string(), "time_id".to_string()]
    );

    // In live mode, also prove:
    // 1. Full round-trip: Stata writes -> Rustata use+save -> Stata reads (`: sortedby` preserved).
    // 2. Stata V118 `gen str1 s = "é"` (raw byte `[0xC3]`) round-trips through Rustata back to Stata.
    if mode == ExecutionMode::Live {
        let stata = LocalStataEngine::from_env().expect("live Stata");
        let rustata = RustataEngine::new();
        let resave_case = DiffCase::new(
            "dataset_dta_rustata_resave",
            "use \"stata_authored.dta\", clear\nsave \"rustata_resaved.dta\", replace\n* @OBSERVE\n",
        )
        .with_input_file("stata_authored.dta", dta_bytes)
        .capture_output_files(["rustata_resaved.dta"])
        .compare_dataset(true);

        let rustata_resaved = rustata
            .execute(&resave_case)
            .expect("Rustata use + save succeeds");
        let resaved_bytes = rustata_resaved
            .output_files
            .get("rustata_resaved.dta")
            .expect("rustata_resaved.dta created")
            .clone();

        let reload_case = DiffCase::new(
            "dataset_dta_stata_reloads_resaved",
            "use \"rustata_resaved.dta\", clear\n* @OBSERVE\n",
        )
        .with_input_file("rustata_resaved.dta", resaved_bytes)
        .compare_dataset(true);

        let stata_reloaded = stata
            .execute(&reload_case)
            .expect("Stata reloads Rustata-resaved .dta");
        let rustata_reloaded = rustata
            .execute(&reload_case)
            .expect("Rustata reloads Rustata-resaved .dta");
        assert_parity(&reload_case, &stata_reloaded, &rustata_reloaded).expect(
            "Stata and Rustata must agree identically after Stata -> Rustata -> Stata roundtrip",
        );

        // Raw non-UTF-8 byte string from Stata V118 (`gen str1 s = "é"` -> `[0xC3]`).
        let trunc_author = DiffCase::new(
            "dataset_dta_stata_trunc_utf8_author",
            "clear\nset obs 2\ngen str1 s = \"é\" in 1\nreplace s = \"a\" in 2\nsave \"trunc.dta\", replace\n* @OBSERVE\n",
        )
        .capture_output_files(["trunc.dta"]);
        let trunc_bytes = stata
            .execute(&trunc_author)
            .expect("Stata writes truncated str1")
            .output_files
            .remove("trunc.dta")
            .expect("trunc.dta captured");

        let trunc_resave = DiffCase::new(
            "dataset_dta_rustata_trunc_resave",
            "use \"trunc.dta\", clear\nsave \"trunc_out.dta\", replace\n* @OBSERVE\n",
        )
        .with_input_file("trunc.dta", trunc_bytes)
        .capture_output_files(["trunc_out.dta"])
        .compare_dataset(true);
        let rustata_trunc = rustata
            .execute(&trunc_resave)
            .expect("Rustata reads and saves V118 raw str1 bytes");
        assert_eq!(
            rustata_trunc.dataset.as_ref().unwrap().variables[0].values[0],
            CellValue::StrBytes(vec![0xC3])
        );
        let trunc_out_bytes = rustata_trunc
            .output_files
            .get("trunc_out.dta")
            .unwrap()
            .clone();

        let trunc_reload = DiffCase::new(
            "dataset_dta_stata_trunc_reload",
            "use \"trunc_out.dta\", clear\n* @OBSERVE\n",
        )
        .with_input_file("trunc_out.dta", trunc_out_bytes)
        .compare_dataset(true);
        let stata_trunc = stata
            .execute(&trunc_reload)
            .expect("Stata reloads Rustata raw str1");
        let rustata_trunc2 = rustata
            .execute(&trunc_reload)
            .expect("Rustata reloads raw str1");
        assert_parity(&trunc_reload, &stata_trunc, &rustata_trunc2)
            .expect("raw non-UTF-8 V118 str1 must round-trip byte-for-byte with Stata");
    }
}

#[test]
fn packed_all_27_missing_codes_and_wide_str_parity() {
    let mode = ExecutionMode::from_env().expect("valid RUSTATA_STATA_MODE");
    let n = 3 + StataMissing::ALL.len();
    let mut ds = StataDataset::with_obs(n);

    // Reverse order before sort so we exercise sort_key & missing ordering across all 27 codes.
    let mut b_vals = Vec::with_capacity(n);
    let mut i_vals = Vec::with_capacity(n);
    let mut l_vals = Vec::with_capacity(n);
    let mut f_vals = Vec::with_capacity(n);
    let mut d_vals = Vec::with_capacity(n);
    let mut s_narrow = Vec::with_capacity(n);
    let mut s_wide = Vec::with_capacity(n);

    for &m in StataMissing::ALL.iter().rev() {
        b_vals.push(PackedByte::missing(m));
        i_vals.push(PackedInt::missing(m));
        l_vals.push(PackedLong::missing(m));
        f_vals.push(PackedFloat::missing(m));
        d_vals.push(PackedDouble::missing(m));
        s_narrow.push(format!("m_{}", m.as_str()).into_bytes());
        s_wide.push(
            format!(
                "wide_missing_record_{}_padding_payload_1234567890",
                m.as_str()
            )
            .into_bytes(),
        );
    }
    b_vals.extend([
        PackedByte::finite(100),
        PackedByte::finite(0),
        PackedByte::finite(-127),
    ]);
    i_vals.extend([
        PackedInt::finite(32_740),
        PackedInt::finite(0),
        PackedInt::finite(-32_767),
    ]);
    l_vals.extend([
        PackedLong::finite(2_147_483_620),
        PackedLong::finite(0),
        PackedLong::finite(-2_147_483_647),
    ]);
    f_vals.extend([
        PackedFloat::finite(1.5_f32),
        PackedFloat::finite(-0.0_f32),
        PackedFloat::finite(-1.5_f32),
    ]);
    d_vals.extend([
        PackedDouble::finite(1e100),
        PackedDouble::finite(-0.0_f64),
        PackedDouble::finite(-1e100),
    ]);
    s_narrow.extend([b"zeta".to_vec(), vec![], vec![0xC3]]);
    s_wide.extend([
        b"wide_finite_record_with_length_over_32_bytes_to_use_arena_mode".to_vec(),
        vec![],
        vec![0xC3, b'_', b'w', b'i', b'd', b'e'],
    ]);

    ds.add_variable(StataVariable::new("b", ColumnData::Byte(b_vals.into())))
        .unwrap();
    ds.add_variable(StataVariable::new("i", ColumnData::Int(i_vals.into())))
        .unwrap();
    ds.add_variable(StataVariable::new("l", ColumnData::Long(l_vals.into())))
        .unwrap();
    ds.add_variable(StataVariable::new("f", ColumnData::Float(f_vals.into())))
        .unwrap();
    ds.add_variable(StataVariable::new("d", ColumnData::Double(d_vals.into())))
        .unwrap();
    ds.add_variable(StataVariable::new(
        "s16",
        ColumnData::Str(FixedStrColumn::from_bytes_iter(16, s_narrow)),
    ))
    .unwrap();
    ds.add_variable(StataVariable::new(
        "s64",
        ColumnData::Str(FixedStrColumn::from_bytes_iter(64, s_wide)),
    ))
    .unwrap();

    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("all27.dta");
    write_dta(&ds, &path).expect("write all27.dta");
    let bytes = fs::read(&path).expect("read all27.dta");

    let script = concat!(
        "use \"all27.dta\", clear\n",
        "sort d b i l f\n",
        "save \"all27_sorted.dta\", replace\n",
        "use \"all27_sorted.dta\", clear\n",
        "* @OBSERVE\n",
    );
    let case = DiffCase::new("packed_all_27_missing_codes_and_wide_str", script)
        .with_input_file("all27.dta", bytes)
        .compare_dataset(true);

    let rustata = RustataEngine::new();
    let rustata_obs = rustata
        .execute(&case)
        .expect("Rustata executes all-27 missing + wide str round-trip");
    assert_eq!(rustata_obs.dataset.as_ref().unwrap().n_obs, n);
    // Verify finite rows come first, then `.`, `.a` .. `.z` in exact order.
    let d_col = &rustata_obs.dataset.as_ref().unwrap().variables[4].values;
    assert_eq!(d_col[0], CellValue::Numeric(NumericCell::Finite(-1e100)));
    assert_eq!(d_col[1], CellValue::Numeric(NumericCell::Finite(0.0)));
    assert_eq!(d_col[2], CellValue::Numeric(NumericCell::Finite(1e100)));
    for (idx, tag) in StataMissing::ALL.iter().enumerate() {
        assert_eq!(
            d_col[3 + idx],
            CellValue::Numeric(NumericCell::Missing(
                MissingTag::parse_tag(tag.as_str()).expect("valid missing tag"),
            )),
            "missing sort position {idx}"
        );
    }

    if mode == ExecutionMode::Live {
        let stata = LocalStataEngine::from_env().expect("live Stata");
        let stata_obs = stata
            .execute(&case)
            .expect("Stata executes all-27 missing + wide str round-trip");
        assert_parity(&case, &stata_obs, &rustata_obs).expect(
            "Stata 19.5 and Rustata must agree identically on all 27 missing codes across all 5 numeric types + str16/str64",
        );
    }
}

fn build_synthetic_v110_pre113_dta() -> Vec<u8> {
    let mut out = Vec::new();
    // V110 header: ds_format=110, byteorder=2 (little-endian), filetype=1, unused=0, nvar=3, nobs=5
    out.extend_from_slice(&[110u8, 2, 1, 0]);
    out.extend_from_slice(&3u16.to_le_bytes());
    out.extend_from_slice(&5u32.to_le_bytes());
    out.extend_from_slice(&[0u8; 81]); // data_label
    out.extend_from_slice(&[0u8; 18]); // timestamp
    // V110 typlist: 'b'=98, 'i'=105, 'l'=108
    out.extend_from_slice(&[98u8, 105, 108]);
    // varlist: 33 bytes each
    for name in [b"b", b"i", b"l"] {
        let mut buf = [0u8; 33];
        buf[..name.len()].copy_from_slice(name);
        out.extend_from_slice(&buf);
    }
    // srtlist: (nvar + 1) * 2
    out.extend_from_slice(&[0u8; 8]);
    // fmtlist: 12 bytes each
    for fmt in [b"%8.0g".as_slice(), b"%8.0g", b"%12.0g"] {
        let mut buf = [0u8; 12];
        buf[..fmt.len()].copy_from_slice(fmt);
        out.extend_from_slice(&buf);
    }
    out.extend_from_slice(&[0u8; 3 * 33]); // lbllist
    out.extend_from_slice(&[0u8; 3 * 81]); // varlabels
    out.extend_from_slice(&[0u8; 5]); // expansion terminator
    for (b, i, l) in [
        (-128i8, -32_768i16, -2_147_483_648i32),
        (100, 32_740, 2_147_483_620),
        (101, 32_741, 2_147_483_621),
        (126, 32_766, 2_147_483_646),
        (127, 32_767, 2_147_483_647),
    ] {
        out.push(b as u8);
        out.extend_from_slice(&i.to_le_bytes());
        out.extend_from_slice(&l.to_le_bytes());
    }
    out
}

#[test]
fn pre113_dta_csv_rowrange_and_split_strl_regressions() {
    let mode = ExecutionMode::from_env().expect("valid RUSTATA_STATA_MODE");
    let rustata = RustataEngine::new();

    // 1. Pre-113 (V110) integers in modern sentinel range must promote losslessly (byte->int,
    // int->long, long->double), matching Stata 19.5 rather than turning into missing values.
    let v110_bytes = build_synthetic_v110_pre113_dta();
    let v110_case = DiffCase::new(
        "packed_pre113_v110_promotion",
        "use \"v110.dta\", clear\n* @OBSERVE\n",
    )
    .with_input_file("v110.dta", v110_bytes)
    .compare_dataset(true);
    let r_v110 = rustata
        .execute(&v110_case)
        .expect("Rustata loads pre-113 V110 with lossless promotion");
    let ds = r_v110.dataset.as_ref().unwrap();
    assert_eq!(
        ds.variables[0].storage_type,
        rustata_stata_test::StataStorageType::Int
    );
    assert_eq!(
        ds.variables[1].storage_type,
        rustata_stata_test::StataStorageType::Long
    );
    assert_eq!(
        ds.variables[2].storage_type,
        rustata_stata_test::StataStorageType::Double
    );
    assert_eq!(
        ds.variables[0].values[0],
        CellValue::Numeric(NumericCell::Finite(-128.0))
    );
    assert_eq!(
        ds.variables[0].values[2],
        CellValue::Numeric(NumericCell::Finite(101.0))
    );
    assert_eq!(
        ds.variables[0].values[3],
        CellValue::Numeric(NumericCell::Finite(126.0))
    );
    assert_eq!(
        ds.variables[0].values[4],
        CellValue::Numeric(NumericCell::Missing(MissingTag::Dot))
    );

    // 2. CSV `import delimited` with `varnames(2) rowrange(1:1)` must include row 1 in width
    // inference so `101` imports as finite `int` 101 rather than overflowing `byte` to `.`.
    let csv_case = DiffCase::new(
        "packed_csv_rowrange_width_inference",
        "import delimited \"d.csv\", varnames(2) rowrange(1:1) clear\n* @OBSERVE\n",
    )
    .with_input_file("d.csv", b"101,1\n1,2\n3,4\n".to_vec())
    .compare_dataset(true);
    let r_csv = rustata
        .execute(&csv_case)
        .expect("Rustata imports rowrange(1:1) without byte overflow");
    let csv_ds = r_csv.dataset.as_ref().unwrap();
    assert_eq!(
        csv_ds.variables[0].values[0],
        CellValue::Numeric(NumericCell::Finite(101.0))
    );

    // 3. `split` on a `strL` token > 2045 bytes promotes the split variable to `strL`.
    let split_script = concat!(
        "clear all\n",
        "set obs 1\n",
        "gen strL s = \"\"\n",
        "local big \"\"\n",
        "forvalues i = 1/205 {\n",
        "    local big \"`big'xxxxxxxxxx\"\n",
        "}\n",
        "replace s = \"`big' y\" in 1\n",
        "split s\n",
        "scalar l1 = strlen(s1[1])\n",
        "scalar l2 = strlen(s2[1])\n",
        "* @OBSERVE\n",
    );
    let split_case = DiffCase::new("packed_split_strl_over_2045", split_script)
        .require_scalars([scalar_key::scalar("l1"), scalar_key::scalar("l2")])
        .compare_dataset(true);
    let r_split = rustata
        .execute(&split_case)
        .expect("Rustata split promotes >2045-byte tokens to strL");
    assert_eq!(
        r_split.scalars.get("scalar(l1)"),
        Some(&ScalarValue::Float(2050.0))
    );
    assert_eq!(
        r_split.scalars.get("scalar(l2)"),
        Some(&ScalarValue::Float(1.0))
    );
    assert_eq!(
        r_split.dataset.as_ref().unwrap().variables[1].storage_type,
        rustata_stata_test::StataStorageType::StrL
    );

    if mode == ExecutionMode::Live {
        let stata = LocalStataEngine::from_env().expect("live Stata");
        let s_v110 = stata.execute(&v110_case).expect("Stata reads V110");
        assert_parity(&v110_case, &s_v110, &r_v110)
            .expect("V110 pre-113 promotion must match Stata 19.5");
        let s_split = stata.execute(&split_case).expect("Stata runs split strL");
        assert_parity(&split_case, &s_split, &r_split)
            .expect("split >2045 strL promotion must match Stata 19.5");
    }
}

#[test]
fn m3_multi_strl_writer_v117_cp1252_and_by_recall_shrink_parity() {
    let mode = ExecutionMode::from_env().expect("mode");
    let rustata = RustataEngine::new();
    let tmp = TempDir::new().expect("tempdir");

    // 1. Multi-strL V118 file written by Rustata (2 strL columns with shared duplicates, unique
    // values, empty strings, and binary payload) must load cleanly in Stata 19.5 (ascending
    // observation-major `(o, v)` GSO order).
    let mut ds = StataDataset::with_obs(5);
    ds.add_variable(StataVariable::new(
        "a",
        ColumnData::StrL(vec![
            StrLValue::Text("shared".to_string()),
            StrLValue::Text(String::new()),
            StrLValue::Text("alpha_3".to_string()),
            StrLValue::Text("shared".to_string()),
            StrLValue::Text("alpha_5".to_string()),
        ]),
    ))
    .unwrap();
    ds.add_variable(StataVariable::new(
        "b",
        ColumnData::StrL(vec![
            StrLValue::Text("beta_1".to_string()),
            StrLValue::Text("shared".to_string()),
            StrLValue::Text(String::new()),
            StrLValue::Text("beta_4".to_string()),
            StrLValue::Text("shared".to_string()),
        ]),
    ))
    .unwrap();
    let multi_path = tmp.path().join("multi_strl.dta");
    write_dta(&ds, &multi_path).expect("write multi-strL .dta");
    let multi_bytes = fs::read(&multi_path).expect("read multi-strL .dta");
    let multi_case = DiffCase::new(
        "m3_multi_strl_writer_readback",
        "use \"multi_strl.dta\", clear\n* @OBSERVE\n",
    )
    .with_input_file("multi_strl.dta", multi_bytes)
    .compare_dataset(true);
    let r_multi = rustata
        .execute(&multi_case)
        .expect("Rustata reads multi-strL");

    // 2. V117 `saveold, version(13)` + `use` preserves Windows-1252 "Â£".
    let cp1252_case = DiffCase::new(
        "m3_v117_cp1252_roundtrip",
        concat!(
            "clear all\n",
            "set obs 2\n",
            "gen str4 s = \"Â£\"\n",
            "replace s = \"ok\" in 2\n",
            "label variable s \"Â£ lbl\"\n",
            "saveold \"cp13.dta\", version(13) replace\n",
            "use \"cp13.dta\", clear\n",
            "local vl : variable label s\n",
            "scalar s_val = s[1]\n",
            "scalar s_lbl = \"`vl'\"\n",
            "* @OBSERVE\n",
        ),
    )
    .require_scalars([scalar_key::scalar("s_val"), scalar_key::scalar("s_lbl")])
    .compare_dataset(true);
    let r_cp = rustata
        .execute(&cp1252_case)
        .expect("Rustata V117 CP1252 roundtrip");
    assert_eq!(
        r_cp.scalars.get("scalar(s_val)"),
        Some(&ScalarValue::String("Â£".to_string()))
    );
    assert_eq!(
        r_cp.scalars.get("scalar(s_lbl)"),
        Some(&ScalarValue::String("Â£ lbl".to_string()))
    );

    // 3. `byable(recall)` + `preserve; keep in 1/5; marksample touse; count; restore` -> 4, 1, 0.
    let shrink_case = DiffCase::new(
        "m3_by_recall_shrink_clamp",
        concat!(
            "clear all\n",
            "set obs 12\n",
            "gen byte g = ceil(_n / 4)\n",
            "gen double x = _n\n",
            "program define _m3_shrink_p, byable(recall)\n",
            "    syntax varlist [if] [in]\n",
            "    preserve\n",
            "    keep in 1/5\n",
            "    marksample touse\n",
            "    quietly count if `touse'\n",
            "    local i = _byindex()\n",
            "    scalar c_`i' = r(N)\n",
            "    restore\n",
            "end\n",
            "bysort g: _m3_shrink_p x\n",
            "* @OBSERVE\n",
        ),
    )
    .require_scalars([
        scalar_key::scalar("c_1"),
        scalar_key::scalar("c_2"),
        scalar_key::scalar("c_3"),
    ]);
    let r_shrink = rustata
        .execute(&shrink_case)
        .expect("Rustata byable(recall) shrink clamp");
    assert_eq!(
        r_shrink.scalars.get("scalar(c_1)"),
        Some(&ScalarValue::Float(4.0))
    );
    assert_eq!(
        r_shrink.scalars.get("scalar(c_2)"),
        Some(&ScalarValue::Float(1.0))
    );
    assert_eq!(
        r_shrink.scalars.get("scalar(c_3)"),
        Some(&ScalarValue::Float(0.0))
    );

    if mode == ExecutionMode::Live {
        let stata = LocalStataEngine::from_env().expect("live Stata");
        let s_multi = stata
            .execute(&multi_case)
            .expect("Stata 19.5 must load Rustata multi-strL .dta without r(688)");
        assert_parity(&multi_case, &s_multi, &r_multi)
            .expect("multi-strL readback must match Stata 19.5");
        let s_cp = stata
            .execute(&cp1252_case)
            .expect("Stata 19.5 runs V117 CP1252 roundtrip");
        assert_parity(&cp1252_case, &s_cp, &r_cp)
            .expect("V117 CP1252 roundtrip must match Stata 19.5");
        let s_shrink = stata
            .execute(&shrink_case)
            .expect("Stata 19.5 runs byable(recall) shrink");
        assert_parity(&shrink_case, &s_shrink, &r_shrink)
            .expect("byable(recall) shrink counts must match Stata 19.5");
    }
}
