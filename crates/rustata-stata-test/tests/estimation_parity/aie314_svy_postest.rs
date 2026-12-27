//! Differential tests of the survey, mixed, count and time-series results repaired.

use rustata_kernel::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

fn check(case: DiffCase, matrices: &[&str]) {
    let case = case.require_matrices(matrices.iter().copied());
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

/// Unit-root tests, autocorrelations and VARs do not depend on the units of the series.
#[test]
fn aie314_time_series_units() {
    let script = r#"
clear all
set obs 100
set seed 7
gen t = 1990 + _n
tsset t
gen double e1 = rnormal()
gen double trend = 10 + _n + 3 * sin(_n) + e1
gen double e2 = rnormal()
gen byte w = 1 + mod(_n, 3)
gen double x = 0
gen double y = 0
matrix UR = J(20, 4, .z)
matrix AC = J(4, 9, .z)
matrix VR = J(4, 11, .z)
local row 0
local block 0
foreach s in 1 1e3 1e6 1e9 {
    local ++block
    quietly replace y = trend * `s'
    foreach c in "dfuller y" "dfuller y if t > 2010, lags(2) trend" "dfuller y in 5/60, drift lags(1)" "pperron y" "pperron y, trend lags(3)" {
        local ++row
        capture `c'
        matrix UR[`row', 1] = _rc
        matrix UR[`row', 2] = r(N)
        matrix UR[`row', 3] = r(Zt)
        matrix UR[`row', 4] = r(p)
    }
    quietly replace x = (100 + e1) * `s'
    quietly replace y = .05 + (.01 * e2) + (.001 * e1)
    quietly corrgram x, lags(3)
    forvalues j = 1/3 {
        matrix AC[`block', `j'] = r(pac`j')
        matrix AC[`block', 3 + `j'] = r(q`j')
    }
    quietly corrgram x if t < 2050, lags(3)
    forvalues j = 1/3 {
        matrix AC[`block', 6 + `j'] = r(pac`j')
    }
    * Stata itself omits a lag of `x` from `y` at the largest units.
    if `s' == 1e9 continue
    capture var x y, lags(1/2)
    matrix VR[`block', 1] = _rc
    matrix VR[`block', 2] = _b[x:L.x]
    matrix VR[`block', 3] = _b[y:L.x] * `s'
    matrix VR[`block', 4] = e(chi2_1)
    matrix VR[`block', 5] = e(chi2_2)
    capture vargranger
    matrix G = r(gstats)
    matrix VR[`block', 6] = G[1, 1]
    matrix VR[`block', 7] = G[3, 1]
    capture varsoc x y, maxlag(2)
    matrix VR[`block', 8] = _rc
    capture vecrank x y
    matrix VR[`block', 9] = _rc
    gen double z = trend * `s'
    quietly regress e2 x z [pw=w]
    capture estat ovtest
    matrix VR[`block', 10] = _rc
    matrix VR[`block', 11] = round(r(F), .0001)
    drop z
}
gen byte five = 5
matrix DG = J(2, 3, .z)
local row 0
foreach c in "dfuller five" "corrgram five, lags(2)" {
    local ++row
    capture `c'
    matrix DG[`row', 1] = _rc
    matrix DG[`row', 2] = r(Zt)
    matrix DG[`row', 3] = r(p)
}
"#;
    check(
        DiffCase::new("aie314_time_series_units", script).tolerances(1e-7, 1e-6),
        &["UR", "AC", "VR", "DG"],
    );
}

/// `estat gof` uses the fitted values of every kind of regressor, and stops when one is gone.
#[test]
fn aie314_estat_gof_regressors() {
    let script = r#"
clear all
set obs 80
set seed 11
gen t = _n
tsset t
gen double x = rnormal()
gen double z = runiform()
gen byte g = mod(_n, 3)
gen byte w = 1 + mod(_n, 2)
gen double off = runiform() / 3
gen y = floor(exp(.4 + .5 * x + .3 * z) + 2 * runiform())
gen double Lx = L.x
matrix GF = J(12, 6, .z)
local row 0
foreach c in "y L.x" "y Lx" "y L(0/2).x D.z if t > 10" "y i.g##c.x L.i.g" "y c.x#c.L.x [fw=w], offset(off)" "y L.x [pw=w], exposure(w)" "y L.x z, noconstant" "L.y x" "y x i.g, vce(cluster w)" {
    local ++row
    quietly poisson `c'
    capture estat gof
    matrix GF[`row', 1] = _rc
    matrix GF[`row', 2] = r(chi2_d)
    matrix GF[`row', 3] = r(chi2_p)
    matrix GF[`row', 4] = r(df)
    matrix GF[`row', 5] = r(p_d)
    matrix GF[`row', 6] = r(p_p)
}
quietly poisson y L.x z
quietly replace z = . in 20/25
local ++row
capture estat gof
matrix GF[`row', 1] = _rc
matrix GF[`row', 2] = r(chi2_d)
matrix GF[`row', 3] = r(chi2_p)
matrix GF[`row', 4] = r(df)
quietly poisson y Lx i.g
drop Lx
local ++row
capture estat gof
matrix GF[`row', 1] = _rc
matrix GF[`row', 2] = r(chi2_d)
quietly poisson y L.x
tsset, clear
local ++row
capture estat gof
matrix GF[`row', 1] = _rc
matrix GF[`row', 2] = r(chi2_d)
"#;
    check(
        DiffCase::new("aie314_estat_gof_regressors", script),
        &["GF"],
    );
}

/// `ppmlhdfe` saves the slopes of an `absorb()` term under their own names.  How two terms share
/// their common constant is a normalization, so the case compares sums and differences of levels.
#[test]
fn aie314_ppmlhdfe_saved_slopes() {
    let script = r#"
clear all
set obs 400
set seed 5
gen firm = 1 + mod(_n, 20)
gen year = ceil(_n / 20)
gen double t = runiform()
gen double u = rnormal()
gen double x = rnormal()
gen byte w = 1 + mod(_n, 2)
gen y = floor(exp(.5 + .3 * x + .05 * firm + .02 * firm * t + .02 * year) + 2 * runiform())
keep if year <= 12 | firm > 4
matrix PP = J(6, 1, .z)
ppmlhdfe y x, absorb(a1=firm##c.t a2=year)
ppmlhdfe y x [pw=w], absorb(b1=firm#c.t b2=year)
ppmlhdfe y x if firm < 18, absorb(c1=year c2=firm##c.t c3=firm#c.u)
ppmlhdfe y x, absorb(firm##c.t e2=year)
ppmlhdfe y x, absorb(g1=i.firm)
local row 0
foreach c in "absorb(f1=firm##c.t a1=year)" "absorb(b1=firm#c.t year)" "absorb(a1=firm#c.t year)" "absorb(a1_slope1=year)" "absorb(firm##c.t year, savefe)" "absorb(firm##c.t year, savefe)" {
    local ++row
    capture ppmlhdfe y x, `c'
    matrix PP[`row', 1] = _rc
}
sort year firm
foreach p in "a1 a2" "c2 c1" "__hdfe1__ __hdfe2__" {
    gettoken first second : p
    replace `first' = `first' + `second'
    scalar level = `second'[1]
    replace `second' = `second' - level
}
scalar level = e2[1]
replace e2 = e2 - level
keep if mod(_n, 8) == 1
"#;
    check(
        DiffCase::new("aie314_ppmlhdfe_saved_slopes", script)
            .require_addons(["ppmlhdfe", "reghdfe", "ftools"])
            .compare_dataset(true)
            .tolerances(1e-5, 1e-5),
        &["PP"],
    );
}

/// `predict, reffects` after a model with an interaction or a lag as random slope.  `PR` holds the
/// effects of every tenth row: Stata also leaves a characteristic with some of the variables.
#[test]
fn aie314_random_slope_interactions() {
    let script = r#"
clear all
set obs 360
set seed 3
gen id = ceil(_n / 12)
gen t = _n
tsset t
gen double x = rnormal()
gen double z = rnormal()
gen byte g = mod(_n, 2)
bysort id (t): gen double a = rnormal() if _n == 1
by id: gen double b = rnormal() if _n == 1
by id: replace a = a[1]
by id: replace b = b[1]
tsset t
gen byte y = runiform() < invlogit(.2 + .4 * x + a + 1.2 * b * x * z)
gen c = floor(exp(.1 + .3 * x + .6 * a + .5 * b * g * x) + 2 * runiform())
melogit y x || id: c.x#c.z
predict a1 a2, reffects reses(s1 s2)
mepoisson c x if t > 40 || id: 1.g#c.x
predict b1 b2, reffects
gen byte lagged = runiform() < invlogit(.2 + .4 * x + 1.5 * b * L.x)
melogit lagged x || id: L.x, noconstant
predict c1 if id < 20, reffects
melogit y x || id: ibn.g#c.x, noconstant cov(identity)
predict d1 d2, reffects ebmodes
melogit y x || id: c.x#c.z
drop z
matrix RC = J(1, 2, .z)
capture predict e1 e2, reffects
matrix RC[1, 1] = _rc
matrix RC[1, 2] = "`: variable label d1'" == "empirical Bayes modes for 0.g#c.x[id]"
matrix PR = J(36, 9, .z)
forvalues i = 1/36 {
    local j 0
    foreach v in a1 a2 s1 s2 b1 b2 c1 d1 d2 {
        local ++j
        matrix PR[`i', `j'] = `v'[10 * `i']
    }
}
"#;
    check(
        DiffCase::new("aie314_random_slope_interactions", script).tolerances(1e-4, 1e-4),
        &["RC", "PR"],
    );
}

/// PSUs and strata named by text that is not UTF-8 stay apart.
#[test]
fn aie314_svy_byte_string_design() {
    let script = r#"
clear all
set obs 120
set seed 9
gen n = mod(_n, 12)
gen s = n > 5
gen str4 psu = "V" + char(224 + n) + "l"
gen str2 st = char(200 + s)
gen double w = 1 + mod(_n, 4)
gen double x = rnormal()
gen double y = x + n / 5 + rnormal()
gen byte h = y > 1
gen byte big = n > 0
matrix SV = J(8, 6, .z)
local row 0
foreach d in "n [pw=w]" "psu [pw=w]" "psu [pw=w], strata(st)" "n [pw=w], strata(s)" {
    foreach c in "regress y x" "tabulate st h" {
        local ++row
        quietly svyset `d'
        capture svy, subpop(big): `c'
        matrix SV[`row', 1] = _rc
        matrix SV[`row', 2] = e(N_psu)
        matrix SV[`row', 3] = e(N_strata)
        matrix SV[`row', 4] = e(df_r)
        matrix V = e(V)
        matrix SV[`row', 5] = V[1, 1]
        matrix SV[`row', 6] = colsof(V)
    }
}
"#;
    check(
        DiffCase::new("aie314_svy_byte_string_design", script),
        &["SV"],
    );
}

/// `svy: tabulate, tab()` tabulates shares of a variable.
#[test]
fn aie314_svy_tabulate_tab() {
    let script = r#"
clear all
set obs 200
set seed 21
gen psu = 1 + mod(_n, 20)
gen st = psu > 10
gen double w = 1 + mod(_n, 4)
gen byte a = 1 + (runiform() < .4)
gen byte b = 1 + floor(3 * runiform())
gen double inc = exp(rnormal())
replace inc = . in 41/47
gen double neg = rnormal()
gen byte sub = _n > 30
gen str1 str = "a"
svyset psu [pw=w], strata(st)
matrix TB = J(9, 12, .z)
local row 0
foreach c in "a b, tab(inc)" "a, tab(inc)" "a b if _n > 60, tab(inc) count" "a b, tab(neg)" "a b, tab(inc) se ci" "a b" "a b, tab(nosuch)" "a b, tab(str)" "a b, tab(inc neg)" {
    local ++row
    capture svy, subpop(sub): tabulate `c'
    matrix TB[`row', 1] = _rc
    if _rc continue
    local j 1
    foreach e in N N_sub N_subpop total cun_Pear F_Pear p_Pear df1_Pear {
        local ++j
        matrix TB[`row', `j'] = e(`e')
    }
    matrix b = e(b)
    matrix V = e(V)
    matrix TB[`row', 10] = b[1, 2]
    matrix TB[`row', 11] = V[1, 2]
    matrix TB[`row', 12] = V[2, 2]
}
quietly svy: tabulate a b, tab(inc)
matrix TP = e(Prop)
matrix TO = e(Obs)
"#;
    check(
        DiffCase::new("aie314_svy_tabulate_tab", script),
        &["TB", "TP", "TO"],
    );
}

/// Two outputs of one `ppmlhdfe` command never share a name.  After r(110) Stata keeps the first
/// of them, so the case counts the new variables of the commands that work only.
#[test]
fn aie314_ppmlhdfe_output_names() {
    let script = r#"
clear all
set obs 400
set seed 5
gen firm = 1 + mod(_n, 20)
gen year = ceil(_n / 20)
gen double t = runiform()
gen double x = rnormal()
gen y = floor(exp(.5 + .3 * x + .05 * firm + .02 * firm * t + .02 * year) + 2 * runiform())
gen old = _n
matrix PN = J(16, 3, .z)
local row 0
foreach c in "absorb(a=firm a=year)" "absorb(d1=firm) d(d1)" "absorb(aa=firm#c.t aaSlope1=year)" "absorb(cc=firm#c.t d=year) d(ccSlope1)" "absorb(aaSlope1=year aa=firm##c.t)" "absorb(old=firm old=year)" "absorb(q=firm q=year) d(old)" "absorb(q=firm old=year) d(q)" "absorb(z1=firm year) d(z1)" "absorb(firm year, savefe) d(__hdfe1__)" "absorb(firm##c.t year, savefe) d(__hdfe1__Slope1)" "absorb(__hdfe2__=firm year, savefe)" "absorb(e1=firm e2=year t1=firm#c.t) d(e2)" "absorb(__hdfe2__=firm year)" "absorb(aa=firm#c.t aaSlope2=year)" "absorb(aa=firm##c.t aaslope1=year) d(AA)" {
    local ++row
    quietly describe, short
    local before = r(k)
    capture ppmlhdfe y x, `c'
    matrix PN[`row', 1] = _rc
    if _rc == 0 {
        quietly describe, short
        matrix PN[`row', 2] = r(k) - `before'
    }
    quietly summarize old
    matrix PN[`row', 3] = r(sum)
    keep firm year t x y old
}
"#;
    check(
        DiffCase::new("aie314_ppmlhdfe_output_names", script)
            .require_addons(["ppmlhdfe", "reghdfe", "ftools"]),
        &["PN"],
    );
}

/// A name in `absorb()` must be free also when the term saves only slopes.
#[test]
fn aie314_ppmlhdfe_slope_name_taken() {
    let script = r#"
clear all
set obs 400
set seed 5
gen firm = 1 + mod(_n, 20)
gen year = ceil(_n / 20)
gen double t = runiform()
gen double x = rnormal()
gen y = floor(exp(.5 + .3 * x + .05 * firm + .02 * firm * t + .02 * year) + 2 * runiform())
gen old = _n
gen oldSlope2 = 1
matrix PT = J(6, 2, .z)
local row 0
foreach c in "absorb(old=firm#c.t year)" "absorb(old=firm#c.t)" "absorb(year old=firm#c.t)" "absorb(new=firm#c.t year)" "absorb(new=firm#c.t new=year)" "absorb(q=firm q=firm#c.t) d(old)" {
    local ++row
    capture ppmlhdfe y x, `c'
    matrix PT[`row', 1] = _rc
    quietly describe, short
    matrix PT[`row', 2] = r(k)
    keep firm year t x y old oldSlope2
}
"#;
    check(
        DiffCase::new("aie314_ppmlhdfe_slope_name_taken", script)
            .require_addons(["ppmlhdfe", "reghdfe", "ftools"]),
        &["PT"],
    );
}

/// A row outside `subpop()` that lacks one of the two variables adds no category.
#[test]
fn aie314_svy_tabulate_incomplete_rows() {
    let script = r#"
clear all
set obs 300
set seed 42
gen psu = 1 + mod(_n, 20)
gen st = 1 + (psu > 10)
gen double w = 1 + mod(_n, 4)
gen byte a = 1 + mod(_n, 3)
gen byte b = 1 + mod(floor(_n/3), 3)
gen double inc = exp(rnormal())
gen byte sub = _n > 10
gen byte a4 = cond(sub, a, 4)
gen byte bm = b if sub
gen str1 sm = string(b) if sub
gen byte am = a if sub
gen byte b4 = cond(sub, b, 4)
gen byte bx = cond(_n == 3, .a, bm)
replace a4 = 5 in 299/300
gen byte bin = bm
replace bin = . in 299/300
svyset psu [pw=w], strata(st)
matrix TI = J(13, 13, .z)
local row 0
foreach c in ", subpop(sub): tabulate a4 bm" ", subpop(sub): tabulate a4 bm, tab(inc)" ", subpop(sub): tabulate am b4" ", subpop(sub): tabulate a4 sm" ", subpop(sub): tabulate sm a4, tab(inc)" ", subpop(sub): tabulate a4 bx, missing" ", subpop(sub): tabulate a4" ", subpop(sub): tabulate a4 bin" ": tabulate a4 bin" ": tabulate a4 bin, tab(inc)" ", subpop(sub): tabulate a4 bm if a4 < 5" ", subpop(if inc < 1): tabulate a4 bm" ", subpop(sub): tabulate a4 b" {
    local ++row
    capture svy`c'
    matrix TI[`row', 1] = _rc
    if _rc continue
    local j 1
    foreach e in r c N N_sub cun_Pear F_Pear p_Pear df1_Pear {
        local ++j
        matrix TI[`row', `j'] = e(`e')
    }
    matrix O = e(Obs)
    matrix R = e(Prop)
    matrix V = e(V)
    matrix TI[`row', 10] = colsof(V)
    matrix TI[`row', 11] = R[rowsof(R), 1]
    matrix TI[`row', 12] = O[rowsof(O), 1]
    matrix TI[`row', 13] = V[2, 2]
}
"#;
    check(
        DiffCase::new("aie314_svy_tabulate_incomplete_rows", script),
        &["TI"],
    );
}

/// The categories of `svy: tabulate` are those of all rows, also of rows without a `tab()` value
/// or outside `subpop()`; a category or a table without weight has proportion zero.
#[test]
fn aie314_svy_tabulate_empty_categories() {
    let script = r#"
clear all
set obs 300
set seed 21
gen psu = 1 + mod(_n, 20)
gen st = psu > 10
gen double w = 1 + mod(_n, 4)
gen byte a = 1 + floor(3 * runiform())
gen byte b = 1 + floor(3 * runiform())
gen str2 s = "c" + string(a)
gen byte am = a if _n > 20
gen double inc = exp(rnormal())
gen double cell = inc if a != 1 | b != 2
replace inc = . if a == 2 | b == 1
gen double zero = 0
gen double none = .
gen byte sub = a != 3
gen double wz = cond(a == 2, 0, w)
matrix TC = J(19, 14, .z)
local row 0
foreach c in ": tabulate a b, tab(inc)" ": tabulate a, tab(inc)" ": tabulate b, tab(inc)" ": tabulate a b, tab(zero)" ": tabulate a, tab(zero)" ": tabulate a b, tab(none)" ", subpop(sub): tabulate a b, tab(cell)" ", subpop(sub): tabulate s b" ", subpop(sub): tabulate b s, missing" ", subpop(sub): tabulate s" ", subpop(if b == 2): tabulate a b" ", subpop(if inc < .): tabulate a b, tab(inc)" ": tabulate a b if a == 2, tab(inc)" ": tabulate a b if a < 3, tab(cell)" ": tabulate am b, tab(cell) missing" ": tabulate a b, tab(cell)" ": tabulate b s if inc < 1, tab(inc)" ": tabulate a b" ": tabulate a" {
    local ++row
    if `row' == 1 quietly svyset psu [pw=w], strata(st)
    if `row' == 18 quietly svyset psu [pw=wz]
    capture svy`c'
    matrix TC[`row', 1] = _rc
    if _rc continue
    local j 1
    foreach e in r c N total cun_Pear F_Pear p_Pear df2_Pear {
        local ++j
        matrix TC[`row', `j'] = e(`e')
    }
    matrix b = e(b)
    matrix O = e(Obs)
    matrix R = e(Prop)
    matrix TC[`row', 10] = colsof(e(V))
    matrix TC[`row', 11] = b[1, 2]
    matrix TC[`row', 12] = R[rowsof(R), 1]
    matrix TC[`row', 13] = O[min(2, rowsof(O)), 1]
    * Stata stores no usable variance for a table without weight.
    if inlist(`row', 4, 5) continue
    matrix V = e(V)
    matrix TC[`row', 14] = V[2, 2]
}
"#;
    check(
        DiffCase::new("aie314_svy_tabulate_empty_categories", script),
        &["TC"],
    );
}

/// With standard errors, `svy: tabulate` stores the row or column proportions or the weighted
/// counts it shows; without them always the cell proportions.
#[test]
fn aie314_svy_tabulate_items() {
    let script = r#"
clear all
set obs 300
set seed 21
gen psu = 1 + mod(_n, 20)
gen st = psu > 8
gen double w = 1 + mod(_n, 4)
gen byte a = 1 + (runiform() < .4)
gen byte b = 1 + floor(3 * runiform())
gen byte g = cond(_n < 30, 3, a)
gen double inc = exp(rnormal())
replace inc = . in 50/60
gen double part = cond(g == 3, 0, inc)
gen byte sub = _n > 60
svyset psu [pw=w], strata(st)
matrix TS = J(54, 11, .z)
local row 0
foreach c in "a b" "a b, se" "a b, row se" "a b, col se" "a b, cell se" "a b, count se" "a b, row percent se" "a b, column ci percent" "a b, row deff" "a b, col cv" "a b, row se tab(inc)" "a b, col ci tab(inc) percent" "a b, count se tab(inc)" "g b, row se tab(part)" "a b, row" "a b, col percent" "a b, cell row" "a b, count" "a, se" "a, col se" "a, count deft" "a b, row se missing" "a b if inc < 1, col se" "a b, row col se" "a b, cell count ci" "a, row" "a, row se" {
    foreach s in "" ", subpop(sub)" {
        local ++row
        capture svy`s': tabulate `c'
        matrix TS[`row', 1] = _rc
        if _rc continue
        matrix b = e(b)
        matrix V = e(V)
        local k = colsof(b)
        matrix TS[`row', 2] = b[1, 1]
        matrix TS[`row', 3] = b[1, 2]
        matrix TS[`row', 4] = b[1, `k']
        matrix TS[`row', 5] = V[1, 1]
        matrix TS[`row', 6] = V[1, 2]
        matrix TS[`row', 7] = V[2, 2]
        matrix TS[`row', 8] = V[1, `k' / 2 + 1]
        matrix TS[`row', 9] = strpos("cell count row column", e(setype))
        matrix TS[`row', 10] = e(F_Pear)
        matrix R = e(Prop)
        matrix TS[`row', 11] = R[1, 1]
    }
}
"#;
    check(DiffCase::new("aie314_svy_tabulate_items", script), &["TS"]);
}

/// Proportions of a row or column without observations in the subpopulation have no variance;
/// an empty cell of another row has one.
#[test]
fn aie314_svy_tabulate_empty_groups() {
    let script = r#"
clear all
set obs 100
gen psu = 1 + mod(_n, 10)
gen st = psu > 5
gen w = 1 + mod(_n, 3)
gen a = 1 + (_n > 40)
gen b = 1 + mod(_n, 2)
gen t = 1 + mod(_n, 3)
gen one = 1
gen first = a == 1
gen notcell = t != 2 | b != 1
gen nottwo = t != 2
gen part = cond(t == 2, 0, _n)
svyset psu [pw=w], strata(st)
matrix TE = J(21, 10, .z)
local row 0
foreach c in ", subpop(first): tabulate a b, row se" ", subpop(first): tabulate a b, col se" ", subpop(first): tabulate a b, count se" ", subpop(first): tabulate a b, se" ", subpop(first): tabulate a b, row percent ci" ", subpop(first): tabulate b a, col deff" ", subpop(first): tabulate b a, col deft percent" ", subpop(if b == 2): tabulate a b, col cv" ", subpop(notcell): tabulate t b, row se" ", subpop(notcell): tabulate t b, col ci" ", subpop(nottwo): tabulate t b, row se" ", subpop(nottwo): tabulate t b, col se" ", subpop(nottwo): tabulate b t, col ci" ", subpop(first): tabulate a, se" ", subpop(first): tabulate a, count se" ", subpop(nottwo): tabulate t, col percent se" ": tabulate t b, row se tab(part)" ": tabulate b t, col se tab(part)" ": tabulate t b, count se tab(part)" ", subpop(first): tabulate a b, row" ": tabulate a b, row se subpop(first)" {
    local ++row
    capture svy`c'
    matrix TE[`row', 1] = _rc
    if _rc continue
    matrix b = e(b)
    matrix V = e(V)
    local k = colsof(b)
    matrix TE[`row', 2] = b[1, 1]
    matrix TE[`row', 3] = b[1, `k']
    local j 3
    foreach at in "1, 1" "1, 2" "2, 2" "1, `k'" "2, `k'" "`k', `k'" "`k', 1" {
        local ++j
        * What Stata stores here for "missing" is not one of its missing values.
        matrix TE[`row', `j'] = real(string(V[`at'], "%18.0g"))
    }
}
quietly svy, subpop(first): tabulate a b, row se
lincom _b[p11] - _b[p21]
matrix TL = r(estimate), r(se), r(p), r(lb), r(df)
matrix TO = J(1, 34, .z)
local col 0
foreach c in "one b, col se" "one b, col" "one b, row se" "one b, count ci" "a one, row se" "a one, row" "a one, col se" "a one" "one, col se" "one, col" "one, se" "a b if a == 1, col se" "a b if a == 1, row se" "a b if b == 2, row percent" "a b if b == 2, col percent" "one b, col row" "a, row" "a, col" "a, count col" "a, col col" "a b, col col" "a b, col column se" "a b, row row" "a b, cell cell" "a b, count cou" "a b, cou" "a b, cel se" "a b, colu se" "a b, perc" "a b, co" "a b, ce" "a b, ro" "a b, pe" "a b, cou se" {
    local ++col
    capture svy: tabulate `c'
    matrix TO[1, `col'] = _rc
}
"#;
    check(
        DiffCase::new("aie314_svy_tabulate_empty_groups", script),
        &["TE", "TL", "TO"],
    );
}

/// A stratum with one unit makes all of `e(V)` zero under `singleunit(missing)`, also for empty
/// rows and columns. Under the other rules these stay without a variance.
#[test]
fn aie314_svy_tabulate_empty_groups_single_unit() {
    let script = r#"
clear all
set obs 60
gen st = cond(_n <= 10, 1, cond(_n <= 35, 2, 3))
gen psu = cond(st == 1, 1, cond(st == 2, 1 + mod(_n, 3), 1 + mod(_n, 4)))
gen w = 1 + mod(_n, 2)
gen a = 1 + (_n > 30)
gen b = 1 + mod(_n, 2)
gen zero = 0
gen part = cond(a == 1, 0, _n)
gen full = cond(st == 1, 1, 50)
gen large = 50
matrix S = J(54, 5, .z)
matrix L = J(1, 2, .z)
local row 0
foreach d in "singleunit(missing)" "singleunit(certainty)" "singleunit(scaled)" "singleunit(centered)" "fpc(full)" "fpc(large)" {
    quietly svyset psu [pw=w], strata(st) `d'
    foreach c in ", subpop(if a == 1): tabulate a b, row se" ", subpop(if b == 1): tabulate a b, col se" ", subpop(if a == 1): tabulate a b, row percent ci" ", subpop(if a == 1): tabulate a b, row deff" ", subpop(if a == 2): tabulate a b, row se" ", subpop(if a == 1): tabulate a b, count se" ": tabulate a b, cell se tab(zero)" ": tabulate a b, row se tab(part)" ": tabulate a, se tab(zero)" {
        local ++row
        quietly svy`c'
        matrix V = e(V)
        local k = colsof(V)
        local missing 0
        local sum 0
        forvalues i = 1/`k' {
            forvalues j = 1/`k' {
                * What Stata stores here for "missing" is not one of its missing values.
                local v = real(string(V[`i', `j'], "%18.0g"))
                if missing(`v') local ++missing
                else local sum = `sum' + `i' * `j' * `v'
            }
        }
        matrix S[`row', 1] = `missing'
        matrix S[`row', 2] = `sum'
        matrix S[`row', 3] = real(string(V[1, 1], "%18.0g"))
        matrix S[`row', 4] = real(string(V[`k', `k'], "%18.0g"))
        matrix S[`row', 5] = real(string(V[`k', 1], "%18.0g"))
        if `row' == 1 | `row' == 7 {
            quietly lincom _b[p21]
            matrix L[1, 1 + (`row' == 7)] = r(se)
        }
    }
}
"#;
    check(
        DiffCase::new("aie314_svy_tabulate_empty_groups_single_unit", script),
        &["S", "L"],
    );
}

/// Empty rows have a missing variance only if some stratum contributes to the variance. A stratum
/// sampled completely does not, and `singleunit(scaled)` does not count it.
#[test]
fn aie314_svy_strata_without_variance() {
    let script = r#"
clear all
set obs 40
gen w = 1 + mod(_n, 2)
gen b = 1 + mod(_n, 2)
gen y = mod(_n * 7, 11)
gen zero = 0
gen one = 1
gen four = 4
gen two = 1 + (_n > 20)
gen u = 1 + mod(_n, 4)
gen even = 1 + mod(int(_n / 2), 2)
gen a = 1 + mod(ceil(_n / 4), 2)
gen c = 1 + (_n > 8)
gen uc = cond(c == 1, 1, u)
gen fc = cond(c == 1, 1, 50)
gen fmix = cond(two == 1, 4, 50)
gen three = 1 + mod(_n, 3)
gen s = ceil(_n / 10)
gen us = cond(inlist(s, 1, 4), 1, u)
gen fs = cond(s == 1, 1, cond(s == 2, 4, 40))
gen fr = cond(s == 1, .5, cond(s == 2, 1, .25))
matrix S = J(90, 5, .z)
matrix L = J(18, 2, .z)
local design 0
local row 0
foreach d in "u two one missing a" "u two four missing a" "u two fmix missing a" "uc c fc missing c" "uc c fc centered c" "one three . certainty c" "one three . scaled c" "one three . centered c" "one one . certainty c" "us s fs missing a" "us s fs certainty a" "us s fs scaled a" "us s fs centered a" "us s fr scaled a" "us s . scaled a" "even two . missing a" "u two one scaled a" "one two fmix certainty two" {
    local ++design
    tokenize `d'
    local fpc = cond("`3'" == ".", "", "fpc(`3')")
    quietly svyset `1' [pw=w], strata(`2') `fpc' singleunit(`4')
    local g `5'
    foreach c in ", subpop(if `g' == 1): tabulate `g' b, row se" ", subpop(if `g' == 1): tabulate `g' b, count se" ": tabulate `g' b, cell se tab(zero)" ": mean y, over(b)" ": regress y b" {
        local ++row
        quietly svy`c'
        matrix V = e(V)
        local k = colsof(V)
        local missing 0
        local sum 0
        forvalues i = 1/`k' {
            forvalues j = 1/`k' {
                * What Stata stores here for "missing" is not one of its missing values.
                local v = real(string(V[`i', `j'], "%18.0g"))
                if missing(`v') local ++missing
                else local sum = `sum' + `i' * `j' * `v'
            }
        }
        matrix S[`row', 1] = `missing'
        matrix S[`row', 2] = `sum'
        matrix S[`row', 3] = real(string(V[1, 1], "%18.0g"))
        matrix S[`row', 4] = real(string(V[`k', `k'], "%18.0g"))
        matrix S[`row', 5] = e(df_r)
        if mod(`row', 5) == 1 {
            capture lincom _b[p21]
            matrix L[`design', 1] = _rc
            if _rc == 0 matrix L[`design', 2] = r(se)
        }
    }
}
"#;
    check(
        DiffCase::new("aie314_svy_strata_without_variance", script),
        &["S", "L"],
    );
}

/// A cell without observations keeps 0 in its row and column of `e(V)`, also when its own row or
/// column of the table is empty. Two cells with observations have a missing covariance if one of
/// them is a proportion of nothing.
#[test]
fn aie314_svy_tabulate_unobserved_cells() {
    let script = r#"
clear all
set obs 72
gen s = 1 + (_n > 36)
gen u = 1 + mod(_n, 4)
gen w = 1 + mod(_n, 2)
gen wz = cond(mod(ceil(_n / 4), 3) == 1, 0, w)
gen s1 = cond(_n <= 8, 1, cond(_n <= 40, 2, 3))
gen u1 = cond(s1 == 1, 1, u)
gen a1 = 1 + mod(ceil(_n / 4), 2)
gen b1 = cond(a1 == 2, 1, 1 + mod(_n, 2))
gen a2 = 1 + mod(ceil(_n / 4), 3)
gen b2 = cond(a2 == 2, 1 + 2 * mod(_n, 2), cond(a2 == 3, 2 + mod(_n, 2), 1 + mod(_n, 3)))
gen a3 = a2
gen b3 = cond(a3 == 3, 2, 1 + mod(_n, 2))
gen a4 = cond(mod(_n, 9) == 0, ., a2)
gen b4 = b2
gen zero = 0
gen part = .
gen gone = .
matrix U = J(140, 6, .z)
local row 0
forvalues t = 1/4 {
    quietly replace part = cond(a`t' == 2, 0, _n)
    quietly replace gone = cond(b`t' == 2, ., _n)
    local missing = cond(`t' == 4, "missing", "")
    foreach d in "u [pw=w], strata(s)" "u [pw=wz], strata(s)" "u1 [pw=w], strata(s1) singleunit(missing)" "u1 [pw=w], strata(s1) singleunit(certainty)" "u1 [pw=w], strata(s1) singleunit(scaled)" "u1 [pw=w], strata(s1) singleunit(centered)" {
        if `t' == 3 & strpos("`d'", "u1") continue
        quietly svyset `d'
        foreach c in "row se|, subpop(if a`t' == 1)" "col se|, subpop(if b`t' == 1)" "cell se tab(zero)|" "row ci tab(part)|" "col se tab(gone)|" "row se tab(zero)|" "count se|, subpop(if a`t' != 2)" {
            local ++row
            local cut = strpos("`c'", "|")
            local options = substr("`c'", 1, `cut' - 1)
            local subpop = substr("`c'", `cut' + 1, .)
            quietly svy`subpop': tabulate a`t' b`t', `options' `missing'
            matrix V = e(V)
            matrix O = e(Obs)
            local k = colsof(V)
            local missing_pairs 0
            local places 0
            local sum 0
            forvalues i = 1/`k' {
                forvalues j = 1/`k' {
                    * What Stata stores here for "missing" is not one of its missing values.
                    local v = real(string(V[`i', `j'], "%18.0g"))
                    if missing(`v') {
                        local ++missing_pairs
                        local places = `places' + `i' * `i' * (`j' + 3)
                    }
                    else local sum = `sum' + `i' * `j' * `v'
                }
            }
            matrix U[`row', 1] = `missing_pairs'
            matrix U[`row', 2] = `places'
            matrix U[`row', 3] = `sum'
            matrix U[`row', 4] = real(string(V[`k', `k'], "%18.0g"))
            matrix U[`row', 5] = O[rowsof(O), 1]
            matrix b = e(b)
            matrix U[`row', 6] = b[1, 2]
        }
    }
}
"#;
    check(
        DiffCase::new("aie314_svy_tabulate_unobserved_cells", script),
        &["U"],
    );
}

/// `svy: tabulate` leaves nothing in `r()`, with or without output, so there is no table for
/// `putdocx`. Options that switch something on take no argument.
#[test]
fn aie314_svy_tabulate_leaves_no_results() {
    let script = r#"
clear all
set obs 72
gen s = 1 + (_n > 36)
gen u = 1 + mod(_n, 4)
gen w = 1 + mod(_n, 2)
gen a = 1 + mod(ceil(_n / 4), 2)
gen b = 1 + mod(_n, 2)
gen x = mod(_n * 7, 11)
svyset u [pw=w], strata(s)
matrix R = J(14, 6, .z)
local row 0
foreach c in ": tabulate a b" ": tabulate a b, row se" ": tabulate a, count ci tab(x)" ", subpop(if a == 1): tabulate a b, col se" ", level(90): tabulate a b, cell row" ", noheader: tabulate a b, se" ": tabulate a b, missing percent" {
    foreach q in "" "quietly" {
        local ++row
        quietly summarize x
        `q' svy`c'
        matrix R[`row', 1] = `: word count `: r(scalars)''
        matrix R[`row', 2] = `: word count `: r(macros)''
        matrix R[`row', 3] = `: word count `: r(matrices)''
        matrix R[`row', 4] = r(is_svysum)
        matrix R[`row', 5] = r(N)
        capture putdocx clear
        putdocx begin
        capture putdocx table t = etable
        matrix R[`row', 6] = _rc
        putdocx clear
    }
}
matrix A = J(18, 4, .z)
local row 0
foreach o in cell count row column se ci deff deft cv percent missing pearson obs nolabel vertical stubwidth cellwidth csepwidth {
    local ++row
    local col 0
    foreach argument in "(1)" "()" "(x)" {
        local ++col
        if inrange(`row', 16, 18) & `col' > 1 continue
        capture svy: tabulate a b, `o'`argument'
        matrix A[`row', `col'] = _rc
    }
}
"#;
    check(
        DiffCase::new("aie314_svy_tabulate_leaves_no_results", script),
        &["R", "A"],
    );
}

/// The table shows what was asked for, in percent if wanted, also without standard errors.
#[test]
fn aie314_svy_tabulate_shows_items() {
    let mut session = StataSession::new(std::env::temp_dir());
    let out = session
        .run_script(
            "set obs 8\ngen a = 1 + mod(_n, 2)\ngen b = _n > 5\ngen u = ceil(_n / 2)\nsvyset u\n\
             svy: tabulate a b, row percent\ndisplay \"NEXT\"\n\
             svy: tabulate a b, row percent se\ndisplay 100 * _se[p11]",
        )
        .expect("svy: tabulate should succeed")
        .output;
    let (plain, with_se) = out.split_once("NEXT").expect("two tables");
    let shown = |text: &str| -> Vec<f64> {
        let line = text.lines().find(|l| l.contains("p11 |")).expect("p11 row");
        let words = line.split_whitespace().skip(2).take(2);
        words.map(|w| w.parse().expect("a number")).collect()
    };
    let last = with_se.lines().last().expect("the displayed value");
    let se: f64 = last.trim().parse().expect("a number");
    for text in [plain, with_se] {
        assert!(text.contains("Key: row percentage"));
        let [b, shown_se] = shown(text)[..] else {
            panic!("estimate and standard error expected");
        };
        assert!((b - 50.0).abs() < 1e-4, "{b}");
        assert!((shown_se - se).abs() < 1e-4, "{shown_se} vs {se}");
    }
}
