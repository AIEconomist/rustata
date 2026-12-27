use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, scalar_key};

#[test]
fn generate_replace_expressions_and_24_functions() {
    let script = r#"
clear all
set obs 6
gen byte idx = _n
gen double x = _n * 2 - 5
replace x = . in 5
replace x = .a in 6

* Default generate type is float (f32 rounding), explicit double keeps f64.
gen f_third = 1 / 3
gen double d_third = 1 / 3

* Missing-value comparison semantics: `if x > 0` INCLUDES `.` and `.a` in Stata!
gen byte gt_zero = 0
replace gt_zero = 1 if x > 0

* Sequential replace referencing updated prior observation.
gen long cum = 1
replace cum = cum[_n - 1] + idx if _n > 1

* Byte auto-promotion on replace (fractional -> float; 200 -> int).
gen byte b_frac = 1
replace b_frac = 1.5 in 2
gen byte b_int = 1
replace b_int = 200 in 2

* Exercise all 24 enumerated functions.
gen byte f_missing = missing(x)
gen byte f_mi = mi(x)
gen double f_abs = abs(x)
gen double f_sqrt = sqrt(idx)
gen double f_ln = ln(idx)
gen double f_log = log(idx)
gen double f_exp = exp(idx / 2)
gen double f_floor = floor(x / 2)
gen double f_ceil = ceil(x / 2)
gen double f_round1 = round(x / 2)
gen double f_round2 = round(idx / 3, 0.01)
gen double f_int = int(x / 2)
gen double f_mod = mod(x, 3)
gen double f_min = min(x, idx, .)
gen double f_max = max(x, idx, .)
gen double f_cond3 = cond(x > 0, 10, 20)
gen double f_cond4 = cond(x, 10, 20, 30)
gen byte f_inlist = inlist(idx, 2, 4, 6)
gen byte f_inrange = inrange(x, -1, 3)
gen byte f_inrange_open = inrange(x, ., 3)

gen str16 raw_s = "  AbC_" + cond(idx <= 3, "xy  ", "ZZ  ")
replace raw_s = "" in 6
gen byte f_mi_str = missing(raw_s)
gen int f_strlen = strlen(raw_s)
gen str8 f_substr1 = substr(raw_s, 3, 3)
gen str8 f_substr_neg = substr(raw_s, -4, 2)
gen str16 f_substr_dot = substr(raw_s, 3, .)
gen int f_strpos = strpos(raw_s, "C_")
gen int f_strpos_empty = strpos(raw_s, "")
gen str16 f_lower = lower(raw_s)
gen str16 f_upper = upper(raw_s)
gen str16 f_trim = trim(raw_s)
gen str16 f_strtrim = strtrim(raw_s)
gen byte f_esamp = e(sample)

* Scalar verification of tricky operators.
scalar s_pow = 2^3^2
scalar s_round_neg = round(-2.5)
scalar s_mod_neg = mod(-1, 3)
scalar s_inrange_miss = inrange(., ., .)
* @OBSERVE
"#;

    let case = DiffCase::new("data_commands_generate_replace_24_functions", script)
        .require_scalars([
            scalar_key::scalar("s_pow"),
            scalar_key::scalar("s_round_neg"),
            scalar_key::scalar("s_mod_neg"),
            scalar_key::scalar("s_inrange_miss"),
        ])
        .compare_dataset(true)
        .tolerances(1e-6, 1e-6);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("generate/replace/expressions/24 functions must match Stata/SE 19.5");
}

#[test]
fn mixed_type_expression_returns_rc_109() {
    let script = r#"
clear all
set obs 3
gen double x = _n
capture gen bad = x + "text"
* @OBSERVE
"#;

    let case = DiffCase::new("data_commands_mixed_type_rc109", script)
        .expected_rc(109)
        .compare_dataset(true);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("mixed numeric+string expression must fail with _rc = 109");
}

#[test]
fn drop_keep_rename_sort_stable_and_unstable() {
    // 1. Unique-key sort + sort, stable + drop/keep (varlist, if, in) + rename.
    let script_stable = r#"
clear all
set obs 7
gen byte grp = cond(_n <= 3, 2, 1)
replace grp = . in 7
gen int seq = _n
gen double val = 100 - _n * 10
gen byte dropme = 1

drop dropme
rename val score
sort grp, stable
keep if seq >= 2
drop in 1
keep grp seq score
sort grp seq
* @OBSERVE
"#;

    let case_stable = DiffCase::new("data_commands_drop_keep_rename_sort_stable", script_stable)
        .compare_dataset(true);
    run_case_from_env(&case_stable, &GoldenStore::workspace_default())
        .expect("drop/keep/rename/sort, stable must match Stata/SE 19.5");

    // 2. Unstable `sort` with tied keys uses `unordered_tie_keys` (does not over-constrain ties).
    let script_unstable = r#"
clear all
set obs 6
gen byte k = mod(_n, 2)
gen int id = _n
sort k
* @OBSERVE
"#;

    let case_unstable = DiffCase::new("data_commands_sort_unstable_ties", script_unstable)
        .compare_dataset(true)
        .unordered_tie_keys(["k"]);
    run_case_from_env(&case_unstable, &GoldenStore::workspace_default())
        .expect("unstable sort with unordered_tie_keys must match Stata/SE 19.5");
}

#[test]
fn import_export_delimited_use_save_and_clear() {
    let csv_in = b"id,score,label\n1,10.5,alpha\n2,,beta\n3,300.25,gamma\n4,-5.5,delta\n".to_vec();
    let semi_in = b"10;foo\n20;bar\n".to_vec();

    let script = r#"
clear all
import delimited "input.csv", clear
export delimited id score using "exported.csv" if id >= 2, replace
save "saved_copy.dta", replace
clear
use "saved_copy.dta", clear
count
scalar s_n_csv = r(N)

import delimited "semi.csv", delimiter(";") varnames(nonames) clear
export delimited using "exported_tab.tsv", delimiter(tab) novarnames replace
* @OBSERVE
"#;

    let case = DiffCase::new("data_commands_import_export_use_save", script)
        .with_input_file("input.csv", csv_in)
        .with_input_file("semi.csv", semi_in)
        .require_scalars([scalar_key::scalar("s_n_csv")])
        .compare_dataset(true)
        .capture_output_files(["exported.csv", "exported_tab.tsv"]);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("import/export delimited + use/save/clear must match Stata/SE 19.5");
}

#[test]
fn tsset_xtset_persistence_and_validation_errors() {
    // 1. Panel+time xtset persists `_dta[_TSpanel]`/`_dta[_TStvar]` across save -> use and sets r().
    let script_panel = r#"
clear all
set obs 6
gen int firm = cond(_n <= 3, 2, 1)
gen int year = 2023 - mod(_n - 1, 3)
gen double y = firm * 10 + year
xtset firm year
scalar xt_imin = r(imin)
scalar xt_imax = r(imax)
scalar xt_tmin = r(tmin)
scalar xt_tmax = r(tmax)
save "panel.dta", replace
clear
use "panel.dta", clear
tsset
* @OBSERVE
"#;

    let case_panel = DiffCase::new("data_commands_xtset_tsset_persistence", script_panel)
        .require_scalars([
            scalar_key::scalar("xt_imin"),
            scalar_key::scalar("xt_imax"),
            scalar_key::scalar("xt_tmin"),
            scalar_key::scalar("xt_tmax"),
            scalar_key::r("panelvar"),
            scalar_key::r("timevar"),
            scalar_key::r("tmin"),
            scalar_key::r("tmax"),
        ])
        .compare_dataset(true);

    run_case_from_env(&case_panel, &GoldenStore::workspace_default())
        .expect("xtset/tsset persistence across save -> use must match Stata/SE 19.5");

    // 2. Duplicate time values within panel fail with `_rc = 451`.
    let script_dup = r#"
clear all
set obs 4
gen int firm = cond(_n <= 2, 1, 2)
gen int year = 2020
capture xtset firm year
* @OBSERVE
"#;
    let case_dup = DiffCase::new("data_commands_xtset_dup_rc451", script_dup).expected_rc(451);
    run_case_from_env(&case_dup, &GoldenStore::workspace_default())
        .expect("duplicate panel-time values must fail with _rc = 451");

    // 3. Non-integer time variable fails with `_rc = 451`.
    let script_nonint = r#"
clear all
set obs 3
gen double t = _n + 0.5
capture tsset t
* @OBSERVE
"#;
    let case_nonint =
        DiffCase::new("data_commands_tsset_nonint_rc451", script_nonint).expected_rc(451);
    run_case_from_env(&case_nonint, &GoldenStore::workspace_default())
        .expect("non-integer tsset variable must fail with _rc = 451");
}

#[test]
fn count_summarize_describe_list_display_and_assert() {
    let script = r#"
clear all
set obs 6
gen double x = _n * 2
replace x = . in 6
gen str6 tag = "ok"

count if x > 4
scalar c_gt4 = r(N)

summarize x
scalar s_N = r(N)
scalar s_mean = r(mean)
scalar s_sd = r(sd)
scalar s_Var = r(Var)
scalar s_min = r(min)
scalar s_max = r(max)
scalar s_sum = r(sum)

* Single non-missing observation: sd and Var are present as `.`.
summarize x in 1
scalar s1_N = r(N)
scalar s1_mean = r(mean)
scalar s1_sd = r(sd)
scalar s1_Var = r(Var)

* Zero non-missing observations: only r(N) == 0, mean/sd absent.
summarize x in 6
scalar s0_N = r(N)

describe
scalar d_N = r(N)
scalar d_k = r(k)

quietly list x tag in 1/3
display "summary_done=" s_mean

assert x > 0
assert tag == "ok"
* @OBSERVE
"#;

    let case = DiffCase::new("data_commands_count_sum_desc_list_disp_assert", script)
        .require_scalars([
            scalar_key::scalar("c_gt4"),
            scalar_key::scalar("s_N"),
            scalar_key::scalar("s_mean"),
            scalar_key::scalar("s_sd"),
            scalar_key::scalar("s_Var"),
            scalar_key::scalar("s_min"),
            scalar_key::scalar("s_max"),
            scalar_key::scalar("s_sum"),
            scalar_key::scalar("s1_N"),
            scalar_key::scalar("s1_mean"),
            scalar_key::scalar("s1_sd"),
            scalar_key::scalar("s1_Var"),
            scalar_key::scalar("s0_N"),
            scalar_key::scalar("d_N"),
            scalar_key::scalar("d_k"),
        ])
        .compare_dataset(true);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("count/summarize/describe/list/display/assert must match Stata/SE 19.5");

    // Failing `capture assert` returns `_rc = 9`.
    let assert_fail_script = r#"
clear all
set obs 3
gen byte x = _n
capture assert x < 3
* @OBSERVE
"#;
    let assert_fail_case =
        DiffCase::new("data_commands_assert_false_rc9", assert_fail_script).expected_rc(9);
    run_case_from_env(&assert_fail_case, &GoldenStore::workspace_default())
        .expect("failing capture assert must return _rc = 9");
}

#[test]
fn recursive_replace_csv_extended_missing_and_round_zero() {
    let script = r#"
clear all
set obs 6
gen double p = cond(_n == 1, 1, .)
replace p = p[_n - 1] if !missing(p[_n - 1])
gen double x = _n
replace x = .a in 2
replace x = . in 4
gen double r0 = round(4.2, 0)

export delimited x p if _n != 5 using "ext_miss.csv", replace
clear
import delimited using "ext_miss.csv", clear
assert x[2] == .a
assert missing(x[4])
* @OBSERVE
"#;

    let case = DiffCase::new("data_commands_recursive_replace_csv_ext_missing", script)
        .compare_dataset(true)
        .capture_output_files(["ext_miss.csv"]);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("recursive replace, CSV extended missing round-trip, and round(,0) must match Stata/SE 19.5");
}
