//! Clean-room synthetic differential parity tests: `zinb`.
//!
//! - Estimates, variances and `e()` of `zinb` by link, offset, weight, variance and `version`.
//! - Every step of its optimizer, where the likelihood is concave and where it is not, and fits
//!   that cannot converge.
//! - The base levels of factor variables in and across the two equations, and data at the limits of
//!   the likelihoods of `zinb` and of the Poisson model behind option `zip`.
//! - `predict`, `test`, `lincom`, `nlcom`, `estat ic` and `r(table)` after `zinb`.
//! - Return codes of its options and models, and two corners of `qreg` and `bsqreg`.

use std::sync::{Mutex, MutexGuard};

use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn check(case_id: &str, script: &str, matrices: &[&str], abs_tol: f64, rel_tol: f64) {
    let case = DiffCase::new(case_id, format!("{DATA}{script}"))
        .require_matrices(matrices.iter().copied())
        .tolerances(abs_tol, rel_tol);
    let _guard = engine_lock();
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m24 parity failed for {}: {e:?}", case.case_id));
}

/// `y` is overdispersed with many zeros, `low` is not overdispersed at all.
const DATA: &str = r#"
clear all
set more off
set obs 240
set seed 2024
generate long id = _n
generate double x = rnormal()
generate double x3 = 2 * x
generate double z = rnormal()
generate byte f = mod(_n, 3)
generate byte g = mod(_n, 24)
generate byte w = 1 + mod(_n, 2)
generate double pw = .5 + mod(_n, 3)
generate double off = runiform() / 2
generate double expo = mod(_n, 5)
generate byte five = mod(_n, 5)
generate byte none = 0
generate str2 s = "a"
generate long y = floor(-1.6 * exp(.6 + .5 * x) * ln(runiform()) * exp(.5 * rnormal()))
replace y = 0 if runiform() < invlogit(-.7 + .9 * z)
generate byte low = (runiform() < .25) + (runiform() < .1)
generate double big = 1e6 * y
generate byte gone = g == 0
generate long sep = y * !gone
generate double sure = cond(gone, -800, 0)
generate byte early = id < 20
generate int part = g if id > 40
"#;

const ESTIMATES: &str = r#"
matrix ZE = J(43, 33, .z)
local row 0
foreach c in "y x, inflate(z)" "y x i.f x3, inflate(z i.f) irr" "y x, inflate(z) probit" "y x, inflate(z, offset(off)) exposure(expo)" "y x [fw=w] if x < 1 | z > 0, inflate(z) exposure(expo)" "y x if id < 200, inflate(z, noconstant) offset(off)" "y x, inflate(_cons)" "y, inflate(z)" "y x, inflate(z) noconstant" "y x, inflate(z x) vce(robust)" "y x, inflate(z) vce(cluster g)" "y, inflate(z) vce(cluster g)" "y x, inflate(z) vce(opg)" "y x [fw=w], inflate(z)" "y x [pw=pw], inflate(z)" "y x [iw=pw], inflate(z)" "y x [fw=w], inflate(z) cluster(g)" "y x, inflate(z) zip" "y x, inflate(z) zip probit" "y c.x##c.x, inflate(c.z#i.f)" "y x, inflate(z) difficult nolog level(90)" "y x, inflate(none, noconstant) zip" "y x, inflate(none, noconstant offset(off))" "y x, inflate(, offset(off))" "big x, inflate(z) zip" "y x, inflate(z, noconstant offset(off)) zip iterate(0)" "y x, inflate(none, noconstant) vce(robust) iterate(1)" "y x, inflate(z) tol(1e-9) ltol(1e-9)" "y x, inflate(z) vce(cluster five) iterate(2)" "y x, inflate(z) vce(cluster five)" "sep x gone, inflate(z) offset(sure)" "sep gone x, inflate(z) offset(sure) vce(robust)" "sep gone, inflate(z) offset(sure) vce(cluster g)" "sep x, inflate(z gone) offset(sure) vce(robust)" "sep x gone, inflate(z) vce(robust) iterate(6)" "sep x gone, inflate(z) noconstant vce(robust)" "sep gone x, inflate(z) noconstant exposure(w)" "y x, inflate(z) gtolerance(1e-9)" "y x early, inflate(z) vce(cluster part)" "y x early [pw=pw], inflate(z) cluster(part)" "y x early [fw=w], inflate(z) cluster(part) vce(oim)" {
    foreach v in 19 10 {
        if `v' == 10 & !inlist("`c'", "y x, inflate(z)", "y x, inflate(z) vce(cluster g)") continue
        local ++row
        capture version `v': zinb `c'
        matrix ZE[`row', 1] = _rc
        local j 1
        foreach e in N N_zero k k_eq rank df_m df_c ic converged consonly k_autoCns N_clust ll ll_0 chi2 p ll_cp chi2_cp {
            local ++j
            capture matrix ZE[`row', `j'] = e(`e')
        }
        matrix ZE[`row', 20] = (8 * ("`e(singularHmethod)'" == "hybrid")) + (4 * ("`e(chi2type)'" == "LR")) + (2 * ("`e(inflate)'" == "logit")) + ("`e(vcetype)'" == "Robust")
        quietly count if e(sample)
        matrix ZE[`row', 33] = r(N)
        matrix b = e(b)
        matrix V = e(V)
        local names : coleq b
        matrix ZE[`row', 21] = `: word count `: list uniq names''
        local scalars : e(scalars)
        matrix ZE[`row', 22] = ("`: word `= colsof(b)' of `names''" == "lnalpha") + (2 * (`: list posof "chi2" in scalars' > 0))
        forvalues j = 1/5 {
            local i = colsof(b) - 5 + `j'
            if `i' < 1 continue
            matrix ZE[`row', 22 + `j'] = b[1, `i']
            matrix ZE[`row', 27 + `j'] = V[`i', `i']
        }
    }
}
quietly zinb y x i.f [pw=pw], inflate(z) iterate(2)
matrix ZG = e(gradient)
matrix ZB = e(V_modelbased)
* Large counts with little overdispersion, where `ln(alpha)` has few digits.
matrix ZH = J(6, 8, .z)
local row 0
foreach at in "16.1 5e-8" "15 2e-7" "11 3e-5" {
    gettoken level spread : at
    capture drop mean many
    generate double mean = exp(`level' + (.3 * x))
    generate double many = max(0, round(mean + (sqrt(mean * (1 + (`spread' * mean))) * rnormal())))
    quietly replace many = 0 if y == 0
    foreach o in "" "vce(robust) probit" {
        local ++row
        capture zinb many x, inflate(z) `o'
        matrix ZH[`row', 1] = _rc
        matrix ZH[`row', 2] = e(converged)
        matrix ZH[`row', 3] = e(ll)
        matrix ZH[`row', 4] = _b[x]
        matrix ZH[`row', 5] = _b[_cons]
        matrix ZH[`row', 6] = _b[inflate:z]
        matrix ZH[`row', 7] = round(1e5 * _se[x], .01)
        matrix ZH[`row', 8] = round(_b[/lnalpha], .01)
    }
}
"#;

#[test]
fn wave2c_m24_zinb_estimates_parity() {
    let matrices = ["ZE", "ZG", "ZB", "ZH"];
    check(
        "wave2c_m24_zinb_estimates",
        ESTIMATES,
        &matrices,
        1e-7,
        1e-6,
    );
}

/// The likelihood of `low` rises without end, until `exp()` of the inflation index overflows. Its
/// steps in between depend on rounding, since `alpha` goes to 0. In `sep` a dummy has only zeros,
/// so its curvature vanishes: it gets no variance and leaves `e(rank)`. `ZL` holds the log of a
/// search that comes to a stand, and `ZD` the steps of `difficult`. `ZF` holds rare counts, where
/// each step gains little, and ends that are flat.
const STEPS: &str = r#"
matrix ZD = J(21, 6, .z)
local row 0
foreach c in "sep x gone, inflate(z)" "sep x gone, inflate(_cons)" "sep x gone, inflate(z x) probit" {
    foreach k in 1 2 3 4 5 6 . {
        local ++row
        local limit = cond(`k' < ., "iterate(`k')", "")
        capture zinb `c' difficult `limit'
        matrix ZD[`row', 1] = _rc
        matrix ZD[`row', 2] = e(ic)
        matrix ZD[`row', 3] = e(ll_0)
        matrix ZD[`row', 4] = e(ll)
        matrix ZD[`row', 5] = _b[x]
        matrix ZD[`row', 6] = _b[/lnalpha]
    }
}
matrix ZF = J(7, 5, .z)
local row 0
foreach c in "3 .05 rare, inflate(z x) probit iterate(25)" "13 .05 rare, inflate(x) iterate(14)" "9 .06*(.3+x^2) rare x, inflate(i.f z) difficult exposure(size) iterate(5)" "25 .06*(.3+x^2) rare x [pw=pw], inflate(z) exposure(size) iterate(9)" "26 .06*(.3+x^2) rare x i.f, inflate(lsize) difficult iterate(9)" "27 .06*(.3+x^2) rare x i.f, inflate(lsize) difficult iterate(9)" "0 0 sep x, inflate(z gone) gtolerance(1e-30)" {
    local ++row
    gettoken seed c : c
    gettoken chance c : c
    set seed `seed'
    capture drop size lsize hit rare
    generate double size = exp(8 + 1.5 * rnormal())
    generate double lsize = ln(size)
    generate double hit = runiform()
    generate long rare = (hit < `chance') * (1 + floor(-4 * ln(runiform())))
    capture zinb `c'
    matrix ZF[`row', 1] = _rc
    matrix ZF[`row', 2] = e(ic)
    matrix ZF[`row', 3] = e(ll_0)
    matrix ZF[`row', 4] = e(ll)
    matrix b = e(b)
    matrix ZF[`row', 5] = b[1, 1]
}
matrix ZS = J(34, 14, .z)
local row 0
foreach c in "y x, inflate(z)" "y x if g < 12, inflate(z x) exposure(expo)" "sep x 0.g, inflate(z)" "low x, inflate(z)" {
    foreach k in 0 1 2 3 4 5 7 9 . {
        if strpos("`c'", "low") & inrange(`k', 5, 9) continue
        local ++row
        local limit = cond(`k' < ., "iterate(`k')", "")
        capture zinb `c' `limit'
        matrix ZS[`row', 1] = _rc
        matrix ZS[`row', 2] = e(rc)
        matrix ZS[`row', 3] = e(ic)
        matrix ZS[`row', 4] = e(converged)
        matrix ZS[`row', 5] = e(ll_0)
        matrix L = e(ilog)
        forvalues j = 1/3 {
            matrix ZS[`row', 5 + `j'] = L[1, `j']
        }
        matrix ZS[`row', 9] = e(ll)
        matrix b = e(b)
        matrix ZS[`row', 10] = b[1, 1]
        matrix ZS[`row', 11] = b[1, 2]
        matrix V = e(V)
        matrix ZS[`row', 12] = e(rank)
        matrix ZS[`row', 13] = V[2, 2]
        if !strpos("`c'", "low") matrix ZS[`row', 14] = V[colsof(V), colsof(V)]
    }
}
quietly replace y = 0 in 1
quietly replace z = 5 in 1
quietly replace off = cond(_n == 1, 706, 0)
matrix ZL = J(4, 22, .z)
local row 0
foreach k in 10 19 25 . {
    local ++row
    local limit = cond(`k' < ., "iterate(`k')", "")
    capture zinb y x, inflate(z, offset(off)) noconstant `limit'
    matrix ZL[`row', 1] = _rc
    matrix ZL[`row', 2] = "`e(cmdline)'" == ""
    matrix ZL[`row', 3] = e(ilog)
}
"#;

#[test]
fn wave2c_m24_zinb_steps_parity() {
    let matrices = ["ZS", "ZL", "ZD", "ZF"];
    check("wave2c_m24_zinb_steps", STEPS, &matrices, 1e-6, 1e-6);
}

/// `ZV` holds models whose equations have single, marked and default base levels, with a number
/// made of the names of the coefficients. `ZW` holds models with one row at the limits of the
/// likelihoods, `ZX` the options of the table, `ZY` `predict` without some of the variables, `ZR`
/// the same for no rows, `ZN` fits that fail, and `ZO` the probability of one large count.
const LIMITS: &str = r#"
generate byte h = 1 + (mod(_n, 7) < 3)
capture program drop hold
program hold
    args row
    local names
    if _rc == 0 {
        matrix b = e(b)
        local all : colfullnames b
        local all : subinstr local all "/:" "/"
        local j 0
        foreach name of local all {
            local ++j
            if b[1, `j'] == 0 local name `name'=0
            local names `names' `name'
        }
        matrix ZV[`row', 2] = (e(ll), e(ll_0), e(df_m), e(df_c), e(k_autoCns), e(rank))
    }
    mata: st_local("digest", strofreal(hash1(st_local("names"), 1e6), "%9.0f"))
    matrix ZV[`row', 8] = `digest'
end
matrix ZV = J(94, 8, .z)
local row 0
foreach c in ///
    "i.f | z" "ib2.f | i.f" "ib1.f | ib1.f" "ib1.f#i.h | z" "ib(last).f#i.h | i.h" "i.h#i.f | z" ///
    "ib1.f##i.h | z" "i.f | 0.f" "0.f | i.f" "ib2.f | 2.f" "i.f | 0.f#i.h" "i.f | 1bn.f" ///
    "i.f | 0bn.f#1.h" "ibn.f | z" "1.f | 2.f" "0.f | 0.f" "0.f#i.h | z" "1.f#i.h | z" ///
    "i.h 0.f#i.h | z" "0.f#i.h ib1.f#c.x | z" "0.f#ib2.h | z" "z | 0.f#i.h 0.f#i.w" ///
    "0.f#1b.h i.h | z" "1b.f | z" "1b.f 1.f | i.f" "1b.f 0.f#c.x | z" "1b.f 0.f#c.x 1.f#c.x | z" ///
    "1b.f#i.h | z" "1b.f##i.h | z" "z | 2b.f##i.h" "1b.f##i.h | i.f" "1b.f#1b.h | z" ///
    "1b.f##2b.h | ib1.f" "2b.h#ib2.f | z" "1b.f#c.x 0.f 2.f | z" "i.h 1b.h | z" ///
    "2.f ib1.f#c.x | z" "ib1.f#c.x 2.f | z" "0.f | i.f | 2" "2.f | z | 2" "0.f#i.h | 0.f | 2" ///
    "1b.f 2.f | z | 7" "0.f i.h##0.f | z" "i.f#i.h | z | default | f == 1" ///
    "i.f#i.h | i.f | default | f == 1" "ib1.f#i.h | z | default | f == 1" ///
    "ib(last).f#i.h | z | default | f == 1" "0.f#i.h 1.f#i.h | z | default | f == 1" ///
    "i.f#c.x | i.f#i.h | default | f == 1" "i.f#i.h | z | 1 | f == 1" "i.f#i.h | z | 0 | f != 0" ///
    "i.f#i.h i.f | z | 0 | f != 0" "0.f | z | 0 | f != 0" "i.f#i.h i.h | z | default | f == 1" ///
    "c.x#i.f x | i.f#i.h i.f | default | h == 1" "ib1.f#i.h 1.f##c.x | z" ///
    "ib1.f#c.x 1.f##i.h | z" "ib2.h#c.x 2.h##i.f | z" "i.f#i.h | i.h#i.f" "i.h#i.f | 1.f#i.h" ///
    "c.x#c.z | c.z#c.x" "ibn.f#i.h 1.f | z | 1" "1bn.f | z | 1" "1b.f##i.h | z | 2" ///
    "ib0.f#i.h | z | default | f != 0" "ib0.f#i.h i.f | z | default | f != 0" ///
    "1.f#i.h ib0.f | z | default | f != 0" "z | ib0.f#i.h ib0.f#i.w | default | f != 0" ///
    "ib0.f#1.h | z | default | f != 0" "ib0.f#1.h 2.h | z | default | f != 0" ///
    "ib0.f#c.x | z | last | f != 0" "ib0.f#i.h i.h | z | 2 | f != 0" ///
    "ib0.f#i.h | z | none | f != 0" "ib0.f#i.h | z | 0 | f != 0" ///
    "ib0.f#i.h 0.f | z | default | f != 0" "ib0.f#i.h 0.f#i.w | z | default | f != 0" ///
    "ib0.f#i.h | i.f#i.w | first | f != 0" "ib2.f#i.h 2.f | z | default | f == 1" ///
    "ib2.f#i.h i.f | z | default | f == 1" "i.f#i.h | z | frequent | id != 3" ///
    "1.f#i.h | 2.f#i.h | freq | id != 3" "ib0.f#i.h | z | frequent | f != 0 & id != 1" ///
    "ib1.h#i.f | z | 1 | h == 1" "i.f#ib1.h | z | 2 | h == 1" ///
    "ib1.h#ib2.f | i.f#ib1.h | 2 | h == 1" "i.f#ib1.h | z | last | h == 1" ///
    "ib1.h | z | default | h == 1" "z | ib1.h i.f | default | h == 1" ///
    "ib1.h##2.f | z | default | h == 1" "ib1.h##c.x | z | default | h == 1" ///
    "1.f ib1.f | ib2.f 2.f" "1.f##2.h ib1.f | z" "1.f##i.h ib1.f | z" "1.f ib1.f i.f#c.x | z" {
    local ++row
    tokenize "`c'", parse("|")
    fvset base default f
    if "`5'" != "" fvset base `5' f
    local if
    if "`7'" != "" local if if `7'
    capture zinb y x `1' `if', inflate(z `3') iterate(25)
    matrix ZV[`row', 1] = _rc
    hold `row'
}
fvset base default f
generate double a = 0
generate double b = 0
gsort y id
matrix ZW = J(18, 6, .z)
local row 0
foreach c in ///
    "0 0 zip" "100 0 zip" "140 0 zip iterate(3)" "340 0 zip iterate(2)" "710 0 zip" ///
    "0 0 zip probit iterate(2)" "0 -20" "0 -36" "0 -38" "3 -36" "3 -37" "50 -300" "10 -650" ///
    "0 -25 probit" "0 -28 probit" "50 0 zip iterate(1)" {
    local ++row
    gettoken eta c : c
    gettoken zeta c : c
    quietly replace a = `eta' in 1
    quietly replace b = `zeta' in 1
    capture zinb y x, inflate(z, offset(b)) offset(a) `c'
    matrix ZW[`row', 1] = _rc
    if _rc continue
    matrix ZW[`row', 2] = (e(ic), e(ll), e(ll_0), e(ll_cp), e(rank))
}
* Counts with less dispersion than those of Poisson.
generate byte under = cond(y > 0, 6 + mod(id, 3), 0)
foreach o in "" "probit" {
    local ++row
    capture zinb under x, inflate(z) `o'
    matrix ZW[`row', 1] = _rc
    matrix ZW[`row', 3] = round(e(ll), 1e-4)
}
matrix ZX = J(26, 4, .z)
local row 0
foreach o in ///
    "fvwrap(3)" "fvwrap(2.0)" "fvwrap(2.5)" "fvwrap(-1)" "fvwrap(x)" "fvwrap()" ///
    "fvwrapon(wo)" "fvwrapon(width)" "fvwrapon(w)" "fvwrapon(WORD)" "cformat(%9.2f)" ///
    "pformat(%5.3f)" "sformat(9)" "cformat(%9s)" "cformat()" "level(90) level(80)" ///
    "level(90) level()" "level() level(80)" "level(90) level(80) level(70)" ///
    "level() level() level(90)" "level() level() level()" "level(80) level() level()" ///
    "level() level(80) level()" "level() level() level() level()" ///
    "cnsreport cnsreport" "cnsreport cnsreport cnsreport" {
    local ++row
    capture zinb y x, inflate(z) iterate(1) `o'
    matrix ZX[`row', 1] = _rc
    if _rc == 0 matrix ZX[`row', 2] = r(level)
    quietly zinb y x, inflate(z) iterate(1)
    capture zinb, `o'
    matrix ZX[`row', 3] = _rc
    if _rc == 0 matrix ZX[`row', 4] = r(level)
}
matrix ZY = J(24, 2, .z)
local row 0
foreach gone in w z off expo {
    quietly zinb y w, inflate(z, offset(off)) exposure(expo)
    preserve
    drop `gone'
    foreach o in "n" "n nooffset" "pr" "ir nooffset" "xb nooffset" "xb equation(inflate)" {
        local ++row
        capture predict double P, `o'
        matrix ZY[`row', 1] = _rc
        if _rc continue
        matrix ZY[`row', 2] = P[9]
        drop P
    }
    restore
}
* The variables have to be there even if no row asks for them.
matrix ZR = J(30, 1, .z)
local row 0
foreach gone in w z off expo none {
    quietly zinb y w, inflate(z, offset(off)) exposure(expo)
    preserve
    drop `gone'
    foreach o in "n" "n nooffset" "xb" "stdp nooffset" "xb equation(inflate)" {
        local ++row
        capture predict double P if 0, `o'
        matrix ZR[`row', 1] = _rc
        capture drop P
    }
    quietly drop if 1
    local ++row
    capture predict double P, ir
    matrix ZR[`row', 1] = _rc
    restore
}
* Fits that cannot start or cannot end: no count in the fitted rows, and starts out of range.
generate byte cl = cond(y > 0, ., g)
generate double far = -800
matrix ZN = J(4, 3, .z)
local row 0
foreach o in ///
    "inflate(z) vce(cluster cl)" "inflate(z) offset(far) zip" "inflate(z) offset(far)" ///
    "inflate(z) offset(a) zip" {
    local ++row
    quietly replace a = cond(_n == 1, 0, 710)
    capture zinb y x, `o'
    matrix ZN[`row', 1] = _rc
    if inlist(_rc, 0, 430) matrix ZN[`row', 2] = (e(ic), e(converged))
}
capture program drop setb
program setb, eclass
    tempname b
    matrix `b' = e(b)
    matrix `b'[1, 1] = `1'
    matrix `b'[1, colsof(`b')] = `2'
    ereturn repost b = `b'
end
quietly zinb y, inflate(z)
matrix ZO = J(5, 1, .z)
local row 0
foreach at in "1 -13.81 3" "3.7 -6 40" "11.5 .4 100000" "16.1 -13.81 9800000" ///
    "23.02585093 -13.81 10000000000" {
    tokenize `at'
    local ++row
    quietly setb `1' `2'
    predict double P, pr(`3')
    matrix ZO[`row', 1] = P[2] * 1e6
    drop P
}
"#;

#[test]
fn wave2c_m24_zinb_limits_parity() {
    let matrices = ["ZV", "ZW", "ZX", "ZY", "ZR", "ZN", "ZO"];
    check("wave2c_m24_zinb_limits", LIMITS, &matrices, 1e-7, 1e-6);
}

/// `ZV` holds models whose factors name, mark or list their base levels, also where the sample has
/// no such level, `ZW` a base that depends on the weights, `ZE` commands with two mistakes and old
/// versions, `ZU` `predict` where a variable of the model has become a string, and `ZK` its labels
/// without rows.
const LEVELS: &str = r#"
generate byte h = 1 + (mod(_n, 7) < 3)
generate byte k = 1 + (mod(_n, 11) > 1) + (mod(_n, 11) > 4) + (mod(_n, 11) > 8)
quietly replace w = w - 1
capture program drop hold
program hold
    args row
    matrix ZV[`row', 1] = _rc
    if _rc exit
    matrix b = e(b)
    local names
    local all : colfullnames b
    local all : subinstr local all "/:" "/"
    local j 0
    foreach name of local all {
        local ++j
        if b[1, `j'] == 0 local name `name'=0
        local names `names' `name'
    }
    matrix ZV[`row', 2] = (e(ll), e(ll_0), e(df_m), e(k_autoCns), e(rank))
    mata: st_local("digest", strofreal(hash1(st_local("names"), 1e6), "%9.0f"))
    matrix ZV[`row', 7] = `digest'
end
matrix ZV = J(66, 7, .z)
local row 0
* The bases that `fvset` sets, the condition, and the terms of the two equations.
foreach c in ///
    "- | f == 1 | ib1.f#i.k 2b.k | z" "- | f == 1 | ib1.f#ib3.k 0.f#c.x 1.f#c.x | z" ///
    "2 k | f == 1 | ib1.f#i.k | z" "- | f != 0 | i.h#i.f i.k#0b.f | z" ///
    "- | f != 0 | i.k#0b.f i.h#i.f | z" "- | f != 0 | i.k#i.w#0b.f i.h#i.f | z" ///
    "- | 1 | 0bn.w#i.k | z" "- | f != 0 | x | i.h#i.f i.k#0b.f" "frequent k h | 1 | 1.k#i.h | z" ///
    "frequent k h | 1 | 3.k#i.h | z" "frequent f h k | k != 3 | 1.h#i.k | z" ///
    "3 k | 1 | ib0.w##4.k i.h | i.w#i.k i.h##i.k" "none k | 1 | ib0.w##4.k | i.w#i.k" ///
    "1 w | 1 | ib0.w#4.k | i.w#i.k" "none f | f == 1 | 1.h#i.k 0.w#i.f ib1.h#i.w | z" ///
    "last f | f > 0 | ib0.f#i.h 1.f 2.f | z" "2 f | f > 0 | ib0.f#i.h 1.f 2.f | z" ///
    "- | f > 0 | ib0.f#i.h 1.f 2.f | z" "none f | f > 0 | 1.f | ib1.f#i.h" ///
    "none f | 1 | 1bn.f | ib1.f#i.h" "- | 1 | 1bn.f | i.f#i.h" "none h | 1 | 2.h | i.h#i.f" ///
    "- | w == 1 | 0b.w#1.f 1.w#1.f | z" "- | w == 0 | 0.w#i.h 1b.w#i.h | z" ///
    "0 w | w == 0 | 0.w#c.x 1b.w#c.x | z" "- | f > 0 | 0b.f#i.h 1.f#i.h | z" ///
    "- | f == 1 | 0b.f#i.h 1.f#i.h 2.f#i.h | z" "- | 1 | i.w#ib(last).f 0.f 2.f | z" ///
    "- | 1 | ib(first).f#c.x 0.f 2.f | z" "- | 1 | ib(freq).k 1.k 4.k | z" ///
    "- | 1 | 1b.f 1b.w 1.f#1.w#i.h | z" "- | 1 | 1b.f 1.f#i.w#1.h | z" ///
    "- | 1 | 1b.f 1.f#c.x | z" "- | 1 | x | 1b.f 1.f#i.w#1.h" "- | 1 | 1bn.f#i.w 2.f#i.w | z" ///
    "2 f | 1 | 1bn.f#c.x | z" "- | f == 1 | 0.f 1.f i.f#c.x | z" ///
    "- | f == 1 | 0.f 1.f 2.f ib9.f#c.x | z" "- | 1 | 3b.k 3.k#ib2.f#1.h | z" ///
    "- | 1 | 3.k#ib2.f | z" "2 f | 1 | 0.f#i.h i.f#c.x | z" "2 f | f == 1 | ib(last).f 1.f | z" ///
    "- | 1 | 2.f 1b.f#c.x | z" "- | 1 | 1b.f#c.x 2.f | z" "- | f == 1 | ib1.f#c.x 1.f | z" ///
    "9 f | 1 | i.f#i.h | z" "9 f | 1 | i.f i.f#i.h | z" "9 f | 1 | i.h 1.f#c.x i.f#i.h | z" ///
    "- | 1 | 1bn.f | ib2.f#i.h" "- | 1 | ibn.f#i.w | ib2.f#i.w" "- | 1 | ibn.f#i.w | ib2.f#i.h" ///
    "- | 1 | ib2.f#i.w | ibn.f#i.w" "1 f | 1 | 1bn.f#c.x 2.f#c.x | z" ///
    "- | 1 | 0.f#1b.w 1.f#1.w | z" "- | 1 | 1.f#1.w 1b.f#1b.w | z" ///
    "- | 1 | 1b.f#1b.w 1.f#1.w | z" "- | f > 0 | 1bn.f#i.w 1.f#i.h | z" ///
    "- | f == 1 | ib(last).f#c.x i.w#1.f | z" "- | f == 1 | x | ib(first).f#i.w 1.f#c.x" ///
    "- | f == 1 | 1.f#i.h ib(freq).f | z" "1 f | f == 1 | 1.f#ib2.k ib(last).f#c.x | z" ///
    "2 f | f == 1 | ib(last).f#i.w 1.f#c.x | z" "1 f | f == 1 | 1.f#i.h ib0.f | z" ///
    "- | f == 1 | 1.f#ib2.k ib1.f#c.x | z" "- | 1 | 1b.f#ib2.k i.f#i.w | z" ///
    "- | f == 1 | x | 1.f#ib2.k ib1.f#i.w" {
    local ++row
    tokenize "`c'", parse("|")
    fvset base default f h k w
    if trim("`1'") != "-" fvset base `1'
    capture zinb y x `5' if `3', inflate(z `7') iterate(25)
    hold `row'
}
fvset base default f h k w
* The most frequent level depends on the weights.
fvset base frequent k
generate int heavy = cond(k == 4, 9, 1)
matrix ZW = J(2, 3, .z)
local row 0
foreach weight in "" "[fw=heavy]" {
    local ++row
    quietly zinb y x i.k `weight', inflate(z)
    matrix ZW[`row', 1] = (e(ll), _b[1.k], _b[4.k])
}
fvset base default k
matrix ZE = J(56, 1, .z)
local row 0
quietly tsset id
foreach c in ///
    "y ib1.f ib2.f, inflate(z)" "y ib1.f ib2.f nosuch, inflate(z)" ///
    "y nosuch ib1.f ib2.f, inflate(z)" "y ib1.f ib2.f if x > 100, inflate(z)" ///
    "y ib1.f ib2.f, inflate(nosuch)" "y x, inflate(ib1.f ib2.f nosuch)" ///
    "y ib(freq).f ib(last).f, inflate(z)" "y ib(first).f ib0.f, inflate(z)" ///
    "y ibn.f 1b.f, inflate(z)" "y 1b.f#c.x ib(last).f, inflate(z)" ///
    "y ib1.f, inflate(ib(first).f)" "y ib(last).f, inflate(ib2.f)" ///
    "y ib0.f, inflate(ib(first).f)" "y 1b.f#c.x, inflate(2b.f#c.x)" ///
    "y ib9.f, inflate(ib0.f)" "y L.x [fw=nosuch], inflate(z)" ///
    "y iL0.f [fw=nosuch], inflate(z)" "y ib1.f ib2.f [fw=nosuch], inflate(z)" ///
    "y ib1.f ib2.f if s, inflate(z)" "y ib1.f ib2.f in 1/900, inflate(z)" ///
    "y x if nosuch, inflate(ib1.f ib2.f)" "y L.x in 1/900, inflate(z)" ///
    "y iL0.f, inflate(z)" "y cS0.x, inflate(z)" "y x, inflate(cL0.x#i.f)" ///
    "y iL0.f nosuch, inflate(z)" "y i.f nosuch cL0.x, inflate(z)" "y 1L0.f, inflate(z)" ///
    "y ib1L0.f, inflate(z)" "y L0.x, inflate(z)" ///
    "y x, inflate(z) vce(cluster id) vce(cluster g)" ///
    "y x, inflate(z) vce(cluster g) vce(cluster g)" ///
    "y x, inflate(z) vce(cluster g) vce(cluster nosuch)" ///
    "y x, inflate(z) vce(cluster g) cluster(nosuch)" ///
    "y x, inflate(z) vce(cluster nosuch) nosuch" ///
    "y x, inflate(z) vce(cluster nosuch) exposure(nosuch)" ///
    "y x, inflate(nosuch) vce(cluster nosuch)" "y x, vce(cluster nosuch)" {
    local ++row
    capture zinb `c'
    matrix ZE[`row', 1] = _rc
}
foreach v in 10 11 {
    foreach c in ///
        "y x i.f, inflate(z)" "y x, inflate(z i.f)" "y x c.x, inflate(z)" ///
        "y x c.x#c.x, inflate(z)" "y x o.f, inflate(z)" "y nosuch i.f, inflate(z)" ///
        "y i.f nosuch, inflate(z)" "y x i.f if nosuch, inflate(z)" "y x if x < 2, inflate(z)" {
        local ++row
        capture version `v': zinb `c'
        matrix ZE[`row', 1] = _rc
    }
}
matrix ZU = J(36, 3, .z)
local row 0
quietly zinb y x w, inflate(z, offset(off))
foreach gone in x w z off {
    preserve
    drop `gone'
    generate str4 `gone' = "1"
    foreach o in "n" "n nooffset" "ir" "pr" "pr(1, 3)" "xb" "stdp" "xb equation(inflate)" "stdp equation(inflate)" {
        local ++row
        capture predict double P, `o'
        matrix ZU[`row', 1] = _rc
        if _rc continue
        quietly summarize P
        matrix ZU[`row', 2] = (r(N), r(mean))
        drop P
    }
    restore
}
matrix ZK = J(8, 3, .z)
local row 0
quietly drop if 1
foreach o in "five, 3" "1, five" "five, ." "five" "3" "1, 3" "2, ." "five, five" {
    local ++row
    capture predict double P, pr(`o')
    matrix ZK[`row', 1] = _rc
    if _rc continue
    local label : variable label P
    matrix ZK[`row', 2] = strlen("`label'")
    matrix ZK[`row', 3] = strpos("`label'", "five")
    drop P
}
"#;

#[test]
fn wave2c_m24_zinb_levels_parity() {
    let matrices = ["ZV", "ZW", "ZE", "ZU", "ZK"];
    check("wave2c_m24_zinb_levels", LEVELS, &matrices, 1e-7, 1e-6);
}

const POSTESTIMATION: &str = r#"
generate byte neg = mod(_n, 4) - 1
generate byte limit_a = cond(_n == 1, ., 2)
generate byte limit_b = cond(_n == 2, ., 0)
generate byte text_b = 1
tostring text_b, replace
generate byte infected = mod(_n, 3)
generate byte nan = 1
generate byte below = -2
matrix ZP = J(163, 8, .z)
local row 0
foreach c in "zinb y x i.f, inflate(z)" "zinb y x, inflate(z, offset(off)) exposure(expo) probit" "zinb big x, inflate(z)" {
    quietly replace x = x3 / 2
    quietly `c'
    foreach o in "" "n nooffset" "ir" "pr" "pr nooffset" "pr(0)" "pr(2)" "pr(1, 3)" "pr(2, .)" "pr(., 3)" "pr(3, 1)" "pr(1.5)" "pr(y)" "pr(w, y)" "xb" "xb nooffset" "stdp" "equation(inflate)" "stdp equation(#2)" "equation(#3)" "n ir" "residuals" "equation(/lnalpha)" "equation(/)" "equation(#4)" "equation(#1, nosuch)" "equation(#1, inflate)" "n equation(#1)" "p(0)" "pr()" "pr(0, .)" "pr(neg)" "pr(neg, 3)" "pr(1, s)" "pr(40, 45)" "pr(100000000)" "pr(1000000, .)" "pr(200, 3000000)" "pr(10, 1000000)" "pr(limit_a)" "pr(limi)" "pr(lim, 5)" "pr(limit_a, 5)" "pr(limit_b, 5)" "pr(limit_a, limit_b)" "pr(limit_b, limit_a)" "pr(limit_a, .)" "pr(limit_b, .)" "pr(1, limit_a)" "pr(1, limit_b)" "pr(1, .a)" "pr(limit_b, .z)" "pr(1, .A)" "pr(.a, 1)" "pr(1, text)" "pr(text)" "pr(ne, limit_a)" "pr(1, w*)" "pr(inf)" "pr(0, inf)" "pr(inf, .)" "pr(nan)" "pr(0, NAN)" "pr(1d0)" "pr(below, -1)" "pr(below, 0)" "pr() xb" "pr() n" "pr() pr" "pr() pr()" "nooffset nooffset" "equation(#1) equation(#2)" "pr() equation(#1)" "pr(200, 1000000 )" "pr(400000, 500000)" {
        if strpos("`c'", "big") & !strpos("`o'", "00") continue
        if strpos("`o'", "limit") & strpos("`c'", "probit") quietly replace x = . in 1/9
        local ++row
        capture drop P
        capture predict double P, `o'
        matrix ZP[`row', 1] = _rc
        if _rc continue
        quietly summarize P
        matrix ZP[`row', 2] = r(N)
        matrix ZP[`row', 3] = r(mean)
        matrix ZP[`row', 4] = r(sd)
        matrix ZP[`row', 5] = P[3]
        local label : variable label P
        matrix ZP[`row', 6] = strlen("`label'")
        matrix ZP[`row', 7] = strpos("`label'", "=")
        matrix ZP[`row', 8] = "`: type P'" == "double"
    }
}
capture drop P
predict P in 1/9
matrix ZP[`row' + 1, 1] = "`: type P'" == "float"
drop P
local ++row
foreach v in "P1 P2" "double P1 P2" "double" "P*" "P1-P3" "x*" {
    local ++row
    capture predict `v', n
    matrix ZP[`row', 1] = _rc
}
* The probabilities as functions of `alpha`, with their rounding and their limits.
program setb, eclass
    tempname b
    matrix `b' = e(b)
    matrix `b'[1, 1] = `1'
    matrix `b'[1, colsof(`b')] = `2'
    ereturn repost b = `b'
end
quietly zinb y, inflate(z)
matrix ZA = J(15, 8, .z)
local row 0
foreach at in "1 -13.8" "1 -13.9" "1 -25" "4.7 -12" "4.7 -20" "4.7 -30" "4 -36.5" "4 -39" "4 -39.2" "4 -750" "4 2" "4 23.1" "-800 -2" "40 -2" "709 5" {
    quietly setb `at'
    local ++row
    local column 0
    foreach o in "pr(0)" "pr(2)" "pr(0, 0)" "pr(1, 3)" "pr(30, .)" "pr(200, 300)" "pr(1, 101)" "pr(101, .)" {
        local ++column
        predict double P, `o'
        matrix ZA[`row', `column'] = P[2]
        drop P
    }
}
* The tails, near the mean and far from it, also where a sum over the outcomes is out of reach.
matrix ZQ = J(12, 3, .z)
local row 0
foreach at in "18 -28 65659969" "18 -28 65670000" "23.02585093 -30 10000000000" "28 -20 1446300000000" "2 23.025 1000000" "2 23.025 10000000" "2 -27.63 5" "13 -14 443000" "13 -27.4 441000" "9 4 100" "20 1 3" "-3 -1 25" {
    gettoken eta rest : at
    gettoken la k : rest
    local k = trim("`k'")
    quietly setb `eta' `la'
    local ++row
    local column 0
    foreach o in "pr(`k', .)" "pr(0, `k')" "pr(1, `k')" {
        local ++column
        predict double P, `o'
        matrix ZQ[`row', `column'] = P[2]
        drop P
    }
}
matrix ZT = J(14, 5, .z)
quietly zinb y x i.f, inflate(z)
estimates store full
local row 0
foreach t in "test x" "test [inflate]z" "testparm i.f" "test x z" "test _b[/lnalpha] = 0" "lincom x + 1.f, eform" "lincom [inflate]z" "nlcom exp(_b[/lnalpha])" {
    local ++row
    capture `t'
    matrix ZT[`row', 1] = _rc
    matrix ZT[`row', 2] = r(chi2)
    matrix ZT[`row', 3] = r(p)
    matrix ZT[`row', 4] = r(estimate)
    matrix ZT[`row', 5] = r(se)
}
estat ic
matrix I = r(S)
matrix ZT[9, 1] = I[1, 2..6]
quietly zinb y x, inflate(z)
lrtest full .
matrix ZT[10, 2] = r(chi2)
capture margins, dydx(x)
quietly zinb, irr level(90)
matrix RT = r(table)
quietly bysort f: zinb y x, inflate(z)
matrix ZT[11, 2] = e(N)
matrix ZT[11, 3] = e(ll)
"#;

#[test]
fn wave2c_m24_zinb_postestimation_parity() {
    let matrices = ["ZP", "ZA", "ZQ", "ZT", "RT"];
    check(
        "wave2c_m24_zinb_postestimation",
        POSTESTIMATION,
        &matrices,
        1e-7,
        1e-6,
    );
}

const RETURN_CODES: &str = r#"
generate byte one = 1
matrix ZR = J(225, 1, .z)
local row 0
generate double neg = cond(_n == 5, -1, y)
generate byte zero = 0
quietly keep in 1/90
quietly tsset id
foreach c in "neg x, inflate(z)" "zero x, inflate(z)" "y x, inflate(z, exposure(expo))" "y x, inflate(z) exposure(expo) offset(off)" "y x, inflate(_cons, noconstant)" "y x" "y x, inflate()" "y x, inflate(L.z)" "y L.x, inflate(z)" "y x, inflate(nosuch)" "y nosuch, inflate(z)" "y x if id > 999, inflate(z)" "y x [aw=w], inflate(z)" "y x [fw=pw], inflate(z)" "y x [pw=pw], inflate(z) vce(oim)" "y x, inflate(z) inflate(x)" "nosuch x, inflate(z)" "y x, inflate(z), irr" "y x, irr inflate(z)" "y, inflate(z) noconstant" "if x > 0" "y x, inflate(,)" "y x, inflate(, noconstant)" "y x, inflate(z _cons _cons)" "y x, inflate(z, noc)" "y x, inflate(z, con)" "y x, inflate(z, offset())" "y x, inflate(z, offset(off pw))" "y x, inflate(z, offset(L.off))" "y x, inflate(z, constant noconstant)" "y x, inflate(z, nocons nocons)" "y x, inflate(, noconstant constant)" "y ib1.f, inflate(z i.f)" "y i.f, inflate(ib2.f#c.z)" "y ibn.f, inflate(i.f)" "y ib1.f, inflate(ib1.f)" "y 1.f, inflate(ib2.f)" "y ib1.f if f == 1, inflate(z)" "y x in 3/3, inflate(_cons)" "y in 3/3, inflate(z)" "y x in 3/3 [fw=w], inflate(z)" "y none in 3/3, inflate(_cons)" "y x in 3/3 [iw=w], inflate(z) iterate(1)" "y in 3/3, inflate(_cons) iterate(1)" "y x, inflate(z) iterate(-1)" "y x, inflate(z) iterate(-2)" "y in 3/3 [fw=one], inflate(_cons) iterate(1)" "y x in 3/3 [iw=one], inflate(z) iterate(1)" "y in 3/3 [pw=w], inflate(_cons) iterate(1)" {
    local ++row
    capture zinb `c'
    matrix ZR[`row', 1] = _rc
}
foreach o in "vuong" "vce(hc2)" "robust cluster(g)" "noheader" "nodisplay" "nolrtest" "score(a)" "logit" "eform" "or" "prob" "dispersion(mean)" "level(5)" "no" "nol" "nolo" "di" "dif" "ir" "zi" "probi" "vuo" "exp(expo)" "ex(expo)" "off(off)" "of(off)" "noc" "nocon" "r" "cl(g)" "tol(1e-6)" "to(1e-6)" "ltol(1e-7)" "nrtol(1e-5)" "nonrtol" "hes" "hess" "gr" "grad" "tr" "coef" "coefl" "nocn" "nocnsr" "noempty" "noomit" "base" "vsquish" "cformat(%9.2f)" "post" "nosuch" "cluster(f g)" "exposure(expo w)" "offset(off pw)" "offset(o*)" "cluster(f-g)" "exposure(expo)" "exposure()" "cluster(L.g)" "offset(3)" "offset(off + 1)" "vce(cluster g*)" "vce(cluster nosuch)" "nolog(1)" "coeflegend()" "technique(NR 5)" "technique(newton)" "technique" "nrtol(-1)" "ZIP" "gtol(1)" "gto(1)" "gtol(-1)" "qtol(1)" "qtol(1) nonrtol" "shownr" "shown" "dots" "dot" "constant" "constant noconstant" "log nolog" "nolog nolog" "trace trace" "irr irr" "level(90) level(80)" "tol(1) tol(1)" "nrtol(1) nonrtol" "technique(nr 5 10)" "technique(nr 1.5)" "technique(5 nr)" "technique(nr -1)" "technique(nr nr 3)" "technique(nr x)" "vce(cluster g-g)" "vce(cluster g, x)" "vce(cluster g f)" "tol(-2)" "tol(.)" "nrtol(.a)" "tol(1e400)" "tol(inf)" "nrtol(-1) nonrtol" "nonrtol qtol(-1)" "robust robust" "vce(robust) vce(robust)" "vce(robust) vce(r)" "robust vce(oim)" "cluster(g) vce(cluster g)" "cluster(g) vce(oim)" "cluster(g) vce(robust)" "cluster(g) vce(cluster f)" "empty" "emp" "fvlab" "nofvlab" "cnsr" "cnsreport nocnsreport" "omit" "noallbase" "allbase nobase" "allbase base" "novsquish" "vsquish novsquish" "omit noomit" "noomit noomit" "coefl selegend" "nopv" "pvalues" "noci" "noci nopv" "nodiff" "nodiff nodiff" "norobust" "tol(-1e400)" "tol(1e308)" "tol(1d-4)" {
    local ++row
    capture zinb y x, inflate(z) iterate(0) `o'
    matrix ZR[`row', 1] = _rc
}
quietly zinb y x, inflate(z)
foreach o in "irr" "noci" "cformat(%9.3f)" "probit" "zip" "nolog" "vce(robust)" "cluster(g)" "noconstant" "exposure(expo)" "iterate(5)" "difficult" "inflate(z)" "nosuch" "irr irr" "noci noci" "level(90) level(80)" "emptycells" "novsquish" "coefl nocoefl" "nodiff" {
    local ++row
    capture zinb, `o'
    matrix ZR[`row', 1] = _rc
}
quietly regress y x
foreach o in "" "probit" {
    local ++row
    capture zinb, `o'
    matrix ZR[`row', 1] = _rc
}
* No likelihood at the start: the earlier results stay.
generate double far = .
foreach shift in -709 -710 709 710 8 9 {
    quietly replace far = `shift'
    local link = cond(abs(`shift') < 10, "probit", "")
    local ++row
    capture zinb y x, inflate(z, offset(far)) iterate(0) `link'
    matrix ZR[`row', 1] = _rc + ("`e(cmd)'" == "regress") / 2
    quietly regress y x
}
* The limits of the count index in a row with a zero (0) or a positive outcome (1).
summarize y, meanonly
local start = ln(r(mean))
foreach c in "0 354.5 iterate(0)" "0 354.6 iterate(0)" "1 708.9 iterate(0)" "1 709.1 iterate(0)" "1 -36.7 iterate(0)" "1 -36.8 iterate(0)" "0 -900 iterate(0)" "0 354.5" {
    tokenize `c'
    generate long first = sum((y > 0) == `1')
    quietly replace far = cond(first == 1 & (y > 0) == `1', ((`2' - `start') * 90) / 89, 0)
    drop first
    local ++row
    capture zinb y x, inflate(z) offset(far) `3'
    matrix ZR[`row', 1] = _rc
}
foreach name in inflate lnalpha {
    rename y `name'
    local ++row
    capture zinb `name' x, inflate(z)
    matrix ZR[`row', 1] = _rc
    rename `name' y
}
* Time-series operators are refused in factor terms too, and leave no variables behind.
matrix TR = J(34, 2, .z)
local row 0
foreach c in ///
    "y iL.f, inflate(z)" "y x, inflate(z iL.f)" "y i.w#cL.x, inflate(z)" ///
    "y x, inflate(c.x#c.L.x)" "y (L.x z), inflate(z)" "y x, inflate((L.x z))" ///
    "y ib1.L.f, inflate(z)" "y i.(L.f w), inflate(z)" "y oL.x, inflate(z)" ///
    "y iL.f*, inflate(z)" "iL.y x, inflate(z)" "y iL.nosuch, inflate(z)" ///
    "y nosuch iL.f, inflate(z)" "y nosuch L.x, inflate(z)" "y iL.f nosuch, inflate(z)" ///
    "y iD.f, inflate(z)" "y iL.f, inflate(z) nosuch" "y iL.f" "y s iL.f, inflate(z)" ///
    "y x if L.x < ., inflate(z)" "y cL0.(x z), inflate(z)" "y iL0.(f g), inflate(z)" ///
    "y x, inflate(cL0.x*)" "y nosuch#L.x, inflate(z)" "y (nosuch L.x), inflate(z)" ///
    "y i.s L.x, inflate(z)" "y ib0.f ib1.f L.x, inflate(z)" "y L.x ib0.f ib1.f, inflate(z)" ///
    "y x* cS0.(x nosuch), inflate(z)" "y ib0.f ib1.f#L.x, inflate(z)" {
    local ++row
    capture zinb `c'
    matrix TR[`row', 1] = _rc
    quietly describe
    matrix TR[`row', 2] = r(k)
}
tsset, clear
foreach c in "y iL.f, inflate(z)" "y x, inflate(cL.x)" "y L.x, inflate(z)" "y x if 0, inflate(iL.f)" {
    local ++row
    capture zinb `c'
    matrix TR[`row', 1] = _rc
}
generate double cont = y + rnormal()
matrix QR = J(24, 3, .z)
local row 0
foreach q in 1e-30 1e-17 5.1e-17 1.23456789e-16 1.23456789012345e-15 1.234567890123456789e-10 .0012345678901234567 .12345678901234567 {
    foreach c in "version 12: qreg cont x" "bsqreg cont x" "qreg cont x" {
        local ++row
        capture `c', quantile(`q')
        matrix QR[`row', 1] = _rc
        if _rc continue
        matrix QR[`row', 2] = ln(e(q))
        matrix QR[`row', 3] = _b[x]
    }
}
matrix BR = J(4, 4, .z)
local row 0
foreach v in "y" "y x" {
    foreach rows in "in 1/1" "in 1/2" {
        local ++row
        local column 0
        foreach o in "" "wlsiter(0)" "wlsiter(-1)" "quantile(0) wlsiter(0)" {
            local ++column
            capture bsqreg `v' `rows', `o'
            matrix BR[`row', `column'] = _rc
        }
    }
}
"#;

// Good test, 2026-12-24: a rework of zinb's time-series operator check returned 198 instead of
// Stata's 101 for inflate(c.x#c.L.x).
#[test]
fn wave2c_m24_return_codes_parity() {
    let matrices = ["ZR", "TR", "QR", "BR"];
    check(
        "wave2c_m24_return_codes",
        RETURN_CODES,
        &matrices,
        1e-12,
        1e-12,
    );
}
