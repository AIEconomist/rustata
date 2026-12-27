//! Differential tests of the confidence limits, `matrix score`, `predictnl`, `xttest0` and `%g`
//! display results repaired.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

fn check(case: DiffCase) {
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

/// Confidence limits come from the t distribution however large the degrees of freedom are.
#[test]
fn aie314_confidence_limits_at_large_df() {
    let script = r#"
clear all
program define post1, eclass
    args d
    matrix b = (1, 2)
    matrix V = (1, .5 \ .5, 2)
    matrix colnames b = x z
    matrix colnames V = x z
    matrix rownames V = x z
    ereturn post b V, dof(`d')
end
matrix T = J(7, 9, .z)
local k 0
foreach d in 5 48 99999 1e6 3e6 1e7 1e8 {
    local ++k
    local n = `d' + 1
    post1 `d'
    quietly lincom x
    matrix T[`k', 1] = r(lb)
    matrix T[`k', 2] = r(ub)
    matrix T[`k', 3] = r(p)
    quietly lincom x + z, level(99.9)
    matrix T[`k', 4] = r(ub)
    quietly ttesti `n' 0 1 0
    matrix T[`k', 5] = r(ub_1) * sqrt(`n')
    quietly ttesti `n' .1 2 `n' .1 2, unequal level(90)
    matrix T[`k', 6] = r(ub_1)
    matrix T[`k', 7] = r(ub_2)
    quietly test x = z
    matrix T[`k', 8] = r(p)
    matrix T[`k', 9] = invttail(`d', .025)
}
* @OBSERVE
"#;
    check(DiffCase::new("aie314_confidence_limits_at_large_df", script).require_matrices(["T"]));
}

/// What the data browser shows for `%w.0g` and `%w.dg`: `ui/src/data/format.test.ts` reads the
/// golden of this case. Each string variable is `x` in the format named by its label.
#[test]
fn aie314_general_format_strings() {
    let script = r#"
clear all
set obs 24
gen double x = 0
local r 0
foreach v in 123456789 123456788 12345678 1234567 -987654321 -1234567 1234567.891 99999.95 .0000123456 .000123456 1234567890123 .333333333333 -.05 0 1e10 100000 1e300 -1e-300 12345.6789 1.5 .999999999999 9999999.9 -1e15 4503599627370497 {
    local ++r
    quietly replace x = `v' in `r'
}
local k 0
foreach f in %9.0g %10.0g %8.0g %12.0g %5.0g %18.0g %9.4g %12.3g {
    local ++k
    gen s`k' = string(x, "`f'")
    label variable s`k' "`f'"
}
* @OBSERVE
"#;
    check(DiffCase::new("aie314_general_format_strings", script).compare_dataset(true));
}

/// `matrix score, replace` changes only the rows that `if` and `in` pick and keeps the variable's
/// storage type.
#[test]
fn aie314_matrix_score_replace_sample() {
    let script = r#"
clear all
set obs 6
gen x = _n
gen g = 1 + (_n > 3)
matrix c = (2)
matrix colnames c = x
matrix d = (10, 20)
matrix colnames d = x x
matrix coleq d = one two
gen y1 = 100 + _n
gen double y2 = 100 + _n
gen y3 = 100 + _n
gen y4 = 100 + _n
gen y5 = 100 + _n
gen byte y6 = 7
matrix RC = J(1, 1, .z)
matrix score y1 = c if x > 2, replace
matrix score y2 = c in 3/4, replace
matrix score y3 = d if g == 1, eq(#1) replace
matrix score y3 = d if g == 2, eq(#2) replace
matrix score y4 = c if x > 99, replace
quietly replace x = .a in 5
quietly replace x = 60 in 6
matrix score y5 = c if g == 2, replace
matrix score y6 = c if g == 2, replace
matrix score n1 = c if g == 2
capture matrix score double y1 = c if g == 2, replace
matrix RC[1, 1] = _rc
* @OBSERVE
"#;
    check(
        DiffCase::new("aie314_matrix_score_replace_sample", script)
            .require_matrices(["RC"])
            .compare_dataset(true),
    );
}

/// In `predictnl`, `predict(xb)` includes the offset or exposure of the model and `xb()` does not.
#[test]
fn aie314_predictnl_offset() {
    let script = r#"
clear all
set obs 30
gen x = mod(_n * 7, 5) + .5
gen byte g = 1 + mod(_n, 3)
gen y = mod(_n * 3, 7) + mod(_n, 2)
gen e = 1 + mod(_n, 4)
gen le = ln(e)
gen byte b = mod(_n * 11, 7) > 3
matrix P = J(5, 29, .z)
local k 0
foreach m in "poisson y x i.g [fw=e], exposure(e)" "poisson y x if g < 3, offset(le) irr" "logit b x, offset(le)" "nbreg y x, exposure(e)" "glm y x, family(poisson) link(log) offset(le)" "zip y x, inflate(b) exposure(e)" "regress y x" {
    local ++k
    quietly `m'
    quietly predictnl double p`k' = predict(xb) in 2/28, se(sp`k')
    quietly predictnl double q`k' = exp(xb()) if x < 4
    quietly predictnl double r`k' = predict(xb) - xb()
    if `k' == 1 {
        quietly replace e = . in 5
        quietly replace e = 0 in 6
        quietly predictnl double m1 = predict(xb)
        quietly replace e = 1 + mod(_n, 4)
    }
    local row 0
    foreach i in 1 5 6 7 30 {
        local ++row
        matrix P[`row', 4 * `k' - 3] = p`k'[`i']
        matrix P[`row', 4 * `k' - 2] = float(sp`k'[`i'])
        matrix P[`row', 4 * `k' - 1] = q`k'[`i']
        matrix P[`row', 4 * `k'] = r`k'[`i']
        matrix P[`row', 29] = m1[`i']
    }
}
* @OBSERVE
"#;
    check(
        DiffCase::new("aie314_predictnl_offset", script)
            .require_matrices(["P"])
            .tolerances(1e-7, 1e-7),
    );
}

/// `xttest0` squares a variance ratio of zero or less like any other; only `e(sigma_u) == 0` gives
/// a statistic of 0 with p = 1.
#[test]
fn aie314_xttest0_negative_ratio() {
    let script = r#"
clear all
matrix R = J(7, 5, .z)
input g t zero x
1 1 1 2
1 2 1 0
2 1 -1 1
2 2 -1 3
3 1 1 1
3 2 -1 2
4 1 -1 0
4 2 1 1
end
xtset g t
quietly xtreg zero, re
xttest0
matrix R[1, 1] = (r(lm), r(p), r(df), e(sigma_u) > 0, e(N))
clear
set obs 60
gen g = 1 + floor((_n - 1) / 6)
gen t = 1 + mod(_n - 1, 6)
xtset g t
gen byte w = mod(_n * 7, 5)
gen x = mod(_n * 13, 11)
gen y = .
local row 1
foreach case in "7 17 x" "11 13 x if w > 1" "29 17 x if w > 0, sa" "37 23 x if w > 1" "37 23 x if w > 0, sa" "7 7 x" {
    local ++row
    gettoken a case : case
    gettoken b case : case
    gettoken model options : case, parse(",")
    quietly replace y = mod(_n * _n * `a' + _n, `b')
    quietly xtreg y `model', re `=subinstr("`options'", ",", "", 1)'
    xttest0
    matrix R[`row', 1] = (r(lm), r(p), r(df), e(sigma_u) > 0, e(N))
}
* @OBSERVE
"#;
    check(DiffCase::new("aie314_xttest0_negative_ratio", script).require_matrices(["R"]));
}
