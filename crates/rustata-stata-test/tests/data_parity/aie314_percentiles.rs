//! Weighted percentiles where the cumulative weight meets the target only up to rounding.
//! `estpost`, `kdensity`, `ineqdeco` and gtools had copies of the rule that compared exactly.
//!
//! Live runs take `ineqdeco` and `gtools` from the `ado/plus` folder named in
//! `RUSTATA_REFERENCE_PLUS_DIR`.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

const DATA: &str = r#"
clear
set obs 12
gen double x = _n^2
gen double w1 = .1
gen double w2 = real(word(".1 .2 .3 .2 .2 .2", _n))
gen double w3 = 1/3 if _n <= 6
gen double w4 = 1 + 3e-8*(_n == 2) if _n <= 4
gen double w5 = 1 + 1e-5*(_n == 2) if _n <= 4
gen double w6 = 1e-7*_n
gen double w7 = 1/7 + mod(_n, 3)/9
"#;

fn check(case: DiffCase) {
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{}: {err}", case.case_id));
}

#[test]
fn aie314_weighted_percentiles() {
    let script = format!(
        "{DATA}
matrix P = J(7, 15, .)
forvalues i = 1/7 {{
    quietly summarize x [aw=w`i'], detail
    matrix P[`i', 1] = (r(p25), r(p50), r(p75))
    _pctile x [aw=w`i'], p(25 50 75)
    matrix P[`i', 4] = (r(r1), r(r2), r(r3))
    quietly estpost tabstat x [aw=w`i'], stat(p25 p50 p75 iqr)
    matrix P[`i', 7] = (e(p25), e(p50), e(p75), e(iqr))
    quietly estpost summarize x [aw=w`i'], detail
    matrix P[`i', 11] = (e(p25), e(p50), e(p75))
    kdensity x [aw=w`i'], nograph
    matrix P[`i', 14] = r(bwidth)
}}
quietly estpost tabstat x, stat(p25 p50 p75)
matrix U = (e(p25), e(p50), e(p75))
* @OBSERVE
"
    );
    check(
        DiffCase::new("aie314_weighted_percentiles", script)
            .with_reference_ssc_packages(["estout"])
            .require_matrices(["P", "U"]),
    );
}

#[test]
fn aie314_community_weighted_percentiles() {
    let script = format!(
        "{DATA}
matrix P = J(7, 6, .)
forvalues i = 1/7 {{
    quietly ineqdeco x [aw=w`i']
    matrix P[`i', 1] = (r(p25), r(p50), r(p75))
    preserve
    gcollapse (p25) a = x (median) b = x (p75) c = x [aw=w`i']
    matrix P[`i', 4] = (a[1], b[1], c[1])
    restore
}}
* @OBSERVE
"
    );
    check_community(
        DiffCase::new("aie314_community_weighted_percentiles", script).require_matrices(["P"]),
    );
}

fn check_community(case: DiffCase) {
    let case = case.with_reference_ssc_packages(["ineqdeco", "gtools"]);
    check(match std::env::var_os("RUSTATA_REFERENCE_PLUS_DIR") {
        Some(dir) => case.with_reference_plus_dir(dir),
        None => case,
    });
}

/// `collapse` has a rule of its own, and the weights are added in data order. Of 415 probed values,
/// two sit on a tie that goes the other way in the last bit; p80 of group 15 here is one, so it is left out.
#[test]
fn aie314_collapse_weighted_percentiles() {
    let script = r#"
clear
set obs 240
gen int g = ceil(_n/12)
gen double x = mod(_n*7919, 1009)
gen double w = real(word(".1 .2 .3 .7 .05 .15 .1", 1 + mod(_n*g, 7)))
replace w = w*1e-6 if g > 17
gen long f = 1 + mod(_n, 4)
matrix P = J(20, 14, .)
local j 0
foreach p in 5 10 20 25 40 50 60 70 75 90 {
    local ++j
    preserve
    collapse (p`p') x [aw=w], by(g)
    forvalues i = 1/20 {
        matrix P[`i', `j'] = x[`i']
    }
    restore
}
local j 10
foreach t in "median pw=w" "iqr aw=w" "p25 fw=f" "median fw=f" {
    local ++j
    preserve
    collapse (`: word 1 of `t'') x [`: word 2 of `t''], by(g)
    forvalues i = 1/20 {
        matrix P[`i', `j'] = x[`i']
    }
    restore
}
* @OBSERVE
"#;
    check(DiffCase::new("aie314_collapse_weighted_percentiles", script).require_matrices(["P"]));
}

/// Weights that are all 1 still take the weighted rule, a weight just off the target does not
/// average, and 0 and 100 are no percentiles.
#[test]
fn aie314_percentile_edges() {
    let script = r#"
clear
set obs 100001
gen double x = _n
gen byte one = 1
_pctile x [aw=one], p(1 99)
matrix ONE = (r(r1), r(r2))
_pctile x, p(1 99)
matrix ONE = (ONE \ r(r1), r(r2))
quietly estpost tabstat x [aw=one], stat(p1 p99)
matrix ONE = (ONE \ e(p1), e(p99))
quietly estpost tabstat x, stat(p1 p99)
matrix ONE = (ONE \ e(p1), e(p99))

keep in 1/3
replace x = 10*_n
gen double w = cond(_n == 1, 50 - 1e-13, cond(_n == 2, 5e-6 + 1e-13, 50 - 5e-6))
quietly summarize x [aw=w], detail
scalar s_near = r(p50)
_pctile x [aw=w], p(50)
scalar p_near = r(r1)
gen double z = cond(_n == 2, -2, 1)
collapse (p50) x (count) n = x [iw=z]
scalar c_zero = x[1]
foreach p in 0 100 {
    capture _pctile x, p(`p')
    scalar rc_`p' = _rc
}
* @OBSERVE
"#;
    check(
        DiffCase::new("aie314_percentile_edges", script)
            .with_reference_ssc_packages(["estout"])
            .require_matrices(["ONE"])
            .require_scalars([
                "scalar(s_near)",
                "scalar(p_near)",
                "scalar(c_zero)",
                "scalar(rc_0)",
                "scalar(rc_100)",
            ]),
    );
}

/// With weights and an upper cut of 100, gtools itself sets every value to 0. We keep the maximum,
/// so that case is left out.
#[test]
fn aie314_gstats_winsor_keeps_the_ends() {
    let script = r#"
clear
set obs 1000
gen double x = _n
gen double w = cond(_n == 1 | _n == _N, .00005, 1000)
gen double z = cond(_n == 1, 1, cond(_n == 2, -2, 1)) if _n <= 3
gstats winsor x [aw=w], cuts(0 99) gen(low)
gstats winsor x [aw=w], cuts(0 99) trim gen(low_trim)
gstats winsor x [iw=z], cuts(10 90) gen(zero)
keep if _n <= 5 | _n > 985
* @OBSERVE
"#;
    check_community(
        DiffCase::new("aie314_gstats_winsor_keeps_the_ends", script).compare_dataset(true),
    );
}

/// `table` and gtools divide the weights by their mean first. `table` averages only when the
/// running weight equals the target in the last bit; gtools within 1e-6.
#[test]
fn aie314_table_and_gtools_weighted_percentiles() {
    let script = r#"
clear
set obs 480
gen g = ceil(_n/12)
bysort g: gen double x = _n^2
replace x = . if mod(_n, 7) == 0 & g > 30
gen double w = cond(g <= 10, .1*g, cond(g <= 20, .1*(1 + mod(_n*g, 3)), cond(g <= 30, (1 + mod(_n*g, 3))/7, .01*(1 + mod(_n*g, 9)))))
gen long f = 1 + mod(_n*g, 4)
gen byte one = 1
gen double z = cond(mod(_n, 12) == 2, -40, 1)
tempfile data
save `data'
matrix T = J(160, 5, .)
matrix G = T
local row 1
foreach t in "aw=w" "fw=f" "iw=z" "pw=w" {
    use `data', clear
    table (g) () [`t'], stat(p10 x) stat(p25 x) stat(p50 x) stat(p75 x) nototals nformat(%12.0g)
    quietly collect export "cells.xlsx", replace
    quietly import excel "cells.xlsx", clear allstring
    quietly destring, replace force
    quietly keep if !missing(A, D)
    mkmat A-E, matrix(M)
    matrix T[`row', 1] = M
    use `data', clear
    gcollapse (p10) a=x (p25) b=x (p50) c=x (p75) d=x [`t'], by(g)
    mkmat g a b c d, matrix(M)
    matrix G[`row', 1] = M
    local row = `row' + 40
}
clear
set obs 100001
gen double x = _n
gen byte one = 1
table (one) () [aw=one], stat(p1 x) stat(p99 x) nototals nformat(%12.0g)
quietly collect export "cells.xlsx", replace
gstats winsor x [aw=one], cuts(1 99) gen(gw)
scalar g_low = gw[1]
scalar g_high = gw[_N]
import excel "cells.xlsx", clear allstring
destring, replace force
keep if !missing(A, C)
mkmat A-C, matrix(E)
* Uneven weights: ten or more running weights within 1e-6 of the target.
matrix S = J(8, 4, .)
forvalues i = 1/8 {
    clear
    set obs 20
    gen double x = 10*_n
    gen double w = 1
    replace w = 5e8 if inlist(_n, 1, 20) & `i' == 1
    replace w = 10^mod(_n*`i', 9) if `i' > 1
    gstats winsor x [aw=w], cuts(25 50) gen(gw)
    matrix S[`i', 4] = gw[20]
    gcollapse (p25) a=x (p50) b=x (p75) c=x [aw=w]
    matrix S[`i', 1] = (a[1], b[1], c[1])
}
* Weights with a dip and a negative total.
matrix Z = J(4, 6, .)
forvalues i = 1/4 {
    clear
    set obs 4
    gen byte g = 1
    gen double x = 10*_n
    gen double z = real(word("2 1.5 1 -1", `i')) if _n == 1
    replace z = real(word("-1 -1 -10 -1", `i')) if _n == 2
    replace z = real(word("1 2.5 1 -1", `i')) if _n == 3
    replace z = real(word("2 . 1 -1", `i')) if _n == 4
    if `i' == 2 drop in 4
    table (g) () [iw=z], stat(p25 x) stat(p50 x) stat(p75 x) nototals nformat(%12.0g)
    preserve
    quietly collect export "cells.xlsx", replace
    import excel "cells.xlsx", clear allstring
    destring, replace force
    keep if !missing(A, D)
    matrix Z[`i', 1] = (B[1], C[1], D[1])
    restore
    gcollapse (p25) a=x (p50) b=x (p75) c=x [iw=z]
    matrix Z[`i', 4] = (a[1], b[1], c[1])
}
* Equal values with unequal weights in both orders, and a target next to 100%.
matrix O = J(4, 4, .)
forvalues i = 1/4 {
    clear
    set obs 3
    gen double x = real(word("1 2 2", _n))
    gen double w = real(word("1e7 1e7 1", _n))
    if `i' == 2 replace w = real(word("1e7 1 1e7", _n))
    if `i' == 3 replace x = real(word("10 10 20", _n))
    if `i' == 3 replace w = real(word("10 -9 1", _n))
    if `i' == 4 replace w = real(word("1e8 1 1", _n))
    if `i' == 4 replace x = 10*_n
    gegen m = median(x) [iw=w]
    quietly gstats sum x [iw=w], detail
    scalar p50 = r(p50)
    gstats winsor x [iw=w], cuts(0 50) gen(gw)
    matrix O[`i', 1] = (m[1], p50, gw[3], .)
    gcollapse (p99.999999) p=x [iw=w]
    matrix O[`i', 4] = p[1]
}
* Weights that add up to zero have no upper cut, so the values stay.
matrix N = J(3, 4, .)
clear
set obs 3
gen double x = 10*_n
gen double z = real(word("1 -2 1", _n))
gstats winsor x [iw=z], cuts(0 90) gen(a)
gstats winsor x [iw=z], cuts(0 90) trim gen(b)
gstats winsor x [iw=z], cuts(10 90) gen(c)
gstats winsor x [iw=z], cuts(10 90) trim gen(d)
mkmat a b c d, matrix(N)
clear
* @OBSERVE
"#;
    check_community(
        DiffCase::new("aie314_table_and_gtools_weighted_percentiles", script)
            .require_matrices(["T", "G", "E", "S", "Z", "O", "N"])
            .require_scalars(["scalar(g_low)", "scalar(g_high)"]),
    );
}
