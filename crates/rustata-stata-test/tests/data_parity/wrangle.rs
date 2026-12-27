//! Differential coverage for dataset combination and reshaping: `merge` (1:1, m:1, 1:m,
//! m:m, `_n`; result codes 1-5 and their value labels under `update`/`update replace`; `assert()`
//! before `keep()`; uniqueness and type errors; tri-state `_est_<name>` estimation samples),
//! `append` (type widening, formats, labels, extended missing values, `generate()`/`keep()`/
//! `force`/`nolabel`), `by`/`bysort` (group-relative `_n`/`_N`/subscripts, sort validation and
//! `_rc` 5/190, recall commands), `collapse` (every statistic, weights, `cw`, errors), and
//! `reshape long`/`wide` (numeric and string `j`, multiple `i()`, `@` stubs, storage types,
//! extended missing values, labels, `ReS_*` characteristics, errors).
//!
//! Every input is generated at test time: datasets needing labels or display formats are written
//! from Rust (`write_dta`); the rest are built by the script itself. Stata's `sort` is not stable,
//! so scripts either use unique keys or compare tied rows as multisets (`unordered_tie_keys`).

use std::collections::BTreeMap;
use std::fs;

use rustata_kernel::StataMissing;
use rustata_kernel::dataset::{
    ColumnData, PackedByte, PackedDouble, PackedFloat, PackedInt, PackedLong, StataDataset,
    StataNum, StataValue, StataVariable, StrLValue, write_dta,
};
use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, scalar_key};

fn store() -> GoldenStore {
    GoldenStore::workspace_default()
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &store()).unwrap_or_else(|err| {
        panic!(
            "{}: Stata/SE 19.5 and Rustata must agree: {err}",
            case.case_id
        )
    });
}

/// Names of every `scalar NAME = ...` assignment in `script` (in order, deduplicated).
fn assigned_scalars(script: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in script.lines() {
        let Some(rest) = line.trim_start().strip_prefix("scalar ") else {
            continue;
        };
        let Some((name, _)) = rest.split_once('=') else {
            continue;
        };
        let name = name.trim();
        if !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !names.iter().any(|n| n == name)
        {
            names.push(name.to_string());
        }
    }
    names
}

/// Case comparing the final dataset (data, types, formats, labels, value labels,
/// characteristics, sort order) plus every assigned scalar.
fn data_case(case_id: &str, script: &str) -> DiffCase {
    let names = assigned_scalars(script);
    DiffCase::new(case_id, script)
        .require_scalars(names.iter().map(|n| scalar_key::scalar(n)))
        .compare_dataset(true)
}

// ---------------------------------------------------------------------------------------------
// Rust-built inputs
// ---------------------------------------------------------------------------------------------

fn byte(values: &[i8]) -> ColumnData {
    ColumnData::Byte(values.iter().copied().map(PackedByte::finite).collect())
}

fn int(values: &[i16]) -> ColumnData {
    ColumnData::Int(values.iter().copied().map(PackedInt::finite).collect())
}

fn long(values: &[i32]) -> ColumnData {
    ColumnData::Long(values.iter().copied().map(PackedLong::finite).collect())
}

fn float(values: &[f32]) -> ColumnData {
    ColumnData::Float(values.iter().copied().map(PackedFloat::finite).collect())
}

fn double(values: &[f64]) -> ColumnData {
    ColumnData::Double(values.iter().copied().map(PackedDouble::finite).collect())
}

fn strs(width: u16, values: &[&str]) -> ColumnData {
    ColumnData::fixed_strings(width, values.iter().copied())
}

fn strl(values: &[&str]) -> ColumnData {
    ColumnData::StrL(
        values
            .iter()
            .map(|v| StrLValue::Text((*v).to_string()))
            .collect(),
    )
}

/// `col` with `row` replaced by the missing value `tag`.
fn with_missing(mut col: ColumnData, row: usize, tag: StataMissing) -> ColumnData {
    col.set_value(row, StataValue::Numeric(StataNum::Missing(tag)))
        .expect("numeric column");
    col
}

fn var(name: &str, data: ColumnData) -> StataVariable {
    StataVariable::new(name, data)
}

fn var_meta(
    name: &str,
    label: Option<&str>,
    format: &str,
    value_label: Option<&str>,
    data: ColumnData,
) -> StataVariable {
    StataVariable::with_metadata(
        name,
        label.map(str::to_string),
        format,
        value_label.map(str::to_string),
        data,
    )
}

type ValueLabelSpec<'a> = (&'a str, &'a [(i32, &'a str)]);

fn dta(
    vars: Vec<StataVariable>,
    label: Option<&str>,
    value_labels: &[ValueLabelSpec<'_>],
) -> Vec<u8> {
    let n = vars.first().map_or(0, StataVariable::len);
    let mut ds = StataDataset::with_obs(n);
    for v in vars {
        ds.add_variable(v).expect("valid test variable");
    }
    for (name, entries) in value_labels {
        let map: BTreeMap<i32, String> = entries
            .iter()
            .map(|(k, v)| (*k, (*v).to_string()))
            .collect();
        ds.define_value_label(*name, map);
    }
    ds.set_dataset_label(label.map(str::to_string));
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("input.dta");
    write_dta(&ds, &path).expect("write test dta");
    fs::read(&path).expect("read test dta")
}

// ===========================================================================
// merge
// ===========================================================================

/// Master and using datasets sharing key `id`, a promoted string `s`, and a promoted, labeled
/// `common`; `y` exists only in the using data.
fn merge_inputs(case: DiffCase) -> DiffCase {
    let master = dta(
        vec![
            var("id", float(&[4.0, 1.0, 3.0, 2.0])),
            var("s", strs(3, &["m4", "m1", "m3", "m2"])),
            var("x", byte(&[40, 10, 30, 20])),
            var_meta(
                "common",
                Some("master common"),
                "%8.0g",
                Some("cl"),
                byte(&[4, 1, 3, 2]),
            ),
        ],
        Some("master data"),
        &[
            ("cl", &[(1, "one"), (2, "two")]),
            ("shared", &[(1, "master shared")]),
        ],
    );
    let using = dta(
        vec![
            var("id", float(&[6.0, 3.0, 5.0, 4.0])),
            var("s", strs(8, &["using6", "using3", "using5", "using4"])),
            var_meta(
                "common",
                Some("using common"),
                "%12.0g",
                Some("ul2"),
                long(&[1006, 1003, 1005, 1004]),
            ),
            var_meta(
                "y",
                Some("using y"),
                "%10.0g",
                Some("ul"),
                double(&[1.0, 0.25, 0.75, 0.5]),
            ),
        ],
        Some("using data"),
        &[
            ("ul", &[(1, "a")]),
            ("ul2", &[(1003, "x")]),
            ("cl", &[(1, "USING one")]),
            ("shared", &[(1, "using shared")]),
        ],
    );
    case.with_input_file("mdata.dta", master)
        .with_input_file("udata.dta", using)
}

#[test]
fn merge_one_to_one_promotion_metadata_and_labels() {
    let script = r#"use mdata, clear
merge 1:1 id using udata
scalar n = _N
"#;
    run(&merge_inputs(data_case(
        "wrangle_merge_1to1_promotion_labels",
        script,
    )));
}

#[test]
fn merge_keepusing_generate_nolabel() {
    let script = r#"use mdata, clear
merge 1:1 id using udata, keepusing(y id) generate(src) nolabel noreport nonotes
"#;
    run(&merge_inputs(data_case(
        "wrangle_merge_keepusing_gen_nolabel",
        script,
    )));
}

#[test]
fn merge_nogenerate_keep_master_match_declares_sort() {
    let script = r#"use mdata, clear
merge 1:1 id using udata, nogenerate keep(master match)
scalar n = _N
"#;
    run(&merge_inputs(data_case(
        "wrangle_merge_nogen_keep_sorted",
        script,
    )));
}

#[test]
fn merge_key_and_common_type_promotion() {
    let script = r#"clear
set obs 3
gen long id = cond(_n == 3, 70000, _n + 1)
gen double v = _n / 3
gen str7 t = "using" + string(_n)
save u, replace
clear
set obs 3
gen byte id = _n
gen int v = _n * 100
gen str2 t = "m" + string(_n)
merge 1:1 id using u
"#;
    run(&data_case("wrangle_merge_type_promotion", script));
}

#[test]
fn merge_string_key_with_sorted_option() {
    let script = r#"clear
set obs 3
gen str2 k = "k" + string(_n)
gen v = _n
sort k
save us, replace
clear
set obs 3
gen str3 k = "k" + string(_n + 1)
gen w = _n * 2
sort k
merge 1:1 k using us, sorted
"#;
    run(&data_case("wrangle_merge_string_key_sorted", script));
}

#[test]
fn merge_many_to_one_with_master_and_using_only_keys() {
    let script = r#"clear
set obs 3
gen id = _n
gen str5 name = "n" + string(_n)
save lookup, replace
clear
set obs 7
gen id = cond(_n <= 3, 1, cond(_n <= 5, 2, 4))
gen k = 8 - _n
merge m:1 id using lookup
"#;
    run(&data_case("wrangle_merge_many_to_one", script).unordered_tie_keys(["id"]));
}

#[test]
fn merge_one_to_many_appends_extra_using_rows() {
    let script = r#"clear
set obs 5
gen id = cond(_n <= 3, 1, cond(_n == 4, 2, 5))
gen z = _n
sort id z
save many, replace
clear
set obs 3
gen id = 4 - _n
gen m = id * 10
merge 1:m id using many
"#;
    run(&data_case("wrangle_merge_one_to_many", script));
}

#[test]
fn merge_many_to_many_reuses_last_record_of_shorter_group() {
    let script = r#"clear
set obs 5
gen id = cond(_n <= 3, 1, 2)
gen u = _n
sort id u
save mm_u, replace
clear
set obs 4
gen id = cond(_n <= 2, 1, cond(_n == 3, 2, 3))
gen m = _n
sort id m
merge m:m id using mm_u
"#;
    run(&data_case("wrangle_merge_many_to_many", script));
}

#[test]
fn merge_by_observation_number() {
    let script = r#"clear
set obs 2
gen y = _n * 5
save u, replace
clear
set obs 3
gen x = _n
merge 1:1 _n using u
"#;
    run(&data_case("wrangle_merge_by_n", script));
}

#[test]
fn merge_uniqueness_rc459() {
    let script = r#"clear
set obs 3
gen id = 1
save u, replace
clear
set obs 3
gen id = 4 - _n
capture merge m:1 id using u
scalar rc_m1 = _rc
capture merge 1:1 id using u
scalar rc_11_using = _rc
capture merge 1:m id using u
scalar rc_1m_ok = _rc
use u, clear
capture merge 1:m id using u
scalar rc_1m_master = _rc
capture merge 1:1 id using u
scalar rc_11_master = _rc
capture merge m:m id using u
scalar rc_mm = _rc
"#;
    run(&data_case("wrangle_merge_uniqueness_rc459", script));
}

#[test]
fn merge_preexisting_merge_variable_rc110() {
    let script = r#"clear
set obs 3
gen id = _n
save u, replace
gen _merge = 7
save u_has, replace
clear
set obs 3
gen id = 4 - _n
capture merge 1:1 id using u_has
scalar rc_using_has = _rc
gen _merge = 1
capture merge 1:1 id using u
scalar rc_pre = _rc
gen v = 0
capture merge 1:1 id using u, gen(v)
scalar rc_gen_exists = _rc
merge 1:1 id using u, gen(mm)
merge 1:1 id using u, nogen
scalar n = _N
"#;
    run(&data_case("wrangle_merge_preexisting_merge_rc110", script));
}

#[test]
fn merge_option_and_input_errors() {
    let script = r#"clear
set obs 2
gen str1 id = string(_n)
save us, replace
clear
set obs 2
gen id = _n
gen str1 v = "a"
save un, replace
clear
set obs 2
gen id = 3 - _n
gen v = 2
capture merge 1:1 id using un, replace
scalar rc_replace = _rc
capture merge 1:1 id using un, keep(bogus)
scalar rc_keep = _rc
capture merge 1:1 id using un, keepusing(nosuch)
scalar rc_keepusing = _rc
capture merge 1:1 id using nofile
scalar rc_nofile = _rc
capture merge 1:1 nokey using un
scalar rc_nokey = _rc
capture merge 1:1 id using us
scalar rc_keytype = _rc
capture merge 1:1 id using un
scalar rc_vartype = _rc
gen negid = -id
sort negid
capture merge 1:1 id using un, sorted
scalar rc_sorted = _rc
merge 1:1 id using un, force
scalar n = _N
"#;
    run(&data_case("wrangle_merge_errors", script));
}

/// Master/using pair exercising every update outcome: missing-updated (`.` and `.a`), conflicts
/// (numeric and string), using missing (never an update), master-only and using-only rows.
const UPDATE_SETUP: &str = r#"clear
set obs 6
gen id = _n
gen a = cond(_n == 1, 1, cond(_n == 2, 5, cond(_n == 3, 3, cond(_n == 4, 7, cond(_n == 5, 9, .b)))))
gen str2 s = cond(_n == 3, "", cond(_n == 4, "p", "q"))
gen b = 1
save u, replace
clear
set obs 7
gen id = _n
gen a = cond(_n == 1, ., cond(_n == 2, 5, cond(_n == 3, .a, cond(_n == 4, ., cond(_n == 5, 8, 2)))))
gen str2 s = cond(_n == 3, "x", cond(_n == 4, "", "q"))
gen b = cond(_n == 5, ., 1)
replace id = 9 in 7
"#;

#[test]
fn merge_update_codes_and_labels() {
    let script = format!("{UPDATE_SETUP}merge 1:1 id using u, update\n");
    run(&data_case("wrangle_merge_update_codes", &script));
}

#[test]
fn merge_update_replace_codes() {
    let script = format!("{UPDATE_SETUP}merge 1:1 id using u, update replace\n");
    run(&data_case("wrangle_merge_update_replace_codes", &script));
}

#[test]
fn merge_update_keep_result_codes() {
    let script = format!(
        "{UPDATE_SETUP}merge 1:1 id using u, update keep(match_update match_con 1)\nscalar n = _N\n"
    );
    run(&data_case("wrangle_merge_update_keep_codes", &script));
}

#[test]
fn merge_assert_is_evaluated_before_keep() {
    let script = r#"clear
set obs 3
gen id = _n
save u, replace
clear
set obs 2
gen id = 3 - _n
gen x = id * 10
capture merge 1:1 id using u, assert(match) keep(match)
scalar rc = _rc
count if _merge == 2
scalar n_using_only = r(N)
scalar n = _N
"#;
    run(&data_case("wrangle_merge_assert_before_keep", script));
}

#[test]
fn merge_assert_failure_without_generated_variable() {
    let script = r#"clear
set obs 3
gen id = _n
save u, replace
clear
set obs 2
gen id = 3 - _n
capture merge 1:1 id using u, nogenerate assert(master match)
scalar rc = _rc
"#;
    run(&data_case("wrangle_merge_assert_nogen", script));
}

#[test]
fn merge_assert_passing_then_keep() {
    let script = r#"clear
set obs 3
gen id = _n
save u, replace
clear
set obs 2
gen id = 3 - _n
merge 1:1 id using u, assert(match using) keep(match)
scalar n = _N
"#;
    run(&data_case("wrangle_merge_assert_pass_keep", script));
}

#[test]
fn merge_tristate_estimation_sample_through_sort_and_restore() {
    let script = r#"clear
set obs 4
gen id = _n + 3
gen w = _n
save u, replace
clear
set obs 6
gen id = _n
gen x = _n
gen y = 2 * x + mod(_n, 3)
regress y x if id != 2
estimates store pre
merge 1:1 id using u
gen es_merge = e(sample)
count if e(sample)
scalar es_after_merge = r(N)
count if missing(_est_pre)
scalar est_missing = r(N)
gen negid = -id
sort negid
count if e(sample)
scalar es_after_sort = r(N)
estimates restore pre
count if e(sample)
scalar es_after_restore = r(N)
count if _est_pre == 1
scalar est_one = r(N)
count if missing(_est_pre)
scalar est_missing_after = r(N)
"#;
    run(&data_case("wrangle_merge_est_tristate", script).require_sample(true));
}

#[test]
fn merge_one_to_many_extra_rows_leave_active_sample() {
    let script = r#"clear
set obs 4
gen id = cond(_n <= 3, 1, 2)
gen z = _n
sort id z
save u, replace
clear
set obs 2
gen id = _n
gen y = _n
gen x = _n * 3 + (_n == 2)
quietly regress x y
estimates store pre
merge 1:m id using u
gen es = e(sample)
"#;
    run(&data_case("wrangle_merge_1m_extra_rows_esample", script).require_sample(true));
}

// ===========================================================================
// append
// ===========================================================================

fn append_inputs(case: DiffCase) -> DiffCase {
    let master = dta(
        vec![
            var_meta("b1", Some("master b1"), "%5.0f", None, byte(&[1, 2])),
            var("b2", byte(&[1, 2])),
            var("i1", int(&[1, 2])),
            var("l1", long(&[1, 2])),
            var("l2", int(&[1, 2])),
            var("f1", float(&[1.0, 2.0])),
            var("b3", byte(&[1, 2])),
            var("s1", strs(3, &["abc", "abc"])),
            var("s2", strs(3, &["abc", "abc"])),
            var_meta("s3", None, "%-5s", None, strs(3, &["abc", "x"])),
            var_meta("s4", None, "%20s", None, strs(3, &["abc", "y"])),
            var_meta("lx", None, "%9.0g", Some("lx"), float(&[1.0, 2.0])),
            var("nolab", float(&[1.0, 2.0])),
        ],
        Some("master label"),
        &[("lx", &[(1, "m-one")])],
    );
    let using = dta(
        vec![
            var("b1", with_missing(int(&[300, 0]), 1, StataMissing::A)),
            var("b2", with_missing(long(&[70000, 0]), 1, StataMissing::Z)),
            var("i1", with_missing(float(&[1.5, 0.0]), 1, StataMissing::Dot)),
            var("l1", with_missing(float(&[2.5, 0.0]), 1, StataMissing::B)),
            var("l2", long(&[3, 4])),
            var(
                "f1",
                with_missing(double(&[1.0 / 3.0, 0.0]), 1, StataMissing::C),
            ),
            var("b3", float(&[0.5, 1.0])),
            var("s1", strs(10, &["abcdefghij", ""])),
            var("s2", strl(&["a long text", ""])),
            var("s3", strs(12, &["abcdefghijkl", "z"])),
            var("s4", strs(12, &["abcdefghijkl", "w"])),
            var_meta("lx", None, "%9.0g", Some("lx"), float(&[1.0, 1.0])),
            var_meta("nolab", None, "%9.0g", Some("lu"), float(&[1.0, 1.0])),
            var_meta(
                "newv",
                Some("new from using"),
                "%6.2f",
                Some("lnew"),
                float(&[7.0, 8.0]),
            ),
        ],
        Some("using label"),
        &[
            ("lx", &[(1, "u-one")]),
            ("lu", &[(1, "u")]),
            ("lnew", &[(7, "seven")]),
        ],
    );
    case.with_input_file("am.dta", master)
        .with_input_file("au.dta", using)
}

#[test]
fn append_widening_formats_labels_and_missing_tags() {
    let script = r#"use am, clear
append using au, generate(src)
scalar n = _N
"#;
    run(&append_inputs(data_case("wrangle_append_widening", script)));
}

#[test]
fn append_nolabel_keeps_attachments() {
    let script = r#"use am, clear
append using au, nolabel nonotes
"#;
    run(&append_inputs(data_case("wrangle_append_nolabel", script)));
}

#[test]
fn append_into_empty_dataset() {
    let script = r#"clear
append using au
"#;
    run(&append_inputs(data_case(
        "wrangle_append_empty_master",
        script,
    )));
}

#[test]
fn append_multiple_files_generate_and_keep() {
    let script = r#"clear
set obs 2
gen x = _n
gen z = _n * 10
gen q = 1
save a1, replace
clear
set obs 1
gen z = 99
gen x = 5
gen r = 3
save a2, replace
clear
set obs 2
gen x = -_n
gen m = 0
append using a1 a2, gen(src) keep(x z)
"#;
    run(&data_case("wrangle_append_multi_gen_keep", script));
}

/// `append, generate()` stores source ordinals in the smallest type whose finite range holds
/// them: 100 files fit a `byte`, while 101 (`.` in a `byte`) and 127..130 (`.z` and beyond)
/// need an `int`, and every ordinal stays distinct and nonmissing.
#[test]
fn append_generate_ordinals_beyond_byte_range() {
    let script = r#"clear
set obs 1
gen x = 0
forvalues i = 1/130 {
    quietly replace x = `i'
    quietly save f`i', replace
}
local files100
forvalues i = 1/100 {
    local files100 `files100' f`i'
}
local files101 `files100' f101
local files130 `files101'
forvalues i = 102/130 {
    local files130 `files130' f`i'
}
clear
set obs 1
gen x = 0
append using `files100', generate(src)
local t100 : type src
scalar s_t100 = "`t100'"
scalar s_max100 = src[_N]
scalar s_n100 = _N
clear
set obs 1
gen x = 0
append using `files101', generate(src)
local t101 : type src
scalar s_t101 = "`t101'"
scalar s_max101 = src[_N]
scalar s_miss101 = missing(src[_N])
clear
set obs 1
gen x = 0
append using `files130', generate(src)
local t130 : type src
scalar s_t130 = "`t130'"
count if src != x
scalar s_mismatch = r(N)
count if missing(src)
scalar s_missing = r(N)
scalar s_127 = src[128]
scalar s_128 = src[129]
scalar s_130 = src[131]
"#;
    run(&data_case("wrangle_append_generate_ordinals_int", script));
}

#[test]
fn append_errors_and_force() {
    let script = r#"clear
set obs 1
gen x = 1
save e1, replace
clear
set obs 1
gen str1 x = "a"
gen y = 2
save e2, replace
clear
set obs 2
gen x = _n
capture append using e1 e2, keep(y)
scalar rc_keep = _rc
capture append using e2
scalar rc_type = _rc
capture append using nofile
scalar rc_nofile = _rc
gen src = 0
capture append using e1, gen(src)
scalar rc_gen = _rc
drop src
scalar n_unchanged = _N
append using e1 e2, force
scalar n = _N
"#;
    run(&data_case("wrangle_append_errors_force", script));
}

#[test]
fn append_rows_are_outside_estimation_samples() {
    let script = r#"clear
set obs 2
gen x = _n + 10
gen y = 1
save more, replace
clear
set obs 4
gen x = _n
gen y = 2 * x + (_n == 2)
regress y x
estimates store pre
append using more
gen es = e(sample)
count if missing(_est_pre)
scalar est_missing = r(N)
estimates restore pre
count if e(sample)
scalar es_restored = r(N)
"#;
    run(&data_case("wrangle_append_esample", script).require_sample(true));
}

// ===========================================================================
// by / bysort
// ===========================================================================

#[test]
fn by_group_relative_n_subscripts_and_if() {
    let script = r#"clear
set obs 7
gen g = cond(_n <= 3, 2, cond(_n <= 5, 1, 3))
gen x = 8 - _n
bysort g (x): gen n = _n
by g: gen N = _N
by g: gen lag = x[_n-1]
by g: gen first = x[1]
by g: gen last = x[_N]
by g: gen c = _n if x > 3
by g: gen cN = _N if x > 3
by g: replace c = -c if _n == _N
by g x, sort: gen n2 = _n
by g (x), sort: gen n3 = _N
sort g x
bysort g: gen kept = _n
"#;
    run(&data_case("wrangle_by_group_relative", script));
}

#[test]
fn by_sort_validation_and_rc190() {
    let script = r#"clear
set obs 4
gen g = cond(_n <= 2, 2, 1)
gen x = 5 - _n
capture by g: gen y = 1
scalar rc_unsorted = _rc
capture bysort g: gen z = 1 in 1/2
scalar rc_in = _rc
capture by g: quietly gen q = 1
scalar rc_prefix = _rc
capture by g: describe
scalar rc_describe = _rc
capture by g: display 1
scalar rc_display = _rc
capture by g: sort x
scalar rc_sort = _rc
capture by nosuch: gen w = 1
scalar rc_novar = _rc
capture by g (x): gen v = 1
scalar rc_notsorted_x = _rc
capture by g: assert x > 2
scalar rc_assert = _rc
capture by g, rc0: assert x > 2
scalar rc_assert_rc0 = _rc
"#;
    run(&data_case("wrangle_by_errors", script).unordered_tie_keys(["g"]));
}

#[test]
fn by_drop_and_keep_are_group_relative() {
    let script = r#"clear
set obs 8
gen g = cond(_n <= 3, 1, cond(_n <= 6, 2, 3))
gen x = _n * _n
sort g x
by g: drop if _n == 1 & _N > 1
by g: keep if _n == _N | x > 20
"#;
    run(&data_case("wrangle_by_drop_keep", script));
}

#[test]
fn by_recall_commands_leave_last_group_results() {
    let script = r#"clear
set obs 6
gen g = cond(_n <= 2, 1, cond(_n <= 4, 2, 3))
gen x = _n * _n
sort g
by g: count if x > 4
scalar n_last = r(N)
by g: summarize x
scalar mean_last = r(mean)
scalar sd_last = r(sd)
scalar N_last = r(N)
by g: count
scalar count_last = r(N)
by g: list x
"#;
    run(&data_case("wrangle_by_recall", script));
}

#[test]
fn aie167_by_masked_and_recall_marksample_live_parity() {
    let script = r#"clear all
set obs 20
gen int g = cond(_n <= 6, 1, cond(_n <= 12, 2, cond(_n <= 18, 3, 4)))
gen double x = mod(_n * 7, 11) + 0.5 * _n
gen double y = 1.0 + 2.5 * x + 0.3 * g + sin(_n)
gen byte flag = (_n != 2 & _n != 15)
gen double w = 1.0 + mod(_n, 3)

// 1. Masked `by:` with `if` and exact full-length `e(sample)`.
bysort g (x): regress y x if flag
gen byte es1 = e(sample)
scalar b1 = _b[x]
scalar c1 = _b[_cons]
scalar n1 = e(N)

// 2. Last group has only 1 finite observation (`r(2001)` skipped); group 3's `e(b)` and `e(N)` survive.
replace y = . if _n == 20
bysort g (x): regress y x
scalar b2 = _b[x]
scalar n2 = e(N)

// 3. `rc0` with an empty-sample group (`r(2000)` on group 2) and non-empty final group 4.
replace y = 1.0 + 2.5 * x + 0.3 * g + sin(_n) if _n == 20
replace flag = 0 if g == 2
bysort g (x), rc0: regress y x if flag
gen byte es3 = e(sample)
scalar b3 = _b[x]
scalar n3 = e(N)

// 4. `r(2000)` on the final group clears `e()` (`e(N)` missing) and `e(sample)` is all zero.
bysort g (x), rc0: regress y x if flag & g <= 3
gen byte es4 = e(sample)
scalar n4_is_miss = missing(e(N))

// 5. `byable(recall)` program with `marksample` (default + `noby`), weights, and `_by*()` functions.
program define mybyrec, byable(recall) rclass
    syntax varlist(min=2) [if] [in] [aw]
    marksample touse
    marksample touse_all, noby
    quietly count if `touse'
    return scalar n_grp = r(N)
    quietly count if `touse_all'
    return scalar n_all = r(N)
    return scalar by_flag = _by()
    return scalar by_idx = _byindex()
    return scalar by_n1 = _byn1()
    return scalar by_n2 = _byn2()
end
bysort g (x): mybyrec y x if flag [aw=w]
scalar rec_ngrp = r(n_grp)
scalar rec_nall = r(n_all)
scalar rec_flag = r(by_flag)
scalar rec_idx = r(by_idx)
scalar rec_n1 = r(by_n1)
scalar rec_n2 = r(by_n2)
"#;
    run(&data_case("aie167_by_masked_and_recall_marksample", script)
        .require_scalars([
            "scalar(b1)",
            "scalar(c1)",
            "scalar(n1)",
            "scalar(b2)",
            "scalar(n2)",
            "scalar(b3)",
            "scalar(n3)",
            "scalar(n4_is_miss)",
            "scalar(rec_ngrp)",
            "scalar(rec_nall)",
            "scalar(rec_flag)",
            "scalar(rec_idx)",
            "scalar(rec_n1)",
            "scalar(rec_n2)",
        ])
        .tolerances(1e-10, 1e-10));
}

// ===========================================================================
// collapse
// ===========================================================================

fn collapse_input(case: DiffCase) -> DiffCase {
    let data = dta(
        vec![
            var_meta(
                "g",
                Some("group var"),
                "%8.0g",
                Some("lg"),
                byte(&[1, 1, 1, 1, 2, 2, 2]),
            ),
            var_meta(
                "xb",
                Some("byte x"),
                "%4.1f",
                None,
                byte(&[1, 2, 3, 4, 5, 6, 7]),
            ),
            var(
                "xd",
                double(&[
                    1.0 / 3.0,
                    2.0 / 3.0,
                    1.0,
                    4.0 / 3.0,
                    5.0 / 3.0,
                    2.0,
                    7.0 / 3.0,
                ]),
            ),
            var("xi", int(&[100, 200, 300, 400, 500, 600, 700])),
            var(
                "xl",
                long(&[
                    100_000, 200_000, 300_000, 400_000, 500_000, 600_000, 700_000,
                ]),
            ),
            var("p01", byte(&[0, 1, 1, 0, 1, 1, 1])),
            var("sx", strs(4, &["a", "bb", "ccc", "dddd", "e", "ff", "ggg"])),
        ],
        Some("collapse me"),
        &[("lg", &[(1, "G1")]), ("lx", &[(1, "one")])],
    );
    case.with_input_file("cdata.dta", data)
}

#[test]
fn collapse_every_statistic_types_labels_formats() {
    let script = r#"use cdata, clear
collapse (mean) mb=xb md=xd mi=xi ml=xl (sum) sb=xb sd2=xd si=xi sl=xl (count) cb=xb (min) minb=xb mini=xi (max) maxd=xd (first) fb=xb fs=sx (last) ll=xl ls=sx (median) medb=xb medi=xi (p25) p25b=xb (p1) p1b=xb (p99) p99b=xb (iqr) iqrb=xb (sd) sdb=xb sdd=xd (rawsum) rsb=xb (firstnm) fnm=xb (lastnm) lnm=xi (semean) seb=xb (sebinomial) sbin=p01 (sepoisson) spois=xi, by(g)
"#;
    run(&collapse_input(data_case(
        "wrangle_collapse_all_stats",
        script,
    )));
}

#[test]
fn collapse_default_mean_without_by() {
    let script = r#"use cdata, clear
collapse xb xd (p50) xi
"#;
    run(&collapse_input(data_case(
        "wrangle_collapse_default_mean",
        script,
    )));
}

const WEIGHT_SETUP: &str = r#"clear
set obs 9
gen g = cond(_n <= 4, 1, cond(_n <= 8, 2, 3))
gen x = _n * _n
gen w = cond(_n == 1, 0, mod(_n, 3) + 1)
replace x = . in 6
"#;

#[test]
fn collapse_frequency_weights() {
    let script = format!(
        "{WEIGHT_SETUP}collapse (mean) m=x (sum) s=x (rawsum) rs=x (count) c=x (sd) sd=x (semean) se=x (median) med=x (p25) p25=x (iqr) iqr=x (first) f=x (sepoisson) sp=x (sebinomial) sb=x [fw=w], by(g)\n"
    );
    run(&data_case("wrangle_collapse_fweight", &script));
}

#[test]
fn collapse_analytic_weights() {
    let script = format!(
        "{WEIGHT_SETUP}collapse (mean) m=x (sum) s=x (rawsum) rs=x (count) c=x (sd) sd=x (semean) se=x (median) med=x (p75) p75=x (min) mn=x (first) f=x [aw=w], by(g)\n"
    );
    run(&data_case("wrangle_collapse_aweight", &script));
}

#[test]
fn collapse_probability_weights() {
    let script = format!(
        "{WEIGHT_SETUP}collapse (mean) m=x (sum) s=x (rawsum) rs=x (count) c=x (median) med=x (p10) p10=x (max) mx=x (last) l=x [pw=w], by(g)\n"
    );
    run(&data_case("wrangle_collapse_pweight", &script));
}

#[test]
fn collapse_importance_weights() {
    let script = format!(
        "{WEIGHT_SETUP}collapse (mean) m=x (sum) s=x (rawsum) rs=x (count) c=x (sd) sd=x (median) med=x (p90) p90=x [iw=w], by(g)\n"
    );
    run(&data_case("wrangle_collapse_iweight", &script));
}

#[test]
fn collapse_missing_groups_single_obs_and_strings() {
    let script = r#"clear
set obs 8
gen g = cond(_n <= 3, 1, cond(_n <= 5, 2, cond(_n <= 6, 3, .)))
gen x = cond(_n == 4 | _n == 5, ., _n)
gen y = cond(_n == 1, ., _n * 2)
gen str3 s = cond(_n == 2 | _n == 1, "", "s" + string(_n))
collapse (sum) sx=x (rawsum) rx=x (count) cx=x (mean) mx=x (sd) sdx=x (iqr) iqx=x (median) mdx=x (first) fs=s (last) lsv=s (firstnm) fnms=s (lastnm) lnms=s (min) mny=y, by(g)
"#;
    run(&data_case("wrangle_collapse_missing_groups", script));
}

#[test]
fn collapse_casewise_if_and_string_by() {
    let script = r#"clear
set obs 8
gen str2 g = cond(_n <= 4, "b", "a")
gen x = cond(_n == 2, ., _n)
gen y = cond(_n == 7, ., _n * 2)
collapse (mean) mx=x my=y (count) cx=x cy=y if _n <= 7, by(g) cw
"#;
    run(&data_case("wrangle_collapse_cw_if", script));
}

#[test]
fn collapse_in_range_multiple_by() {
    let script = r#"clear
set obs 8
gen a = cond(_n <= 4, 1, 2)
gen b = mod(_n, 2)
gen x = _n
collapse (sum) x (max) mx=x in 2/7, by(b a) fast
"#;
    run(&data_case("wrangle_collapse_in_multi_by", script));
}

#[test]
fn collapse_errors_leave_data_unchanged() {
    let script = r#"clear
set obs 4
gen g = cond(_n <= 2, 1, 2)
gen x = _n
gen w = 1
gen str1 s = "a"
capture collapse (sd) x [pw=w], by(g)
scalar rc_sd_pw = _rc
capture collapse (semean) x [pw=w], by(g)
scalar rc_semean_pw = _rc
capture collapse (sebinomial) x [aw=w], by(g)
scalar rc_seb_aw = _rc
capture collapse (sepoisson) x [aw=w], by(g)
scalar rc_sep_aw = _rc
capture collapse (semean) x [iw=w], by(g)
scalar rc_semean_iw = _rc
capture collapse (sepoisson) x [pw=w]
scalar rc_sep_pw = _rc
capture collapse (mean) s, by(g)
scalar rc_str_mean = _rc
capture collapse (count) s
scalar rc_str_count = _rc
capture collapse (min) s
scalar rc_str_min = _rc
capture collapse (mean) g=x, by(g)
scalar rc_target_by = _rc
capture collapse (mean) a=x (sd) a=x
scalar rc_dup_target = _rc
capture collapse (mean) gm=g, by(g)
scalar rc_source_by = _rc
capture collapse (p12.5) x
scalar rc_pfrac = _rc
capture collapse (foo) x
scalar rc_badstat = _rc
capture collapse (mean) nosuch
scalar rc_nosource = _rc
capture collapse (mean) x if x > 10
scalar rc_noobs = _rc
collapse (sd) x [iw=w], by(g)
scalar n = _N
"#;
    run(&data_case("wrangle_collapse_errors", script));
}

// ===========================================================================
// reshape
// ===========================================================================

#[test]
fn reshape_long_types_missing_tags_labels_and_chars() {
    let wide = dta(
        vec![
            var(
                "id",
                with_missing(float(&[3.0, 1.0, 0.0, 2.0]), 2, StataMissing::Dot),
            ),
            var_meta("inc80", None, "%8.0g", Some("l80"), byte(&[1, 2, 3, 4])),
            var_meta(
                "inc81",
                Some("income 81"),
                "%10.0g",
                None,
                double(&[1.0 / 3.0, 2.0 / 3.0, 1.0, 0.5]),
            ),
            var_meta(
                "inc82",
                None,
                "%9.1f",
                Some("l82"),
                with_missing(int(&[100, 0, 300, 400]), 1, StataMissing::A),
            ),
            var("ue80", strs(2, &["a3", "a1", "a9", "a2"])),
            var("ue81", strs(5, &["bb3", "bb1", "bb9", "bb2"])),
            var("incx", float(&[9.0, 8.0, 7.0, 6.0])),
            var_meta(
                "sex",
                Some("Sex"),
                "%9.0g",
                None,
                float(&[1.0, 1.0, 0.0, 0.0]),
            ),
        ],
        Some("wide data"),
        &[("l80", &[(1, "one")]), ("l82", &[(100, "hundred")])],
    );
    let script = r#"use wdata, clear
reshape long inc ue, i(id) j(year)
"#;
    run(&data_case("wrangle_reshape_long_basic", script).with_input_file("wdata.dta", wide));
}

#[test]
fn reshape_long_string_j_multiple_i() {
    let script = r#"clear
set obs 3
gen a = cond(_n == 3, 2, 1)
gen b = cond(_n == 1, 1, 2)
gen xhi = _n
gen xlo = _n * 10
gen xmid = .
gen keep = 4 - _n
reshape long x, i(a b) j(lvl) string
"#;
    run(&data_case("wrangle_reshape_long_string_j", script));
}

#[test]
fn reshape_long_at_stub_and_default_j() {
    let script = r#"clear
set obs 2
gen id = 3 - _n
gen inc1r = _n
gen inc2r = _n * 2
gen v101 = 1
gen v40000 = 2
reshape long inc@r, i(id)
"#;
    run(&data_case("wrangle_reshape_long_at_default_j", script));
}

#[test]
fn reshape_long_j_storage_widens_with_values() {
    let script = r#"clear
set obs 2
gen id = 3 - _n
gen v101 = 1
gen v40000 = 2
gen int w101 = 7
reshape long v w, i(id) j(t)
"#;
    run(&data_case("wrangle_reshape_long_j_long_type", script));
}

#[test]
fn reshape_wide_labels_formats_and_chars() {
    let long_data = dta(
        vec![
            var(
                "id",
                with_missing(float(&[2.0, 2.0, 2.0, 1.0, 1.0, 0.0]), 5, StataMissing::Dot),
            ),
            var("year", float(&[80.0, 81.0, 83.0, 80.0, 83.0, 80.0])),
            var_meta(
                "inc",
                Some("income"),
                "%6.0f",
                Some("linc"),
                with_missing(byte(&[1, 2, 3, 4, 6, 9]), 2, StataMissing::B),
            ),
            var("s", strs(3, &["s1", "s2", "s3", "s4", "s6", "s9"])),
            var_meta(
                "sex",
                Some("Sex"),
                "%9.0g",
                None,
                float(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]),
            ),
        ],
        Some("long data"),
        &[("linc", &[(1, "one")])],
    );
    let script = r#"use ldata, clear
reshape wide inc s, i(id) j(year)
"#;
    run(&data_case("wrangle_reshape_wide_basic", script).with_input_file("ldata.dta", long_data));
}

#[test]
fn reshape_wide_string_j_multiple_i() {
    let script = r#"clear
set obs 5
gen a = cond(_n <= 2, 1, 2)
gen b = 7
gen str2 t = cond(mod(_n, 2) == 1, "hi", "lo")
replace t = "md" in 5
gen x = _n
gen other = a * 10
reshape wide x, i(a b) j(t) string
"#;
    run(&data_case("wrangle_reshape_wide_string_j", script));
}

#[test]
fn reshape_round_trip_restores_variable_label() {
    let long_data = dta(
        vec![
            var("id", float(&[1.0, 1.0, 2.0, 2.0])),
            var("t", float(&[1.0, 2.0, 1.0, 2.0])),
            var_meta(
                "x",
                Some("the x"),
                "%9.0g",
                None,
                float(&[1.0, 2.0, 3.0, 4.0]),
            ),
        ],
        None,
        &[],
    );
    let script = r#"use rt, clear
reshape wide x, i(id) j(t)
reshape long x, i(id) j(t)
"#;
    run(&data_case("wrangle_reshape_round_trip", script).with_input_file("rt.dta", long_data));
}

#[test]
fn reshape_long_errors() {
    let script = r#"clear
set obs 3
gen id = 4 - _n
gen x1 = _n
gen str1 y1 = "a"
gen y2 = 1
gen t = 1
capture reshape long x, j(z)
scalar rc_noi = _rc
capture reshape long x, i(nosuch) j(z)
scalar rc_noivar = _rc
capture reshape long x, i(id) j(t)
scalar rc_jexists = _rc
drop t
capture reshape long q, i(id) j(z)
scalar rc_nostub = _rc
capture reshape long y, i(id) j(z)
scalar rc_mixed = _rc
gen x = 0
capture reshape long x, i(id) j(z)
scalar rc_longexists = _rc
drop x
replace id = 1
capture reshape long x, i(id) j(z)
scalar rc_nonunique = _rc
"#;
    run(&data_case("wrangle_reshape_long_errors", script).unordered_tie_keys(["id"]));
}

#[test]
fn reshape_long_error_leaves_partial_chars() {
    let script = r#"clear
set obs 3
gen id = 4 - _n
gen x1 = _n
capture reshape long q, i(id) j(t)
scalar rc = _rc
"#;
    run(&data_case("wrangle_reshape_long_partial_chars", script));
}

#[test]
fn reshape_wide_errors() {
    let script = r#"clear
set obs 4
gen id = cond(_n == 2 | _n == 4, 1, 2)
gen t = cond(_n <= 2, 1, 2)
gen x = _n
capture reshape wide x, i(id)
scalar rc_noj = _rc
capture reshape wide x, j(t)
scalar rc_noi = _rc
capture reshape wide x, i(id) j(nosuch)
scalar rc_nojvar = _rc
capture reshape wide q, i(id) j(t)
scalar rc_nostub = _rc
capture reshape wide x, i(id) j(t) string
scalar rc_string_opt = _rc
replace t = . in 1
capture reshape wide x, i(id) j(t)
scalar rc_missj = _rc
replace t = 2.5 in 1
capture reshape wide x, i(id) j(t)
scalar rc_fracj = _rc
replace t = 1 in 1
gen x1 = 0
capture reshape wide x, i(id) j(t)
scalar rc_exists = _rc
drop x1
gen z = _n
capture reshape wide x, i(id) j(t)
scalar rc_notconst = _rc
"#;
    run(&data_case("wrangle_reshape_wide_errors", script));
}

#[test]
fn reshape_wide_string_j_requires_string_option() {
    let script = r#"clear
set obs 4
gen id = cond(_n == 2 | _n == 4, 1, 2)
gen str1 t = cond(_n <= 2, "a", "b")
gen x = _n
capture reshape wide x, i(id) j(t)
scalar rc = _rc
"#;
    run(&data_case("wrangle_reshape_wide_strj_rc109", script));
}

#[test]
fn reshape_wide_duplicate_i_j_rc9() {
    let script = r#"clear
set obs 4
gen id = cond(_n == 2 | _n == 4, 1, 2)
gen t = 1
gen x = _n
capture reshape wide x, i(id) j(t)
scalar rc = _rc
"#;
    run(&data_case("wrangle_reshape_wide_dup_rc9", script).unordered_tie_keys(["id", "t"]));
}
