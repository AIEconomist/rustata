//! Differential parity coverage for Surface-4 Data I/O & Wrangling P1 root-cause classes, verified
//! against live StataNow/SE 19.5:
//!
//! - **S4-P1-1 (`merge`):** `update` / `update replace` across the full extended-missing matrix
//!   (`. `, `.a`..`.z`, finite, `""`, `" "`, `strL`), multi-variable update+conflict priority
//!   (`_merge == 5` while still applying updates), `1:1`/`1:m`/`m:1`/`m:m`/`1:1 _n`, missing
//!   keys, `force` with extended missings, `noupdate`/`noreplace`/`noreport`/`keep()`/`assert()`,
//!   and `float`/`double` promotion.
//! - **S4-P1-2 (`reshape`):** two-phase numeric `reshape long` suffix matching — leading-zero
//!   variables (`x01`, `x02`, `x00`, `x010`) contribute numeric `j` values in discovery while
//!   binding strictly to canonical wide names (`x1`, `x2`, `x0`, `x10`), leaving leading-zero
//!   variables untouched (and isolated from type/label promotion), plus `@` stubs, underscore
//!   stubs, multi-stub, `string` round-trips, explicit `j(var values)`, non-numeric `r(498)`,
//!   and zero-obs `r(3301)`.
//! - **S4-P1-3 (`import delimited`):** header-only CSVs (`N = 0`) and exact auto-header
//!   detection, whitespace-only cells preserved as strings (never numeric `.`), untrimmed vs
//!   padded extended missings and `NaN`/`Infinity`, 40+ header sanitization cases (leading
//!   digits/punctuation, Unicode, duplicates/`v#` chains and collisions, reserved words,
//!   `_cons`/`_se`, `case()`, 80-byte variable labels), delimiter auto-detection and `collapse`,
//!   `bindquotes(loose|strict)`, blank-line physical indexing for `varnames(k)`, and numeric
//!   storage-type inference (`asfloat`/`asdouble`).
//! - **S4-P1-4 (`collapse`):** all 20 statistics on all-missing and mixed groups with extended
//!   missing values (`.`, `.a`..`.z`) — preserving exact Stata ordering for `(min)`/`(max)` and
//!   row order for `(firstnm)`/`(lastnm)` when a group has no nonmissing values — across all 5
//!   numeric storage types, strings, all 4 weight types (including zero/missing/negative `iw`),
//!   `cw`, `if`/`in`, and no-`by()`.

use crate::data_glue_fn_parity::{data_case, run};

// ===========================================================================
// merge update / update replace with extended missings & strings
// ===========================================================================

#[test]
fn fuzz_s4_merge_numeric_ext_missing_matrix_plain_update_replace() {
    let setup = r#"clear
set obs 36
gen int id = _n
gen double x = .
local vals "10 20 . .a .b .z"
local row = 1
foreach mv of local vals {
    foreach uv of local vals {
        qui replace x = `mv' in `row'
        local ++row
    }
}
save "m_mat.dta", replace

clear
set obs 36
gen int id = _n
gen double x = .
local row = 1
foreach mv of local vals {
    foreach uv of local vals {
        qui replace x = `uv' in `row'
        local ++row
    }
}
save "u_mat.dta", replace
"#;

    let script = format!(
        r#"{setup}
use "m_mat.dta", clear
merge 1:1 id using "u_mat.dta"
rename x x_plain
rename _merge m_plain
save "acc.dta", replace

use "m_mat.dta", clear
merge 1:1 id using "u_mat.dta", noupdate
rename x x_noup
rename _merge m_noup
merge 1:1 id using "acc.dta", nogenerate
save "acc.dta", replace

use "m_mat.dta", clear
merge 1:1 id using "u_mat.dta", update noreplace
rename x x_upd
rename _merge m_upd
merge 1:1 id using "acc.dta", nogenerate
save "acc.dta", replace

use "m_mat.dta", clear
merge 1:1 id using "u_mat.dta", update replace
rename x x_rep
rename _merge m_rep
merge 1:1 id using "acc.dta", nogenerate
sort id
"#
    );
    run(&data_case("fuzz_s4_merge_num_matrix", 0, &script));
}

#[test]
fn fuzz_s4_merge_string_and_strl_update_replace() {
    let script = r#"clear
set obs 16
gen int id = _n
gen str4 s = ""
local row = 1
forvalues mi = 1/4 {
    forvalues ui = 1/4 {
        local mv = cond(`mi'==1, "", cond(`mi'==2, " ", cond(`mi'==3, "a", "b")))
        qui replace s = "`mv'" in `row'
        local ++row
    }
}
save "ms.dta", replace

clear
set obs 16
gen int id = _n
gen str4 s = ""
local row = 1
forvalues mi = 1/4 {
    forvalues ui = 1/4 {
        local uv = cond(`ui'==1, "", cond(`ui'==2, " ", cond(`ui'==3, "a", "b")))
        qui replace s = "`uv'" in `row'
        local ++row
    }
}
save "us.dta", replace

use "ms.dta", clear
merge 1:1 id using "us.dta", update
rename s s_upd
rename _merge m_upd
save "sacc.dta", replace

use "ms.dta", clear
merge 1:1 id using "us.dta", update replace
rename s s_rep
rename _merge m_rep
merge 1:1 id using "sacc.dta", nogenerate
sort id
save "sacc.dta", replace

* str1 "" vs str5 "     " and strL promotion under update replace
clear
set obs 5
gen int id = _n
gen str1 sp = cond(_n==1, "", cond(_n==2, "a", " "))
gen str2 sl = cond(_n==1, "", cond(_n==2, "a", cond(_n==3, "b", cond(_n==4, "", " "))))
save "msl.dta", replace

clear
set obs 5
gen int id = _n
gen str5 sp = cond(_n==1, "     ", cond(_n==2, "     ", ""))
gen strL sl = cond(_n==1, "long_u1", cond(_n==2, "", cond(_n==3, "long_u3", cond(_n==4, "", "x"))))
save "usl.dta", replace

use "msl.dta", clear
merge 1:1 id using "usl.dta", update replace
rename _merge m_sl
merge 1:1 id using "sacc.dta", nogenerate
sort id
"#;
    run(&data_case("fuzz_s4_merge_str_strl", 0, script));
}

#[test]
fn fuzz_s4_merge_multi_var_conflicts_1m_m1_mm_pos_and_missing_keys() {
    let script = r#"* 1:m with all 5 _merge codes and multi-var update+conflict priority
clear
set obs 4
gen int id = _n
gen int mseq = _n
gen double x = cond(_n==1, 1, cond(_n==2, .b, cond(_n==3, 10, .a)))
gen double y = cond(_n==1, 100, cond(_n==2, 200, cond(_n==3, .a, 400)))
save "m1m.dta", replace

clear
set obs 6
gen int id = cond(_n<=2, 2, cond(_n<=4, 3, cond(_n==5, 4, 5)))
gen int useq = _n
gen double x = cond(_n==1, .a, cond(_n==2, .b, cond(_n==3, 99, cond(_n==4, 10, cond(_n==5, ., 50)))))
gen double y = cond(_n==1, 200, cond(_n==2, 200, cond(_n==3, .z, cond(_n==4, .a, cond(_n==5, 400, 500)))))
save "u1m.dta", replace

use "m1m.dta", clear
merge 1:m id using "u1m.dta", update
sort id mseq useq
scalar n_1m_upd = _N
count if _merge == 4
scalar c4_1m = r(N)
count if _merge == 5
scalar c5_1m = r(N)
* On conflict row (id==3, useq==3), x stays 10 (conflict) while y IS updated .a -> .z!
scalar y_conflict_row_upd = y[4]
scalar x_conflict_row_upd = x[4]

use "m1m.dta", clear
merge 1:m id using "u1m.dta", update replace
sort id mseq useq
scalar x_conflict_row_rep = x[4]
scalar y_conflict_row_rep = y[4]

* m:1 with extended missing updates
use "u1m.dta", clear
merge m:1 id using "m1m.dta", update
sort id useq mseq
count if _merge == 4
scalar c4_m1 = r(N)

* m:m with extended missing updates
clear
set obs 3
gen int id = 1
gen int mseq = _n
gen double x = cond(_n==1, .b, cond(_n==2, .a, 10))
save "mmm.dta", replace
clear
set obs 2
gen int id = 1
gen int useq = _n
gen double x = cond(_n==1, .a, .)
save "umm.dta", replace
use "mmm.dta", clear
merge m:m id using "umm.dta", update
sort id mseq useq
scalar mm_x1 = x[1]
scalar mm_x2 = x[2]
scalar mm_m1 = _merge[1]
scalar mm_m2 = _merge[2]

* 1:1 _n with extended missing updates
use "mmm.dta", clear
rename id mid
merge 1:1 _n using "umm.dta", update
scalar pos_m1 = _merge[1]
scalar pos_m2 = _merge[2]
scalar pos_m3 = _merge[3]

* Extended missing values in the KEY variable itself
clear
set obs 4
gen double k = cond(_n==1, 1, cond(_n==2, ., cond(_n==3, .a, .b)))
gen double x = cond(_n==1, .a, cond(_n==2, .b, cond(_n==3, ., 10)))
save "mk.dta", replace
clear
set obs 4
gen double k = cond(_n==1, 1, cond(_n==2, ., cond(_n==3, .a, .c)))
gen double x = cond(_n==1, .b, cond(_n==2, ., cond(_n==3, .z, 20)))
save "uk.dta", replace
use "mk.dta", clear
merge 1:1 k using "uk.dta", update
sort k
"#;
    run(&data_case("fuzz_s4_merge_multi_modes_keys", 15, script));
}

#[test]
fn fuzz_s4_merge_options_force_keep_assert_float_double_and_errors() {
    let script = r#"* force + update with extended missings against type-mismatched using vars
clear
set obs 5
gen int id = _n
gen double x = cond(_n==1, .a, cond(_n==2, ., cond(_n==3, .z, cond(_n==4, 7, .b))))
gen str4 s = cond(_n==1, "", cond(_n==2, "hi", cond(_n==3, "", cond(_n==4, "ok", " "))))
save "mf.dta", replace
clear
set obs 5
gen int id = _n
gen str4 x = cond(_n==3, "", "abc")
gen double s = cond(_n==3, .a, 9)
save "uf.dta", replace
use "mf.dta", clear
merge 1:1 id using "uf.dta", update force noreport
sort id
scalar f_m1 = _merge[1]
scalar f_m2 = _merge[2]
scalar f_m3 = _merge[3]
scalar f_m4 = _merge[4]
scalar f_x1_is_dot = (x[1] == .)

* assert() and keep() with extended-missing updates
clear
set obs 3
gen int id = _n
gen double x = cond(_n==1, .a, cond(_n==2, .b, 5))
save "ma.dta", replace
clear
set obs 3
gen int id = _n
gen double x = cond(_n==1, .b, cond(_n==2, ., 5))
save "ua.dta", replace

use "ma.dta", clear
cap merge 1:1 id using "ua.dta", update assert(match)
scalar rc_assert_fail = _rc

use "ma.dta", clear
cap merge 1:1 id using "ua.dta", update noupdate
scalar rc_upd_noup = _rc
cap merge 1:1 id using "ua.dta", noupdate replace
scalar rc_noup_rep = _rc
cap merge 1:1 id using "ua.dta", update replace noreplace
scalar rc_rep_norep = _rc

use "ma.dta", clear
merge 1:1 id using "ua.dta", update assert(match match_update) keep(match_update) gen(mres) noreport
sort id
scalar keep_upd_n = _N

* float vs double precision + extended missings under update replace
clear
set obs 6
gen int id = _n
gen float x = cond(_n==1, 0.5, cond(_n==2, 0.1, cond(_n==3, .a, cond(_n==4, .b, cond(_n==5, ., 3)))))
save "mfd.dta", replace
clear
set obs 6
gen int id = _n
gen double x = cond(_n==1, 0.5, cond(_n==2, 0.1, cond(_n==3, .a, cond(_n==4, .c, cond(_n==5, .z, .a)))))
save "ufd.dta", replace
use "mfd.dta", clear
merge 1:1 id using "ufd.dta", update replace
sort id
"#;
    run(&data_case("fuzz_s4_merge_opts_force_float", 10, script));
}

// ===========================================================================
// reshape long / wide leading-zero suffix state machine
// ===========================================================================

#[test]
fn fuzz_s4_reshape_long_leading_zeros_numeric_only_and_mixed() {
    let only_lead0 = r#"clear
set obs 2
gen int id = _n
gen x01 = _n * 10
gen x02 = _n * 20
gen x001 = _n * 30
reshape long x, i(id) j(t)
"#;
    run(&data_case("fuzz_s4_reshape_only_lead0", 0, only_lead0));

    let mixed = r#"clear
set obs 2
gen int id = _n
gen x0 = _n
gen x00 = _n + 10
gen x01 = _n + 20
gen x1 = _n + 30
gen x10 = _n + 40
gen x010 = _n + 50
reshape long x, i(id) j(t)
"#;
    run(&data_case("fuzz_s4_reshape_mixed_lead0", 0, mixed));

    let zero_only = r#"clear
set obs 2
gen int id = _n
gen x00 = _n * 5
gen x000 = _n * 6
reshape long x, i(id) j(t)
"#;
    run(&data_case("fuzz_s4_reshape_zero_lead0", 0, zero_only));
}

#[test]
fn fuzz_s4_reshape_long_at_underscore_multi_stub_and_type_isolation() {
    let at_stub = r#"clear
set obs 2
gen int id = _n
gen x0y = _n
gen x00y = _n + 10
gen x01y = _n + 20
gen x1y = _n + 30
gen x10y = _n + 40
reshape long x@y, i(id) j(t)
"#;
    run(&data_case("fuzz_s4_reshape_at_lead0", 0, at_stub));

    let multi_and_types = r#"clear
set obs 2
gen int id = _n
gen str3 x00 = "abc"
gen double x01 = 1.5
gen byte x10 = _n
gen double y01 = _n * 10
gen byte y02 = _n * 20
reshape long x y, i(id) j(t)
"#;
    run(&data_case(
        "fuzz_s4_reshape_multi_type_iso",
        0,
        multi_and_types,
    ));

    let under_and_ivar = r#"clear
set obs 2
gen int id = _n
gen x_0 = _n
gen x_01 = _n * 10
gen x_1 = _n * 100
reshape long x_, i(id) j(t)
scalar n_under = _N

clear
set obs 2
gen int x1 = _n
gen x01 = _n * 10
gen x2 = _n * 20
reshape long x, i(x1) j(t)
"#;
    run(&data_case("fuzz_s4_reshape_under_ivar", 1, under_and_ivar));
}

#[test]
fn fuzz_s4_reshape_long_explicit_j_and_string_roundtrip() {
    let explicit_j = r#"clear
set obs 2
gen int id = _n
gen x01 = _n * 10
gen x02 = _n * 20
gen x2 = _n * 25
gen x3 = _n * 30
reshape long x, i(id) j(t 01 02 3)
"#;
    run(&data_case("fuzz_s4_reshape_explicit_lead0", 0, explicit_j));

    let string_rt = r#"clear
set obs 12
gen int id = cond(_n <= 6, 1, 2)
gen str3 t = ""
replace t = "00"  if mod(_n-1, 6) == 0
replace t = "01"  if mod(_n-1, 6) == 1
replace t = "02"  if mod(_n-1, 6) == 2
replace t = "1"   if mod(_n-1, 6) == 3
replace t = "010" if mod(_n-1, 6) == 4
replace t = "10"  if mod(_n-1, 6) == 5
gen double x = _n
replace x = .a in 2
replace x = .z in 9
reshape wide x, i(id) j(t) string
reshape long x, i(id) j(t) string
"#;
    run(&data_case("fuzz_s4_reshape_string_rt", 0, string_rt));
}

#[test]
fn fuzz_s4_reshape_errors_nonnumeric_zero_obs_and_neg_wide() {
    let script = r#"clear
set obs 2
gen int id = _n
gen xa = 1
gen xb = 2
cap reshape long x, i(id) j(t)
scalar rc_xa_xb = _rc

clear
set obs 2
gen int id = _n
gen x_1 = 1
gen x_2 = 2
cap reshape long x, i(id) j(t)
scalar rc_x_1 = _rc

clear
set obs 2
gen int id = _n
gen x1a = 1
cap reshape long x, i(id) j(t)
scalar rc_x1a = _rc

clear
set obs 2
gen int id = _n
gen z = 1
cap reshape long x, i(id) j(t)
scalar rc_novars = _rc

clear
set obs 2
gen int id = _n
gen x = 0
gen x01 = 1
cap reshape long x, i(id) j(t)
scalar rc_x_exists = _rc

clear
set obs 0
gen int id = .
gen x01 = .
gen x1 = .
cap reshape long x, i(id) j(t)
scalar rc_zero_obs = _rc

clear
set obs 2
gen int id = 1
gen int t = cond(_n==1, -1, 1)
gen x = _n
cap reshape wide x, i(id) j(t)
scalar rc_wide_neg = _rc
"#;
    run(&data_case("fuzz_s4_reshape_errors", 7, script));
}

// ===========================================================================
// import delimited header-only, whitespace, headers, types, delimiters
// ===========================================================================

#[test]
fn fuzz_s4_import_header_only_and_auto_detection() {
    let files: Vec<(&str, Vec<u8>)> = vec![
        ("hdr_only.csv", b"a,b,c\n".to_vec()),
        ("hdr_only_nonl.csv", b"a,b,c".to_vec()),
        ("hdr_only_crlf.csv", b"a,b,c\r\n".to_vec()),
        (
            "hdr_only_bom.csv",
            b"\xef\xbb\xbf1st col,a-b,2020\n".to_vec(),
        ),
        ("hdr_only_mixed.csv", b"1,b,3\n".to_vec()),
        ("hdr_only_res.csv", b"if,in,1st col,2020\n".to_vec()),
        ("hdr_only_under.csv", b"_,__\n".to_vec()),
        ("hdr_only_1u2.csv", b"1_2,3_4\n".to_vec()),
        ("one_num.csv", b"1,2,3\n".to_vec()),
        ("one_dot.csv", b".,.,.\n".to_vec()),
        ("one_ext.csv", b".a,.b\n".to_vec()),
        ("one_empty.csv", b",,\n".to_vec()),
        ("one_spaces.csv", b"  ,  \n".to_vec()),
        ("one_punct.csv", b"!,?\n".to_vec()),
        ("one_1dash2.csv", b"1-2,3-4\n".to_vec()),
        ("one_if_in.csv", b"if,in\n".to_vec()),
        ("one_nan.csv", b"NaN,1\n".to_vec()),
        ("two_str.csv", b"Boston,MA\nNewark,NJ\n".to_vec()),
        ("str_spaces.csv", b"a,b\n  ,  \n".to_vec()),
        ("str_1num.csv", b"a,b\n1,hello\n2,world\n".to_vec()),
        ("blank_v3.csv", b"\n\na,b\n1,2\n".to_vec()),
        ("v2_eof.csv", b"a,b\n".to_vec()),
        ("empty.csv", b"".to_vec()),
    ];

    let script = r#"clear
import delimited using "hdr_only.csv", clear
scalar n_hdr_only = _N
scalar k_hdr_only = c(k)

import delimited using "hdr_only_nonl.csv", clear
scalar n_hdr_nonl = _N
scalar k_hdr_nonl = c(k)

import delimited using "hdr_only_crlf.csv", clear
scalar n_hdr_crlf = _N
scalar k_hdr_crlf = c(k)

import delimited using "hdr_only_nonl.csv", varnames(nonames) clear
scalar n_hdr_nonames = _N

import delimited using "hdr_only_mixed.csv", clear
scalar n_hdr_mixed = _N

import delimited using "hdr_only_res.csv", clear
scalar n_hdr_res = _N

import delimited using "hdr_only_under.csv", clear
scalar n_hdr_under = _N

import delimited using "hdr_only_1u2.csv", clear
scalar n_hdr_1u2 = _N

import delimited using "one_num.csv", clear
scalar n_one_num = _N
import delimited using "one_dot.csv", clear
scalar n_one_dot = _N
import delimited using "one_ext.csv", clear
scalar n_one_ext = _N
import delimited using "one_empty.csv", clear
scalar n_one_empty = _N
import delimited using "one_spaces.csv", clear
scalar n_one_spaces = _N
import delimited using "one_punct.csv", clear
scalar n_one_punct = _N
import delimited using "one_1dash2.csv", clear
scalar n_one_1dash2 = _N
import delimited using "one_if_in.csv", clear
scalar n_one_if_in = _N
import delimited using "one_nan.csv", clear
scalar n_one_nan = _N
import delimited using "two_str.csv", clear
scalar n_two_str = _N
import delimited using "str_spaces.csv", clear
scalar n_str_spaces = _N
import delimited using "str_1num.csv", clear
scalar n_str_1num = _N
import delimited using "blank_v3.csv", varnames(3) clear
scalar n_blank_v3 = _N
import delimited using "v2_eof.csv", varnames(2) clear
scalar n_v2_eof = _N
scalar k_v2_eof = c(k)
import delimited using "empty.csv", clear
scalar n_empty = _N
scalar k_empty = c(k)

* Final dataset inspected byte-for-byte: header-only BOM with leading digits & punctuation
import delimited using "hdr_only_bom.csv", clear
"#;
    let mut case = data_case("fuzz_s4_import_header_only_auto", 28, script);
    for (name, bytes) in files {
        case = case.with_input_file(name, bytes);
    }
    run(&case);
}

#[test]
fn fuzz_s4_import_whitespace_cells_quotes_and_missings() {
    let csv_ws = concat!(
        "c_unq2,c_unq1,c_emp,c_q2,c_qemp,c_tab,c_nbsp,c_padn,c_pads\n",
        "1,1,1,1,1,1,1, 42 , foo \n",
        "  , ,,\"  \",\"\",\t,\u{00a0},\t7\t,\" bar \"\n"
    )
    .as_bytes()
    .to_vec();

    let csv_miss = concat!(
        "m1,m2,m3,m4,m5,m6,m7,m8,m9,m10,m11,m12\n",
        "., . ,.a, .a ,.a\t,\".z\",.A,.aa,NaN,nan,-Infinity,NA\n",
        "1,1,1,1,1,1,1,1,1,1,1,1\n"
    )
    .as_bytes()
    .to_vec();

    let csv_nl = b"a,b\n1,\"line1\nline2\"\n2,ok\n".to_vec();

    let script = r#"clear
import delimited using "miss.csv", clear
scalar m3_is_a = (m3[1] == .a)
scalar m4_is_dot = (m4[1] == .)
scalar m5_is_dot = (m5[1] == .)
scalar m6_is_z = (m6[1] == .z)
scalar m9_is_dot = (m9[1] == .)
scalar m11_is_dot = (m11[1] == .)
scalar m10_is_str = (m10[1] == "nan")
scalar m12_is_str = (m12[1] == "NA")

import delimited using "nl.csv", clear
scalar n_loose_nl = _N
import delimited using "nl.csv", bindquotes(strict) clear
scalar n_strict_nl = _N

* Final dataset inspected byte-for-byte: whitespace-only & padded cells
import delimited using "ws.csv", clear
"#;
    let case = data_case("fuzz_s4_import_ws_miss_quotes", 10, script)
        .with_input_file("ws.csv", csv_ws)
        .with_input_file("miss.csv", csv_miss)
        .with_input_file("nl.csv", csv_nl);
    run(&case);
}

#[test]
fn fuzz_s4_import_header_sanitization_unicode_reserved_and_labels() {
    let hdr_main = concat!(
        "1st col,2020,2020_sales,123abc,123_abc,_123,_,__,",
        "a-b,c d,e.f,g/h,i+j,k%l,m@n,o#p,q(1),",
        "1.5a,1-2a,-1a,1 2a, 1 2a,",
        "café,Éclair,ΑΒΓ,日本語,123é,a—b,",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_1,aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa_2,",
        "xaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n",
        "1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31\n"
    )
    .as_bytes()
    .to_vec();

    let hdr_reserved = concat!(
        "if,in,byte,int,long,float,double,str,strL,strl,STRL,str0,str1,str2045,",
        "_n,_N,_b,_coef,_pi,_pred,_rc,using,with,_all,_skip\n",
        "1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25\n"
    )
    .as_bytes()
    .to_vec();

    let hdr_dups = b"a,a,v2,v3,v4,a,123,v8\n1,2,3,4,5,6,7,8\n".to_vec();
    let hdr_vcol = b"v2,123\n1,2\n".to_vec();
    let hdr_cons = b"_cons,x\n1,2\n".to_vec();
    let hdr_se = b"_se,x\n1,2\n".to_vec();
    let hdr_case = b"MyVar,IF,Byte,strL,STRL,_N,_CONS,_SE,1st Col\n1,2,3,4,5,6,7,8,9\n".to_vec();

    let script = r#"clear
cap import delimited using "vcol.csv", clear
scalar rc_vcol = _rc
cap import delimited using "cons.csv", clear
scalar rc_cons = _rc
cap import delimited using "se.csv", clear
scalar rc_se = _rc

import delimited using "dups.csv", clear
scalar k_dups = c(k)

import delimited using "case.csv", case(preserve) clear
scalar k_case_preserve = c(k)
scalar v_cons_ok = _CONS[1]
scalar v_se_ok = _SE[1]

import delimited using "reserved.csv", clear
scalar k_reserved = c(k)
scalar v_str_ok = str[1]
scalar v_strl_ok = strl[1]

import delimited using "main.csv", clear
"#;
    let case = data_case("fuzz_s4_import_headers_labels", 10, script)
        .with_input_file("main.csv", hdr_main)
        .with_input_file("reserved.csv", hdr_reserved)
        .with_input_file("dups.csv", hdr_dups)
        .with_input_file("vcol.csv", hdr_vcol)
        .with_input_file("cons.csv", hdr_cons)
        .with_input_file("se.csv", hdr_se)
        .with_input_file("case.csv", hdr_case);
    run(&case);
}

#[test]
fn fuzz_s4_import_delimiters_and_numeric_types() {
    let csv_types = concat!(
        "b1,i1,l1,d1,f1,f2,i_dot,sci_i,sci_d,mix_lf,mix_df\n",
        "100,101,2147483620,2147483621,1.5,1.23456789,5.0,1e5,1e20,2147483620,2147483621\n",
        "-127,-128,-2147483647,-2147483648,1d2,-0,1.0,100,1e20,1.5,1.5\n"
    )
    .as_bytes()
    .to_vec();

    let csv_semi = b"a;b;c\n1;2;3\n".to_vec();
    let csv_pipe = b"a;b|c\n1;2|3\n".to_vec();
    let csv_sp_col = b"a  b   c\n1  2   3\n".to_vec();
    let csv_v1_if = b"if,in\n1,2\n".to_vec();
    let csv_v1_num = b"2020,2021\n1,2\n".to_vec();

    let script = r#"clear
import delimited using "semi.csv", clear
scalar k_semi = c(k)
import delimited using "pipe.csv", clear
scalar k_pipe = c(k)
scalar pipe_c = c[1]
import delimited using "spcol.csv", delimiter(" ", collapse) clear
scalar k_spcol = c(k)
scalar spcol_c = c[1]

import delimited using "v1_if.csv", varnames(1) clear
scalar v1_if_is_str = (v1[1] == "1")
import delimited using "v1_num.csv", varnames(1) clear
local t_v1_num : type v1
scalar v1_num_is_int = ("`t_v1_num'" == "int")

import delimited using "types.csv", asdouble clear
local t_asdbl : type f1
scalar asdbl_ok = ("`t_asdbl'" == "double")

import delimited using "types.csv", clear
"#;
    let case = data_case("fuzz_s4_import_delims_types", 8, script)
        .with_input_file("types.csv", csv_types)
        .with_input_file("semi.csv", csv_semi)
        .with_input_file("pipe.csv", csv_pipe)
        .with_input_file("spcol.csv", csv_sp_col)
        .with_input_file("v1_if.csv", csv_v1_if)
        .with_input_file("v1_num.csv", csv_v1_num);
    run(&case);
}

// ===========================================================================
// collapse extended missing values across all stats, types, weights
// ===========================================================================

#[test]
fn fuzz_s4_collapse_all_stats_extended_missing_groups() {
    let script = r#"clear
set obs 20
gen byte g = .
gen double x = .
replace g = 1 in 1/2
replace x = . in 1
replace x = .a in 2
replace g = 2 in 3/4
replace x = .a in 3
replace x = . in 4
replace g = 3 in 5/7
replace x = .b in 5
replace x = .z in 6
replace x = .a in 7
replace g = 4 in 8/10
replace x = .z in 8
replace x = .a in 9
replace x = . in 10
replace g = 5 in 11/12
replace x = .a in 11/12
replace g = 6 in 13/14
replace x = . in 13/14
replace g = 7 in 15/17
replace x = .a in 15
replace x = -5 in 16
replace x = .z in 17
replace g = 8 in 18
replace x = .c in 18
replace g = 9 in 19/20
replace x = . in 19
replace x = .b in 20

collapse (min) c_min=x (max) c_max=x (first) c_first=x (last) c_last=x ///
         (firstnm) c_fnm=x (lastnm) c_lnm=x (mean) c_mean=x (sd) c_sd=x ///
         (semean) c_sem=x (sebinomial) c_seb=x (sepoisson) c_sep=x ///
         (sum) c_sum=x (rawsum) c_rsum=x (count) c_cnt=x (percent) c_pct=x ///
         (median) c_med=x (p25) c_p25=x (p50) c_p50=x (p75) c_p75=x (iqr) c_iqr=x, by(g)
"#;
    run(&data_case("fuzz_s4_collapse_all_stats_extmiss", 0, script));

    let all_27 = r#"clear
set obs 53
gen byte g = cond(_n <= 27, 1, 2)
gen double x = .
local all27 ". .a .b .c .d .e .f .g .h .i .j .k .l .m .n .o .p .q .r .s .t .u .v .w .x .y .z"
local r = 1
foreach t of local all27 {
    qui replace x = `t' in `r'
    local ++r
}
local ext26 ".z .y .x .w .v .u .t .s .r .q .p .o .n .m .l .k .j .i .h .g .f .e .d .c .b .a"
foreach t of local ext26 {
    qui replace x = `t' in `r'
    local ++r
}
collapse (min) mn=x (max) mx=x (first) f=x (last) l=x (firstnm) fn=x (lastnm) ln=x (percent) pct=x (count) cnt=x (sum) sm=x, by(g)
"#;
    run(&data_case("fuzz_s4_collapse_27_missings", 0, all_27));
}

#[test]
fn fuzz_s4_collapse_weights_cw_if_in_and_storage_types() {
    let weights_and_types = r#"* Zero/missing weights dropping the only finite value to leave extended missings
clear
set obs 6
gen byte g = cond(_n <= 3, 1, 2)
gen double x = cond(_n==1, 99, cond(_n==2, .a, cond(_n==3, .z, cond(_n==4, 88, cond(_n==5, .b, .y)))))
gen int wf = cond(_n==1 | _n==4, 0, 2)
gen double wa = cond(_n==1 | _n==4, ., 1.5)
save "cw_in.dta", replace

use "cw_in.dta", clear
collapse (min) mn_fw=x (max) mx_fw=x (firstnm) fn_fw=x (lastnm) ln_fw=x (sum) s_fw=x (count) c_fw=x [fw=wf], by(g)
save "cw_res.dta", replace

use "cw_in.dta", clear
collapse (min) mn_aw=x (max) mx_aw=x (firstnm) fn_aw=x (lastnm) ln_aw=x (mean) m_aw=x [aw=wa], by(g)
merge 1:1 g using "cw_res.dta", nogenerate
save "cw_res.dta", replace

use "cw_in.dta", clear
collapse (min) mn_pw=x (max) mx_pw=x (firstnm) fn_pw=x (lastnm) ln_pw=x [pw=wa], by(g)
merge 1:1 g using "cw_res.dta", nogenerate
save "cw_res.dta", replace

* Negative iw on all-missing group
clear
set obs 4
gen byte g = 1
gen double x = cond(_n==1, .b, cond(_n==2, .z, cond(_n==3, .a, .c)))
gen double w = cond(_n==2, -1, 1)
collapse (min) mn_iw=x (max) mx_iw=x (firstnm) fn_iw=x (lastnm) ln_iw=x [iw=w], by(g)
scalar iw_min_a = (mn_iw[1] == .a)
scalar iw_max_z = (mx_iw[1] == .z)

* cw drops all-missing group while keeping non-missing group
clear
set obs 6
gen byte g = cond(_n <= 2, 1, cond(_n <= 4, 2, 3))
gen double x = cond(_n <= 2, .a, cond(_n == 3, .b, _n * 10))
gen double y = cond(_n == 4, .z, _n)
collapse (min) mx=x my=y (max) xx=x xy=y, by(g) cw
scalar cw_n = _N

* No-by all-missing dataset
clear
set obs 4
gen double x = cond(_n==1, .b, cond(_n==2, .z, cond(_n==3, .a, .)))
collapse (min) mn=x (max) mx=x (first) f=x (last) l=x (firstnm) fn=x (lastnm) ln=x (mean) m=x (sum) sm=x (count) c=x (percent) p=x
scalar noby_min_dot = (mn[1] == .)
scalar noby_max_z = (mx[1] == .z)
scalar noby_fn_b = (fn[1] == .b)
scalar noby_ln_dot = (ln[1] == .)

* All 5 numeric storage types + string firstnm/lastnm + missing by() keys
clear
set obs 6
gen byte g = cond(_n <= 3, 1, .a)
gen byte xb = cond(_n==1, .b, cond(_n==2, .z, cond(_n==3, .a, cond(_n==4, ., cond(_n==5, .c, .a)))))
gen int xi = xb
gen long xl = xb
gen float xf = xb
gen double xd = xb
gen str3 s = cond(_n <= 3, "", cond(_n==4, "", cond(_n==5, "hi", "")))
collapse (min) mb=xb mi=xi ml=xl mf=xf md=xd (max) xb xi xl xf xd (firstnm) fb=xb fs=s (lastnm) lb=xb ls=s, by(g)
"#;
    run(&data_case(
        "fuzz_s4_collapse_weights_cw_types",
        7,
        weights_and_types,
    ));
}
