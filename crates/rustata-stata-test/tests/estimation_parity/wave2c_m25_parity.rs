//! Clean-room synthetic differential parity tests: `cloglog` and
//! `zip`.
//!
//! - Estimates, variances and `e()` by offset, weight, variance estimator and option, single steps
//!   of the optimizer, and samples with perfect predictors.
//! - `predict`, `test`, `lincom`, `estat ic`, `lrtest`, `by` and `r(table)`.
//! - Return codes of options and models, with the forms that Rustata refuses on purpose left out.

use std::sync::Mutex;

use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn check(case_id: &str, script: &str, matrices: &[&str], abs_tol: f64, rel_tol: f64) {
    let case = DiffCase::new(case_id, format!("{DATA}{script}"))
        .require_matrices(matrices.iter().copied())
        .tolerances(abs_tol, rel_tol);
    let _guard = live_engine_lock(&ENGINE_LOCK);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m25 parity failed for {}: {e:?}", case.case_id));
}

/// `yes` is binary, `y` a count with extra zeros, and `sure` a perfect predictor of `sep`.
/// `fitit MATRIX ROW COMMAND` stores the results of a fit, `guess MATRIX ROW OPTIONS` a prediction,
/// `code MATRIX ROW COMMAND` the return code and, where there is room, the results of a test.
const DATA: &str = r#"
clear all
set more off
set obs 240
set seed 2025
generate long id = _n
generate double x = rnormal()
generate double x3 = 2 * x
generate double z = rnormal()
generate double u = runiform()
generate byte f = mod(_n, 3)
generate byte g = mod(_n, 24)
generate byte gap = g if id > 9
generate byte two = mod(_n, 2)
generate byte w = 1 + mod(_n, 2)
generate byte w0 = mod(_n, 3)
generate double pw = .5 + mod(_n, 3)
generate double off = runiform() / 2
generate double expo = mod(_n, 5)
generate byte none = 0
generate str2 s = "a"
generate byte yes = u < 1 - exp(-exp(-.4 + .6 * x + .3 * (f == 1)))
generate byte sure = id < 9
generate byte sep = yes | sure
generate byte part = cond(id == 7, ., yes)
generate byte hidden = g if sure
generate byte did = f == 1 & two
generate double xz = x * z
generate byte bare = 0 if id > 9
generate long y = cond(mod(_n, 7) < 3, 0, round(exp(.4 + .3 * x) * (.3 + 1.4 * u)))
tsset id
program code
    gettoken into 0 : 0
    gettoken row 0 : 0
    capture `0'
    matrix `into'[`row', 1] = _rc
    if colsof(`into') == 5 matrix `into'[`row', 2] = (r(chi2), r(p), r(estimate), r(se))
end
program fitit
    gettoken into 0 : 0
    gettoken row 0 : 0
    capture `0'
    matrix `into'[`row', 1] = _rc
    if !inlist(_rc, 0, 430) exit
    local j 1
    foreach e in N N_f N_s N_zero k k_eq k_eq_model rank df_m ic converged consonly noconstant k_autoCns N_clust ll ll_0 chi2 p {
        local ++j
        capture matrix `into'[`row', `j'] = e(`e')
    }
    matrix `into'[`row', 21] = 2 * ("`e(chi2type)'" == "LR") + ("`e(vcetype)'" == "Robust")
    quietly count if e(sample)
    matrix `into'[`row', 22] = r(N)
    matrix b = e(b)
    matrix V = e(V)
    forvalues i = 1/`=min(5, colsof(b))' {
        matrix `into'[`row', 22 + `i'] = b[1, `i']
        matrix `into'[`row', 27 + `i'] = V[`i', `i']
    }
    matrix `into'[`row', 33] = V[1, colsof(b)]
end
program guess
    gettoken into 0 : 0
    gettoken row 0 : 0
    capture drop P
    capture predict double P, `0'
    matrix `into'[`row', 1] = _rc
    if _rc exit
    quietly summarize P
    matrix `into'[`row', 2] = r(N)
    matrix `into'[`row', 3] = r(mean)
    matrix `into'[`row', 4] = r(sd)
    matrix `into'[`row', 5] = P[3]
    local label : variable label P
    matrix `into'[`row', 6] = strlen("`label'")
end
"#;

const CLOGLOG: &str = r#"
matrix CE = J(60, 33, .z)
local row 0
foreach c in "yes x" "yes x i.f x3" "yes" "yes, offset(off)" "yes, vce(robust)" "yes x, offset(off)" "yes x, noconstant" "yes x, offset(off) noconstant" "yes x, vce(cluster g)" "yes x i.g, vce(cluster g)" "yes x, vce(opg)" "yes x [fw=w]" "yes x [fw=w0], vce(robust)" "yes x [pw=pw]" "yes x [pw=w0]" "yes x [iw=pw]" "yes x [iw=w0]" "yes x [fw=w], cluster(g)" "yes x [pw=pw], cluster(two)" "yes c.x##c.x i.f#i.two" "yes ibn.f, noconstant" "yes i.f##c.z if x < 1 in 5/200" "yes x, eform nolog level(90)" "yes x x, difficult" "f x" "part x" "x3 z if x3 > 0" "sep x sure" "sep x sure, asis iterate(8)" "sep x sure [fw=w]" "sep sure" "sep i.sure" "sep x sure [pw=pw], offset(off)" "yes none" "yes x, iterate(0)" "yes x, iterate(3)" "yes x, offset(off) iterate(1)" "yes x [pw=pw], iterate(1)" "yes, offset(off) iterate(1)" "yes x, tolerance(1e-2) ltolerance(1e-1) nonrtolerance" "yes x, nrtolerance(1e-13)" "yes bare" "sep x sure [iw=pw]" "yes x, offset(off) cluster(gap)" "yes x, cluster(gap)" "sep sure, asis noconstant" "yes none, noconstant" "sep sure, noconstant vce(robust)" "yes none, noconstant offset(off)" "yes L.x i.f" "yes 1.f x if f != 2" "yes i.f##i.two two f" "yes c.x##i.f f" "yes 1.f#1.two did" "yes c.x#c.z xz" "yes 1.two#c.z c.two#c.z" "yes 1.two#c.x#c.z 1.two#c.xz" "yes i.f##i.two did, iterate(0)" "sep x sure, vce(cluster hidden)" {
    fitit CE `++row' cloglog `c'
}
quietly cloglog yes x i.f [pw=pw], iterate(2)
matrix CG = e(gradient)
matrix CB = e(V_modelbased)
matrix CI = e(ilog)
quietly bysort f: cloglog yes x
matrix CE[60, 2] = e(N)
matrix CE[60, 17] = e(ll)
sort id
matrix CP = J(54, 6, .z)
local row 0
foreach c in "yes x i.f" "yes x, offset(off) vce(cluster g)" "sep x sure [pw=pw], noconstant" {
    quietly cloglog `c'
    foreach o in "" "pr" "p" "xb" "stdp" "score" "scores" "xb nooffset" "nooffset" "stdp nooff" "score nooffset" "equation(#1)" "equation(yes)" "equation(#2)" "pr xb" "residuals" "pr equation(#1)" "n" {
        guess CP `++row' `o'
    }
}
matrix CT = J(9, 5, .z)
quietly cloglog yes x i.f
estimates store full
local row 0
foreach t in "test x" "test [yes]x" "testparm i.f" "test x = 1.f" "lincom x + 1.f, eform" "nlcom exp(_b[x])" {
    code CT `++row' `t'
}
estat ic
matrix I = r(S)
matrix CT[7, 1] = I[1, 2..6]
quietly cloglog yes x
lrtest full .
matrix CT[8, 1] = r(chi2)
matrix CT[9, 1] = (strlen("`e(title)'"), strlen("`e(predict)'"), strlen("`e(user)'"), strlen("`e(opt)' `e(ml_method)' `e(technique)' `e(which)'"), strlen("`e(cmdline)'"))
quietly cloglog, eform level(90)
matrix CR = r(table)
matrix CC = J(94, 1, .z)
local row 0
generate byte minus = -yes
foreach c in "yes x" "yes x if 0" "none x" "none x, asis" "g x if g, asis noconstant" "s x" "yes s" "yes nosuch" "nosuch x" "" "yes x in 1" "yes, noconstant" "yes [aw=w]" "yes x [fw=pw]" "yes x [pw=pw], vce(oim)" "yes x [iw=w], vce(robust)" "minus x" "yes x, offset(s)" "yes x, offset(off x)" "yes x, offset()" "yes x, offset(3)" "yes x, cluster(s)" "yes x, cluster(nosuch)" "yes x, cluster(f g)" "yes x, vce(robust) cluster(g)" "yes x, vce(hc3)" "yes x, vce()" "i.yes x" "yes i.minus" "yes i.pw" "yes x if s" "yes x if nosuch" "if x > 0" "yes x, exposure(expo)" "yes x, irr" "yes x, or" {
    code CC `++row' cloglog `c'
}
foreach o in "ef" "efo" "e" "asi" "as" "off(off)" "of(off)" "nocons" "noc" "no" "r" "ro" "cl(g)" "clu(g)" "level(5)" "l(90)" "nolo" "nol" "dif" "di" "tr" "gr" "hess" "showstep" "shownrtol" "tol(1e-6)" "ltol(1e-7)" "nrtol(1e-5)" "nonrtol" "iterate(-1)" "iterate(x)" "coefl" "noheader" "nohead" "vsquish" "cformat(%9.2f)" "noomitted" "noemptycells" "base" "allbase" "technique(nr)" "technique(nosuch)" "nosuch" "link(logit)" {
    code CC `++row' cloglog yes x, iterate(0) `o'
}
quietly cloglog yes x
foreach o in "eform" "noci" "nolog" "vce(robust)" "asis" "offset(off)" "noconstant" "iterate(5)" "nosuch" "level(200)" "coefl" "irr" {
    code CC `++row' cloglog, `o'
}
quietly regress yes x
foreach o in "" "eform" {
    code CC `++row' cloglog, `o'
}
"#;

#[test]
fn wave2c_m25_cloglog_parity() {
    let matrices = ["CE", "CG", "CB", "CI", "CP", "CT", "CR", "CC"];
    check("wave2c_m25_cloglog", CLOGLOG, &matrices, 1e-7, 1e-6);
}

const ZIP: &str = r#"
matrix ZE = J(53, 33, .z)
local row 0
foreach c in "y x, inflate(z)" "y x i.f x3, inflate(z i.f) irr" "y x, inflate(z) probit" "y x, inflate(z, offset(off)) exposure(expo)" "y x [fw=w] if x < 1 | z > 0, inflate(z) exposure(expo)" "y x if id < 200, inflate(z, noconstant) offset(off)" "y x, inflate(_cons)" "y, inflate(z)" "y, inflate(_cons)" "y x, inflate(z) noconstant" "y x, inflate(z x) vce(robust)" "y x, inflate(z) vce(cluster g)" "y, inflate(z) vce(cluster g)" "y x, inflate(z) vce(opg)" "y x [fw=w0], inflate(z)" "y x [pw=pw], inflate(z)" "y x [iw=pw], inflate(z)" "y x [fw=w], inflate(z) cluster(g)" "y c.x##c.x, inflate(c.z#i.f)" "y x, inflate(z) difficult nolog level(90)" "y x, inflate(none, noconstant)" "y x, inflate(, offset(off))" "y x, inflate(z, noconstant offset(off)) probit" "y ibn.f, inflate(z) noconstant" "y none, inflate(z)" "y x, inflate(z) iterate(0)" "y x, inflate(z) iterate(3)" "y x, inflate(z) probit iterate(0)" "y x, inflate(z) exposure(expo) iterate(0)" "y x, inflate(z) offset(off) iterate(0)" "y, inflate(z) exposure(expo) iterate(0)" "y x, inflate(z) noconstant iterate(0)" "y x, inflate(z) tolerance(1e-2) ltolerance(1e-1) nonrtolerance" "y x, inflate(z) nrtolerance(1e-11)" "y x i.g, inflate(two)" "y x, inflate(sure)" "y x, inflate(z) difficult iterate(1)" "y 1b.f x, inflate(z)" "y x, inflate(1b.f z)" "y ib2.f x if f == 2, inflate(z)" "y 1b.f 2.f, inflate(z)" "y x, inflate(2.f ib2.f)" "y none, inflate(z) noconstant" "y none, inflate(none, noconstant) noconstant" "y L.x, inflate(L.z)" "y i.f##i.two two f, inflate(z)" "y x, inflate(c.z##i.two two)" "y 1.two#c.x#c.z 1.two#c.xz, inflate(z)" "y 1.f#1.two#c.z 1.did#c.z, inflate(z)" "y x, inflate(1.f#1.two did)" "y x, inflate(c.x#c.z xz)" "y x, inflate(1.two#c.z c.two#c.z)" {
    fitit ZE `++row' zip `c'
}
quietly zip y x i.f [pw=pw], inflate(z) iterate(2)
matrix ZG = e(gradient)
matrix ZB = e(V_modelbased)
matrix ZI = e(ilog)
quietly bysort f: zip y x, inflate(z)
matrix ZE[53, 2] = e(N)
matrix ZE[53, 17] = e(ll)
sort id
generate byte lo = mod(_n, 3)
generate byte hi = lo + mod(_n, 4) - 1
generate double minus = mod(_n, 5) - 2.5 * (gap == 1)
matrix ZP = J(96, 6, .z)
local row 0
foreach c in "y x i.f, inflate(z)" "y x, inflate(z, offset(off)) exposure(expo) probit" "y x [pw=pw], inflate(_cons) offset(off) noconstant" {
    quietly zip `c'
    foreach o in "" "n" "ir" "pr" "xb" "stdp" "pr(0)" "pr(1)" "pr(0, 2)" "pr(0, .)" "pr(lo)" "pr(lo, hi)" "pr(hi, .)" "pr(1.5)" "pr(-1)" "pr(3, 1)" "pr(40)" "pr nooffset" "xb nooffset" "pr(1) nooffset" "stdp nooffset" "equation(#2)" "equation(inflate) stdp" "equation(#3)" "equation(/lnalpha)" "n xb" "n equation(#1)" "residuals" "pr()" "p" "pr(minus)" "pr(-1, 2)" {
        guess ZP `++row' `o'
    }
}
matrix ZT = J(10, 5, .z)
quietly zip y x i.f, inflate(z)
estimates store full
local row 0
foreach t in "test x" "test [inflate]z" "testparm i.f" "test x z" "lincom x + 1.f, irr" "lincom [inflate]z" "nlcom exp(_b[x])" {
    code ZT `++row' `t'
}
estat ic
matrix I = r(S)
matrix ZT[8, 1] = I[1, 2..6]
quietly zip y x, inflate(z)
lrtest full .
matrix ZT[9, 1] = r(chi2)
matrix ZT[10, 1] = (strlen("`e(title)'"), strlen("`e(predict)'"), strlen("`e(inflate)'"), strlen("`e(opt)' `e(ml_method)' `e(technique)' `e(which)'"), strlen("`e(cmdline)'"))
quietly zip, irr level(90)
matrix ZR = r(table)
matrix ZC = J(90, 1, .z)
local row 0
generate double neg = cond(id == 5, -1, y)
generate double cont = y + u
foreach c in "neg x, inflate(z)" "none x, inflate(z)" "cont x, inflate(z)" "y x" "y x, inflate()" "y x, inflate(_cons, noconstant)" "y, inflate(z) noconstant" "y x, inflate(z, exposure(expo))" "y x, inflate(z) exposure(expo) offset(off)" "y x, inflate(z) exposure(x)" "y x, inflate(L.z)" "y L.x, inflate(z)" "y iL.f, inflate(z)" "y x, inflate(nosuch)" "y nosuch, inflate(z)" "nosuch x, inflate(z)" "y x if 0, inflate(z)" "y x in 1, inflate(z)" "y x [aw=w], inflate(z)" "y x [fw=pw], inflate(z)" "y x [pw=pw], inflate(z) vce(oim)" "y x, inflate(z) inflate(x)" "y x, inflate(z), irr" "y x, irr inflate(z)" "if x > 0" "y x, inflate(,)" "y x, inflate(, noconstant)" "y x, inflate(z, noc)" "y x, inflate(z, offset())" "y x, inflate(z) vuong" "y x, inflate(z) zip" "y x, inflate(z) nolrtest" "y x, inf(z)" "y x, infl(z)" "y x, inflate(z) cluster(s)" "y x, inflate(z) cluster(f g)" "y 1b.f, inflate(i.f)" "y ib2.f, inflate(ib1.f)" {
    code ZC `++row' zip `c'
}
foreach o in "probi" "prob" "ir" "ex(expo)" "e(expo)" "off(off)" "of(off)" "nocons" "noc" "r" "cl(g)" "vce(hc2)" "robust cluster(g)" "level(5)" "nolo" "nol" "dif" "di" "tol(1e-6)" "ltol(1e-7)" "nrtol(1e-5)" "nonrtol" "iterate(-1)" "coefl" "noheader" "vsquish" "cformat(%9.2f)" "base" "eform" "or" "dispersion(mean)" "technique(nr)" "technique(nosuch)" "nosuch" "exposure(expo w)" "offset(o*)" {
    code ZC `++row' zip y x, inflate(z) iterate(0) `o'
}
quietly zip y x, inflate(z)
foreach o in "irr" "noci" "probit" "nolog" "vce(robust)" "exposure(expo)" "iterate(5)" "inflate(z)" "nosuch" "irr irr" "level(90)" "eform" "coefl" {
    code ZC `++row' zip, `o'
}
quietly regress y x
foreach o in "" "irr" "probit" {
    code ZC `++row' zip, `o'
}
"#;

#[test]
fn wave2c_m25_zip_parity() {
    let matrices = ["ZE", "ZG", "ZB", "ZI", "ZP", "ZT", "ZR", "ZC"];
    check("wave2c_m25_zip", ZIP, &matrices, 1e-7, 1e-6);
}
