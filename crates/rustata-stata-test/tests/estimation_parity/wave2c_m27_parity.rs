//! Clean-room synthetic parity tests for `arima`: estimates, variances, `e()`, single
//! steps of the optimizer, starting values that have to shrink, gaps and panels, `predict`, tests,
//! replay, and return codes but for the forms that Rustata refuses on purpose.

use std::sync::Mutex;

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn check(case_id: &str, script: &str, matrices: &str) {
    let case = DiffCase::new(case_id, format!("{DATA}{script}"))
        .require_matrices(matrices.split(' '))
        .tolerances(1e-7, 1e-6);
    let _guard = live_engine_lock(&ENGINE_LOCK);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m27 parity failed for {}: {e:?}", case.case_id));
}

/// `y` has AR(1) disturbances around `x`, `m` MA(1) ones, `w` is close to a random walk, `s` has a
/// season of 4, and `ym` and `xm` have missing values. `fitit MATRIX ROW COMMAND` stores the results
/// of a fit, `code MATRIX ROW COMMAND` the return code, and `digest MATRIX ROW COLUMN TEXT` a checksum.
const DATA: &str = r#"
clear all
set seed 2027
set obs 90
generate int t = 100 + _n
tsset t
generate double x = rnormal()
generate double z = rnormal()
generate double xz = x + z
generate double e = rnormal()
generate double u = e
replace u = .6 * u[_n-1] + e in 2/l
generate double y = 1 + .5 * x + u
generate double big = 50000 * y
generate double m = 2 - .3 * z + e
replace m = m + .7 * e[_n-1] in 2/l
generate double w = e
replace w = 1.01 * w[_n-1] + e in 2/l
generate double s = e
replace s = .5 * s[_n-4] + e in 5/l
generate double ym = y
replace ym = . if inlist(_n, 1, 9, 30, 31, 32, 90)
generate double xm = x
replace xm = . in 50
generate byte g = mod(_n, 3)
generate byte one = 1
quietly tabulate g, generate(g)
generate str1 letter = "a"
program digest
    args into row column text
    mata: st_numscalar("digest", sum(ascii(st_local("text")) :* (1..strlen(st_local("text")))))
    matrix `into'[`row', `column'] = digest
end
program fitit
    gettoken into 0 : 0
    gettoken row 0 : 0
    capture arima `0'
    matrix `into'[`row', 1] = _rc
    if !inlist(_rc, 0, 430) exit
    local j 1
    foreach e in N rank ic converged rc ll chi2 p sigma {
        local ++j
        matrix `into'[`row', `j'] = e(`e')
    }
    quietly count if e(sample)
    digest `into' `row' 28 "`r(N)'|`e(k)'|`e(k1)'|`e(k_eq)'|`e(k_dv)'|`e(k_eq_model)'|`e(df_m)'|`e(tmin)'|`e(tmax)'|`e(N_gaps)'|`e(ar_max)'|`e(ma_max)'"
    matrix b = e(b)
    matrix V = e(V)
    local last = colsof(b)
    forvalues i = 1/`last' {
        matrix `into'[`row', 10 + `i'] = b[1, `i']
        matrix `into'[`row', 16 + `i'] = V[`i', `i']
    }
    matrix `into'[`row', 23] = V[1, `last']
    local names : colfullnames b
    digest `into' `row' 24 "`names'"
    digest `into' `row' 25 "`e(depvar)'|`e(covariates)'|`e(eqnames)'|`e(tmins)'|`e(tmaxs)'"
    digest `into' `row' 26 "`e(ar)'|`e(ma)'|`e(mar1)'|`e(mar2)'|`e(mma1)'|`e(mma2)'|`e(seasons)'"
    digest `into' `row' 27 "`e(vce)'|`e(vcetype)'|`e(crittype)'|`e(tech)'|`e(technique)'|`e(tech_steps)'"
end
program code
    gettoken into 0 : 0
    gettoken row 0 : 0
    capture `0'
    matrix `into'[`row', 1] = _rc
end
"#;

const FITS: &str = r#"
matrix AF = J(68, 28, .z)
local row 0
foreach c in "y x, ar(1)" "m z x, ar(1) ma(1)" "m z, ma(1)" "m z, arima(0,0,1) vce(oim)" "big x, ar(1/2)" "y x, ar(1) vce(robust)" "y x, ar(1) robust technique(nr)" "y x, arima(1,1,1)" "y, arima(0,2,1)" "y, arima(0,1,0)" "y" "y x, noconstant" "y x, noconstant ar(1 3) ma(2)" "s, sarima(1,0,0,4)" "s x, sarima(0,1,1,4)" "s, mar(1, 4) mma(1, 12)" "s, ar(1) mar(1, 4)" "s, ma(1) mma(1 2, 4)" "s x, arima(1,1,0) sarima(1,1,0,4)" "s, mar(1, 4) mar(1, 6) mma(1, 5)" "D.y D.x, ar(1)" "D.y L(1/2).x, arima(1,1,0)" "S4.s, arima(1,1,0)" "L.y x, arima(1,1,0)" "ym xm, ar(1)" "ym xm, arima(1,1,0)" "y x if g != 1, ma(1)" "y x if g != 1" "y x if g == 1 | t > 150, mar(1, 4)" "y x in 20/80, ar(1)" "y x xz z, ar(1)" "y xz x z x one, ar(1)" "y x z xz, ar(1)" "y g1 g2 g3, ar(1)" "ym x if mod(t, 10), ma(1)" "y x if mod(t, 20), ar(1) ma(1)" "y in 1/6, ar(1) ma(1)" "y y x, ar(1)" "w, ar(1)" "w, ar(1/2) iterate(0)" "w x, ar(1) ma(1)" "w, ma(1/2) iterate(0)" "y x, ar(1) iterate(0)" "y x, ar(1) iterate(1)" "y x, ar(1) ma(1) iterate(3)" "y x, ar(1) ma(1) iterate(7)" "y x, ar(1) technique(bfgs)" "y x, ar(1) technique(bhhh)" "y x, ar(1) technique(dfp) iterate(-1)" "y x, ar(1) technique(bhhh 3 nr 5)" "y x, ar(1) tolerance(1e-2) ltolerance(1e-2)" "y x, ar(1) nrtolerance(1e-9)" "y x, ar(1) gtolerance(1e-9)" "y x, ar(1) gtolerance(999)" "m z, ma(1) technique(bhhh) nrtolerance(1e-300)" "y x, ar(1) nonrtolerance hessian" "y x, ar(1) opg savespace difficult detail" "y x in 1/14, ar(1)" "y x in 1/14, ma(1) iterate(0)" "y x in 1/13, ma(1) iterate(0)" "y in 1/40, ar(1/2) ma(1) iterate(0)" "y x in 1/40, ma(2) iterate(0)" "s, noconstant mma(1, 4) iterate(0)" "y in 1/5" "y x, ar() ma(1) level(90)" {
    quietly tsset t
    fitit AF `++row' `c'
}
generate byte id = 1 + (_n > 50)
quietly tsset id t
fitit AF `++row' y x if id == 2, ar(1)
generate long late = 3 * t
quietly tsset late, delta(3)
fitit AF `++row' ym x, ar(1)
quietly tsset t
gsort -t
fitit AF `++row' y x in 1/70, ar(1)
matrix AF[`row', 11] = t[1]
quietly tsset t
quietly arima m z, ma(1) iterate(2)
matrix AG = e(gradient)
matrix AI = e(ilog)
quietly arima m z, ma(1) vce(robust)
matrix AM = e(V_modelbased)
matrix AC = e(b_pclass)
"#;

#[test]
fn wave2c_m27_fits_parity() {
    check("wave2c_m27_fits", FITS, "AF AG AI AM AC");
}

const PREDICT: &str = r#"
program guess
    gettoken into 0 : 0
    gettoken row 0 : 0
    capture drop P
    capture predict double P `0'
    matrix `into'[`row', 1] = _rc
    if _rc exit
    quietly summarize P
    matrix `into'[`row', 2] = (r(N), r(mean), r(sd), P[12], P[31], P[72])
    local label : variable label P
    digest `into' `row' 8 "`label'"
end
matrix PP = J(174, 8, .z)
local row 0
foreach c in "ym xm, ar(1)" "ym x if t < 170, arima(1,1,1)" "y, ma(1 3)" "ym xm, sarima(1,1,0,4)" "ym x, arima(0,2,1)" "s, arima(0,1,1) sarima(0,1,1,4)" "D.ym, ar(1)" "y x" {
    quietly arima `c'
    foreach o in "" ", y" ", residuals" ", yresiduals" ", mse" ", stdp" ", dynamic(140)" ", y dynamic(140)" ", mse dynamic(140)" ", y structural" ", mse structural" ", res structural dynamic(140)" ", y t0(120)" ", t0(115) dynamic(140)" "if t > 110 & t != 131" "if e(sample) & t > 104, r" "in 3/75, y" ", equation(y)" {
        guess PP `++row' `o'
    }
}
quietly arima y x, ar(1)
foreach o in ", variance" ", xb y" ", m" ", stdp dynamic(130)" ", st" ", d(130)" ", t(130)" ", t0(500)" ", equation(ARMA)" "if t > 500" ", equation(y) stdp" ", equation(#1) y" ", equation(y) residuals" ", equation(y) dynamic(130)" ", stdp structural" ", dynamic(130.1)" ", t0(130.1)" ", y dynamic(130.5)" {
    guess PP `++row' `o'
}
quietly arima y x, arima(1,1,0) sarima(1,1,0,4)
foreach o in "if t != 135, y dynamic(130)" "if t != 135, dynamic(130)" "if mod(t, 7), yres dynamic(130.0)" "if t != 130, y dynamic(130)" "if !inrange(t, 128, 132), dynamic(130)" {
    guess PP `++row' `o'
}
generate double sigma = y
quietly arima sigma x, ar(1)
foreach o in "" ", equation(#1)" ", equation(sigma) stdp" ", yresiduals dynamic(130)" {
    guess PP `++row' `o'
}
capture drop P
code PP `++row' predict P Q
code PP `++row' predict y
code PP `++row' arima sigma x
"#;

#[test]
fn wave2c_m27_predict_parity() {
    check("wave2c_m27_predict", PREDICT, "PP");
}

const AFTER: &str = r#"
matrix RC = J(70, 1, .z)
matrix AT = J(9, 3, .z)
local row 0
foreach c in "y x, ar(0)" "y x, ar(-1)" "y x, ar(1.5)" "y x, ar(1 1)" "y x, ar(2 1)" "y x, ma(0)" "y x, arima(1,1)" "y x, arima(1,1,1,1)" "y x, arima(-1,1,1)" "y x, arima(1,0,1) ar(1)" "y x, ma(1) arima(1,0,0)" "y x, sarima(1,0,0)" "y x, sarima(1,0,0,1)" "y x, sarima(1,0,0,0)" "y x, mar(1)" "y x, mar(1, 1)" "y x, mar(1, 4) mar(2, 4)" "y x, sarima(1,0,0,4) sarima(0,0,1,3)" "y x, sarima(1,0,0,4) mar(1, 6)" "y x, ar(1) nosuch" "y x, ar(1) notable" "y x, ar(1) noheader" "y x, ar(1) technique(foo)" "y x, ar(1) vce(eim)" "y x, ar(1) vce(bootstrap)" "y x, ar(1) oim" "y x, ar(1) level(5)" "y i.g, ar(1)" "y c.x#c.z, ar(1)" "y x [aw=t], ar(1)" "y x [fw=t], ar(1)" "y x [pw=t], ar(1)" "nosuch x, ar(1)" "y nosuch, ar(1)" ", ar(1)" "y x if t < 0, ar(1)" "y x if g == 1, ar(1)" "y x in 1/3, ar(1)" "y in 1/2, ar(1)" "y in 1/1" "one, ar(1)" "letter x, ar(1)" "y letter, ar(1)" {
    code RC `++row' arima `c'
}
quietly regress y x
code RC `++row' arima
code RC `++row' arima, level(90)
generate byte id = 1 + (_n > 50)
quietly tsset id t
code RC `++row' arima y x, ar(1)
quietly tsset, clear
code RC `++row' arima y x, ar(1)
quietly tsset t
expand 2 in 7
code RC `++row' arima y x if t > 110, ar(1)
quietly drop in 7
quietly arima y x in 1/9, ar(1) level(99.9)
matrix R1 = r(table)
quietly arima, level(80)
matrix R2 = r(table)
code RC `++row' arima, nosuch
quietly arima m z x, ar(1) ma(1)
quietly estat ic
matrix IC = r(S)
quietly estat summarize
matrix ES = r(stats)
estimates store full
local row 0
foreach c in "test x" "test x z" "test [ARMA]L.ar = .2" "test [ARMA]" "testparm x z" {
    quietly `c'
    matrix AT[`++row', 1] = (r(chi2), r(df), r(p))
}
quietly lincom [ARMA]L1.ar + [sigma]_cons
matrix AT[6, 1] = (r(estimate), r(se), _b[/sigma])
matrix AT[7, 1] = (_b[x], _b[ARMA:L.ar], [ARMA]_se[L.ma])
quietly arima m z x, ma(1)
quietly lrtest full .
matrix AT[8, 1] = (r(chi2), r(df), r(p))
quietly estimates restore full
quietly predict double P, dynamic(170)
matrix AT[9, 1] = (P[60], P[75], P[90])
matrix TS = J(3, 1, .z)
local row 0
foreach f in %td %tq %-12.2fc {
    format t `f'
    quietly arima y x in 3/90, ar(1)
    digest TS `++row' 1 "`e(tsfmt)'|`e(tmins)'|`e(tmaxs)'"
}
"#;

#[test]
fn wave2c_m27_after_parity() {
    check("wave2c_m27_after", AFTER, "RC AT IC ES TS R1 R2");
}

/// Forms that Stata has and Rustata does not estimate: an error, never other numbers.
#[test]
fn wave2c_m27_refusals() {
    let script = r#"
generate double ARMA4 = y
foreach c in "y x, ar(1) condition" "y x, ar(1) diffuse" "y x, ar(1) diff" "y x, ar(1) p0(2)" "y x, ar(1) state0(0)" "y x, ar(1) from(1 1 1 1, copy)" "y x, ar(1) collinear" "y x, ar(1) constraints(1)" "y x, ar(1) vce(cluster g)" "y x [iw=t], ar(1)" "y x, ar(400)" "ARMA4 x, ar(1) mar(1, 4)" {
    capture arima `c'
    assert _rc == 199
}
arima L.y x, ar(1)
foreach o in "y" "yresiduals" "dynamic(.)" "equation(sigma)" {
    capture predict double P, `o'
    assert _rc == 199
}
arima y L.y x, ar(1)
capture predict double P, dynamic(150)
assert _rc == 199
arima y, noconstant ar(1)
capture predict double P, stdp
assert _rc == 199
"#;
    let mut session = StataSession::new(std::env::temp_dir());
    let result = session.run_script(&format!("{DATA}{script}"));
    result.expect("the refusals");
}
