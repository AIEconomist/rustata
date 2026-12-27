//! Clean-room synthetic differential parity tests:
//! 1. `margins, saving(...)` metadata parity: `_dta[...]` characteristics (`marg_save_version`,
//!    `cmd`, `k_at`, `atopt#`, `atstats#`, `at_vars`, `u_at_vars`, `_u_at_vars`, `margin_vars`,
//!    `over`, `by_vars`, `title`, `predict_label`, `expression`, `k_predict`, `_lang_list`,
//!    `_lang_c`), variable characteristics (`[varname]`, `[stats]`, `[_lang_l_derivlabels]`),
//!    variable labels (`_margin`, `_statistic`, `_pvalue`, `_ci_lb`, `_ci_ub`, copied source
//!    labels), and value labels (`_atopt`, `_predict`, `_deriv`, `_derivl`, contrast `_m#`/`_by#`,
//!    copied source value labels) across single-eq, `ologit`, `mlogit`, `xtgls`, `biprobit`, and
//!    `heckman`.
//! 2. `ivregress` (`2sls`/`liml`/`gmm`) and legacy `ivreg` negative `e(r2)` / `e(r2_a)` / `e(tss)`
//!    omission vs missing-dot parity against live StataNow/SE 19.5 (plus `ivreg2` negative-`r2`
//!    regression check).

use std::sync::{Mutex, MutexGuard};

use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env, scalar_key};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m7 parity failed for {}: {e:?}", case.case_id));
}

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

#[test]
fn wave2c_m7_margins_saving_chars_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 7701
set obs 240
gen int id = ceil(_n / 12)
bysort id: gen int t = _n
xtset id t
gen byte g = mod(_n, 3) + 1
label define gl 1 "Low" 2 "Mid" 3 "High"
label values g gl
label variable g "Group var"
gen byte h = mod(ceil(_n / 3), 2)
label define hl 0 "Ctrl" 1 "Trt"
label values h hl
label variable h "Arm var"
gen double x1 = rnormal()
label variable x1 "Covariate One"
gen double x2 = rnormal()
gen double z1 = rnormal()
gen double u  = rnormal()
gen double e  = 0.5*u + 0.85*rnormal()
gen double yc = 1.2 + 0.6*x1 - 0.35*x2 + 0.5*(g==2) + 0.9*(g==3) + 0.4*h + e
gen byte yb  = (0.4 + 0.7*x1 + 0.5*(g==2) - 0.3*x2 + u > 0)
gen byte yb2 = (0.2 + 0.5*x1 + 0.6*z1 + e > 0)
gen byte y3  = cond(0.5*x1 + 0.4*(g==2) + rnormal() < -0.4, 1, cond(0.5*x1 + 0.4*(g==2) + rnormal() < 0.7, 2, 3))
gen double yh = 1.0 + 0.8*x1 - 0.4*x2 + e if yb2

capture program drop snap_saved
program define snap_saved
    args pfx fpath
    preserve
    use "`fpath'", clear
    scalar `pfx'_n = _N
    local dl : data label
    local dta_acc "DL=`dl'"
    foreach c in marg_save_version margin_vars cmd atopt1 atopt2 atstats1 atstats2 atstats3 atstats4 k_at at_vars u_at_vars _u_at_vars over by_vars title predict_label expression k_predict _lang_list _lang_c {
        local val : char _dta[`c']
        if "`val'" != "" {
            local dta_acc "`dta_acc';`c'=`val'"
        }
    }
    scalar `pfx'_dta = "`dta_acc'"
    local lbl_acc ""
    foreach vn in _margin _se_margin _statistic _pvalue _ci_lb _ci_ub {
        local lbl : variable label `vn'
        local lbl_acc "`lbl_acc';`vn'=`lbl'"
    }
    scalar `pfx'_lbl = "`lbl_acc'"
    local var_acc ""
    foreach vn in _deriv _predict _atopt _m1 _m2 _at1 _at2 _at3 _by1 {
        capture confirm variable `vn'
        if _rc == 0 {
            local lbl : variable label `vn'
            local vlb : value label `vn'
            local c_vn : char `vn'[varname]
            local c_st : char `vn'[stats]
            local c_dl : char `vn'[_lang_l_derivlabels]
            local var_acc "`var_acc';`vn':`lbl'|`vlb'|`c_vn'|`c_st'|`c_dl'"
        }
    }
    scalar `pfx'_vars = "`var_acc'"
    restore
end

* 1. Bare regress margins, saving()
quietly regress yc i.g i.h x1 x2
quietly margins, saving("m7_c1.dta", replace)
snap_saved c1 "m7_c1.dta"

* 2. Marginlist with labeled factor
quietly margins g, saving("m7_c2.dta", replace)
snap_saved c2 "m7_c2.dta"
preserve
use "m7_c2.dta", clear
local g1 : label gl 1
local g2 : label gl 2
local g3 : label gl 3
scalar c2_gl = "`g1'|`g2'|`g3'"
restore

* 3. Multiple at() options + interaction marginlist + `k_at` loop
quietly margins g#h, at(x1=(0 1)) at(x1=2 x2=(0 1)) saving("m7_c3.dta", replace)
snap_saved c3 "m7_c3.dta"
preserve
use "m7_c3.dta", clear
local k_at : char _dta[k_at]
local loop_cat ""
forvalues i = 1/`k_at' {
    local ao : char _dta[atopt`i']
    local vl : label _atopt `i'
    local loop_cat "`loop_cat'[`i':`ao'=`vl']"
}
scalar c3_loop = "`loop_cat'"
restore

* 4. atmeans, asbalanced (bare, with factor, with atmeans, with at()), at((asobserved) _all x1=1), at(x1=0 x1=1), at((p50) x1 (mean) _all)
quietly margins, atmeans saving("m7_c4a.dta", replace)
snap_saved c4a "m7_c4a.dta"

quietly margins, asbalanced saving("m7_c4b.dta", replace)
snap_saved c4b "m7_c4b.dta"

quietly margins g, asbalanced saving("m7_c4c.dta", replace)
snap_saved c4c "m7_c4c.dta"
preserve
use "m7_c4c.dta", clear
scalar c4c_at1_b = (_at1[1] == .b) & (_at2[1] == .b) & (_at3[1] == .o) & (_at[1] == 1) & (_atopt[1] == 1)
restore

quietly margins, asbalanced atmeans saving("m7_c4d.dta", replace)
snap_saved c4d "m7_c4d.dta"

quietly margins, asbalanced at(x1=(0 1)) saving("m7_c4e.dta", replace)
snap_saved c4e "m7_c4e.dta"

quietly margins, at((asobserved) _all x1=1) saving("m7_c4f.dta", replace)
snap_saved c4f "m7_c4f.dta"

quietly margins, at(x1=0 x1=1) saving("m7_c4g.dta", replace)
snap_saved c4g "m7_c4g.dta"

quietly margins, at((p50) x1 (mean) _all) saving("m7_c4h.dta", replace)
snap_saved c4h "m7_c4h.dta"

* 5. Derivatives (`dydx(i.g x1)` + `_deriv`/`_derivl` labels, and `dydx(x1) atmeans`)
quietly margins, dydx(i.g x1) saving("m7_c5a.dta", replace)
snap_saved c5a "m7_c5a.dta"
preserve
use "m7_c5a.dta", clear
local d1 : label _deriv 1
local d2 : label _deriv 2
local d3 : label _deriv 3
local dl1 : label _derivl 1
local dl2 : label _derivl 2
local dl3 : label _derivl 3
scalar c5a_dl = "`d1'|`d2'|`d3'==`dl1'|`dl2'|`dl3'"
restore

quietly margins, dydx(x1) atmeans saving("m7_c5b.dta", replace)
snap_saved c5b "m7_c5b.dta"

quietly margins, dydx(1.g) saving("m7_c5c.dta", replace)
snap_saved c5c "m7_c5c.dta"

* 6. over() + level(90) + contrast r.g + over(r.g)
quietly margins, over(h) level(90) saving("m7_c6a.dta", replace)
snap_saved c6a "m7_c6a.dta"

quietly margins r.g, saving("m7_c6b.dta", replace)
snap_saved c6b "m7_c6b.dta"
preserve
use "m7_c6b.dta", clear
local m2 : label _m1 2
local m3 : label _m1 3
scalar c6b_m1 = "`m2'|`m3'"
restore

quietly margins, over(r.g) saving("m7_c6c.dta", replace)
snap_saved c6c "m7_c6c.dta"
preserve
use "m7_c6c.dta", clear
local b2 : label _by1 2
local b3 : label _by1 3
scalar c6c_by1 = "`b2'|`b3'"
restore

quietly margins r.g, dydx(x1) atmeans saving("m7_c6d.dta", replace)
snap_saved c6d "m7_c6d.dta"

quietly margins r.g, atmeans saving("m7_c6e.dta", replace)
snap_saved c6e "m7_c6e.dta"

* 7. logit: default, predict(xb), multi-predict(pr) predict(xb)
quietly logit yb i.g x1 x2
quietly margins, saving("m7_c7a.dta", replace)
snap_saved c7a "m7_c7a.dta"

quietly margins, predict(xb) saving("m7_c7b.dta", replace)
snap_saved c7b "m7_c7b.dta"

quietly margins, predict(pr) predict(xb) saving("m7_c7c.dta", replace)
snap_saved c7c "m7_c7c.dta"
preserve
use "m7_c7c.dta", clear
local p1 : label _predict 1
local p2 : label _predict 2
scalar c7c_pl = "`p1'|`p2'"
restore

* 8. ologit: default multi-outcome, predict(outcome(2)), predict(xb)
quietly ologit y3 i.g x1 x2
quietly margins, saving("m7_c8a.dta", replace)
snap_saved c8a "m7_c8a.dta"
preserve
use "m7_c8a.dta", clear
local p1 : label _predict 1
local p2 : label _predict 2
local p3 : label _predict 3
scalar c8a_pl = "`p1'|`p2'|`p3'"
restore

quietly margins, predict(outcome(2)) saving("m7_c8b.dta", replace)
snap_saved c8b "m7_c8b.dta"

quietly margins, predict(xb) saving("m7_c8c.dta", replace)
snap_saved c8c "m7_c8c.dta"

* 9. mlogit: default multi-outcome, predict(outcome(2)), predict(xb outcome(2))
quietly mlogit y3 i.g x1 x2
quietly margins, saving("m7_c9a.dta", replace)
snap_saved c9a "m7_c9a.dta"
preserve
use "m7_c9a.dta", clear
local p1 : label _predict 1
local p2 : label _predict 2
local p3 : label _predict 3
scalar c9a_pl = "`p1'|`p2'|`p3'"
restore

quietly margins, predict(outcome(2)) saving("m7_c9b.dta", replace)
snap_saved c9b "m7_c9b.dta"

quietly margins, predict(xb outcome(2)) saving("m7_c9c.dta", replace)
snap_saved c9c "m7_c9c.dta"

* 10. xtgls, biprobit predict(p11), heckman predict(ycond)
quietly xtgls yc x1 x2, panels(hetero)
quietly margins, at(x1=(0 1)) saving("m7_c10a.dta", replace)
snap_saved c10a "m7_c10a.dta"

quietly biprobit (yb = x1 x2) (yb2 = x1 z1)
quietly margins, predict(p11) saving("m7_c10b.dta", replace)
snap_saved c10b "m7_c10b.dta"

quietly heckman yh x1 x2, select(yb2 = x1 z1)
quietly margins, predict(ycond) saving("m7_c10c.dta", replace)
snap_saved c10c "m7_c10c.dta"

* @OBSERVE
"#;

    let cases = [
        "c1", "c2", "c3", "c4a", "c4b", "c4c", "c4d", "c4e", "c4f", "c4g", "c4h", "c5a", "c5b",
        "c5c", "c6a", "c6b", "c6c", "c6d", "c6e", "c7a", "c7b", "c7c", "c8a", "c8b", "c8c", "c9a",
        "c9b", "c9c", "c10a", "c10b", "c10c",
    ];
    let mut req: Vec<String> = Vec::with_capacity(cases.len() * 4 + 9);
    for pfx in cases {
        req.push(scalar_key::scalar(&format!("{pfx}_n")));
        req.push(scalar_key::scalar(&format!("{pfx}_dta")));
        req.push(scalar_key::scalar(&format!("{pfx}_lbl")));
        req.push(scalar_key::scalar(&format!("{pfx}_vars")));
    }
    req.extend(scalars(&[
        "c2_gl",
        "c3_loop",
        "c4c_at1_b",
        "c5a_dl",
        "c6b_m1",
        "c6c_by1",
        "c7c_pl",
        "c8a_pl",
        "c9a_pl",
    ]));

    let case = DiffCase::new("wave2c_m7_margins_saving_chars_parity", script).require_scalars(req);
    run(&case);
}

#[test]
fn wave2c_m7_ivregress_negative_r2_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 7702
set obs 200
gen int cl = ceil(_n / 10)
gen double z1 = rnormal()
gen double z2 = rnormal()
gen double w1 = rnormal()
gen double w2 = rnormal()
gen double u  = rnormal()
gen double x_end = 0.25*z1 + 0.15*z2 + 0.95*u + 0.5*rnormal()
* Strong negative R2 (`RSS > TSS`)
gen double y_neg = 2.0 + 0.2*x_end + 0.3*w1 - 3.5*u + 0.8*rnormal()
* Positive R2 (`r2 >= 0`) but negative adjusted R2 (`r2_a < 0`)
gen double y_tiny = 1.0 + 0.08*x_end + 0.05*w1 + 0.01*w2 - 0.12*u + 1.2*rnormal()
* Ordinary positive R2 and positive adjusted R2
gen double y_pos = 1.0 + 1.8*x_end + 1.2*w1 + 0.4*u + 0.7*rnormal()
gen double aw = 1 + abs(w1)
gen int fw = 1 + mod(_n, 3)

matrix M_iv = J(28, 9, .)
matrix colnames M_iv = has_r2 has_r2a has_tss r2 r2a rss mss tss rmse
scalar _row = 0

capture program drop snap_iv
program define snap_iv
    args rowname
    scalar _row = _row + 1
    local ri = _row
    local scs : e(scalars)
    matrix M_iv[`ri', 1] = strpos(" `scs' ", " r2 ") > 0
    matrix M_iv[`ri', 2] = strpos(" `scs' ", " r2_a ") > 0
    matrix M_iv[`ri', 3] = strpos(" `scs' ", " tss ") > 0
    matrix M_iv[`ri', 4] = e(r2)
    matrix M_iv[`ri', 5] = e(r2_a)
    matrix M_iv[`ri', 6] = e(rss)
    matrix M_iv[`ri', 7] = e(mss)
    matrix M_iv[`ri', 8] = e(tss)
    matrix M_iv[`ri', 9] = e(rmse)
end

* 1. ivregress 2sls: negative R2 across VCE, small, weights, noconstant
quietly ivregress 2sls y_neg w1 (x_end = z1 z2)
snap_iv n_2sls
quietly ivregress 2sls y_neg w1 (x_end = z1 z2), small
snap_iv n_2sls_sm
quietly ivregress 2sls y_neg w1 (x_end = z1 z2), vce(robust)
snap_iv n_2sls_rob
quietly ivregress 2sls y_neg w1 (x_end = z1 z2), vce(cluster cl)
snap_iv n_2sls_cl
quietly ivregress 2sls y_neg w1 (x_end = z1 z2) [aw=aw]
snap_iv n_2sls_aw
quietly ivregress 2sls y_neg w1 (x_end = z1 z2) [pw=aw]
snap_iv n_2sls_pw
quietly ivregress 2sls y_neg w1 (x_end = z1 z2) [fw=fw]
snap_iv n_2sls_fw
quietly ivregress 2sls y_neg w1 (x_end = z1 z2), noconstant
snap_iv n_2sls_nc

* 2. ivregress 2sls: borderline r2 >= 0 & r2_a < 0, plus positive r2 & r2_a > 0
quietly ivregress 2sls y_tiny w1 w2 (x_end = z1 z2)
snap_iv t_2sls
quietly ivregress 2sls y_pos w1 (x_end = z1 z2)
snap_iv p_2sls
quietly ivregress 2sls y_pos w1 (x_end = z1 z2), noconstant
snap_iv p_2sls_nc

* 3. ivregress liml & gmm: negative, borderline, positive, noconstant
quietly ivregress liml y_neg w1 (x_end = z1 z2)
snap_iv n_liml
quietly ivregress liml y_neg w1 (x_end = z1 z2), noconstant
snap_iv n_liml_nc
quietly ivregress liml y_tiny w1 w2 (x_end = z1 z2)
snap_iv t_liml
quietly ivregress liml y_pos w1 (x_end = z1 z2)
snap_iv p_liml

quietly ivregress gmm y_neg w1 (x_end = z1 z2)
snap_iv n_gmm
quietly ivregress gmm y_neg w1 (x_end = z1 z2), vce(cluster cl)
snap_iv n_gmm_cl
quietly ivregress gmm y_neg w1 (x_end = z1 z2), noconstant
snap_iv n_gmm_nc
quietly ivregress gmm y_tiny w1 w2 (x_end = z1 z2)
snap_iv t_gmm
quietly ivregress gmm y_pos w1 (x_end = z1 z2)
snap_iv p_gmm

* 4. Legacy ivreg: negative, borderline, positive, robust, cluster, noconstant
quietly ivreg y_neg w1 (x_end = z1 z2)
snap_iv n_ivreg
quietly ivreg y_neg w1 (x_end = z1 z2), robust
snap_iv n_ivreg_rob
quietly ivreg y_neg w1 (x_end = z1 z2), cluster(cl)
snap_iv n_ivreg_cl
quietly ivreg y_neg w1 (x_end = z1 z2), noconstant
snap_iv n_ivreg_nc
quietly ivreg y_tiny w1 w2 (x_end = z1 z2)
snap_iv t_ivreg
quietly ivreg y_pos w1 (x_end = z1 z2)
snap_iv p_ivreg

* 5. Regression check: SSC ivreg2 keeps finite negative e(r2) & e(r2_a)
quietly ivreg2 y_neg w1 (x_end = z1 z2)
snap_iv n_ivreg2
quietly ivreg2 y_neg w1 (x_end = z1 z2), robust small
snap_iv n_ivreg2_rsm

matrix rownames M_iv = n_2sls n_2sls_sm n_2sls_rob n_2sls_cl n_2sls_aw n_2sls_pw n_2sls_fw n_2sls_nc ///
    t_2sls p_2sls p_2sls_nc n_liml n_liml_nc t_liml p_liml ///
    n_gmm n_gmm_cl n_gmm_nc t_gmm p_gmm ///
    n_ivreg n_ivreg_rob n_ivreg_cl n_ivreg_nc t_ivreg p_ivreg ///
    n_ivreg2 n_ivreg2_rsm

* @OBSERVE
"#;

    let case = DiffCase::new("wave2c_m7_ivregress_negative_r2_parity", script)
        .require_addons(["ivreg2", "ranktest"])
        .require_matrices(["M_iv"])
        .tolerances(1e-5, 1e-5);
    run(&case);
}

#[test]
fn wave2c_m7_r2_asbalanced_contrast_title_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 7703
set obs 180
gen byte g = mod(_n, 3) + 1
label define gl 1 "Low" 2 "Mid" 3 "High"
label values g gl
label variable g "Group var"
gen byte h = mod(ceil(_n / 3), 2)
label define hl 0 "Ctrl" 1 "Trt"
label values h hl
label variable h "Arm var"
gen double x1 = rnormal()
gen double x2 = rnormal()
gen double y  = 1.0 + 0.5*x1 - 0.3*x2 + 0.6*(g==2) + 1.1*(g==3) + 0.4*h + rnormal()
gen byte y3 = cond(0.4*x1 + 0.4*(g==2) + rnormal() < -0.3, 1, cond(0.4*x1 + 0.4*(g==2) + rnormal() < 0.6, 2, 3))

capture program drop snap_r2
program define snap_r2
    args pfx fpath
    preserve
    use "`fpath'", clear
    local ka : char _dta[k_at]
    local ao1 : char _dta[atopt1]
    local as1 : char _dta[atstats1]
    local av : char _dta[at_vars]
    local ti : char _dta[title]
    local pl : char _dta[predict_label]
    local has_at1 = 0
    capture confirm variable _at1
    if _rc == 0 local has_at1 = 1
    local m1v ""
    local m1_2 ""
    capture confirm variable _m1
    if _rc == 0 {
        local m1v : value label _m1
        if "`m1v'" != "" local m1_2 : label `m1v' 2
    }
    local m2v ""
    local m2_1 ""
    capture confirm variable _m2
    if _rc == 0 {
        local m2v : value label _m2
        if "`m2v'" != "" local m2_1 : label `m2v' 1
    }
    local at1v ""
    if `has_at1' local at1v : value label _at1
    local at2v ""
    capture confirm variable _at2
    if _rc == 0 local at2v : value label _at2
    local at_1 = _at[1]
    local ao_1 = _atopt[1]
    scalar `pfx' = "ka=`ka'|ao1=`ao1'|as1=`as1'|av=`av'|ti=`ti'|pl=`pl'|ha=`has_at1'|at1=`at_1'|ao=`ao_1'|m1=`m1v':`m1_2'|m2=`m2v':`m2_1'|a1=`at1v'|a2=`at2v'"
    restore
end

* 1. One-factor model: zero-factor-left asbalanced -> k_at=0, no _at#, plus controls
quietly regress y i.g x1
quietly margins g, asbalanced saving("r2_1a.dta", replace)
snap_r2 r1a "r2_1a.dta"
quietly margins, asbalanced over(g) saving("r2_1b.dta", replace)
snap_r2 r1b "r2_1b.dta"
quietly margins, dydx(g) asbalanced saving("r2_1c.dta", replace)
snap_r2 r1c "r2_1c.dta"
quietly margins g, grand asbalanced saving("r2_1d.dta", replace)
snap_r2 r1d "r2_1d.dta"
quietly margins, dydx(x1) asbalanced saving("r2_1e.dta", replace)
snap_r2 r1e "r2_1e.dta"
* Titles when margin term or factor dydx covers g and at() fixes x1
quietly margins g, at(x1=0) saving("r2_1f.dta", replace)
snap_r2 r1f "r2_1f.dta"
quietly margins, dydx(g) at(x1=0) saving("r2_1g.dta", replace)
snap_r2 r1g "r2_1g.dta"
quietly margins r.g, at(x1=0) saving("r2_1h.dta", replace)
snap_r2 r1h "r2_1h.dta"

* 2. Two-factor model: all zero-factor-left shapes, positive controls, @ contrast labels, titles
quietly regress y i.g##i.h x1
quietly margins g#h, asbalanced saving("r2_2a.dta", replace)
snap_r2 r2a "r2_2a.dta"
quietly margins g, over(h) asbalanced saving("r2_2b.dta", replace)
snap_r2 r2b "r2_2b.dta"
quietly margins g, dydx(h) asbalanced saving("r2_2c.dta", replace)
snap_r2 r2c "r2_2c.dta"
quietly margins r.g#r.h, asbalanced saving("r2_2d.dta", replace)
snap_r2 r2d "r2_2d.dta"
quietly margins g, asbalanced saving("r2_2e.dta", replace)
snap_r2 r2e "r2_2e.dta"
quietly margins g, dydx(h x1) asbalanced saving("r2_2f.dta", replace)
snap_r2 r2f "r2_2f.dta"
quietly margins r.g, at(x1=(0 1)) saving("r2_2g.dta", replace)
snap_r2 r2g "r2_2g.dta"
quietly margins r.g, over(h) saving("r2_2h.dta", replace)
snap_r2 r2h "r2_2h.dta"
quietly margins r.g#r.h, at(x1=(0 1)) saving("r2_2i.dta", replace)
snap_r2 r2i "r2_2i.dta"
quietly margins g, at(x1=0) saving("r2_2j.dta", replace)
snap_r2 r2j "r2_2j.dta"
quietly margins g#h, at(x1=0) saving("r2_2k.dta", replace)
snap_r2 r2k "r2_2k.dta"
quietly margins g, over(h) at(x1=0) saving("r2_2l.dta", replace)
snap_r2 r2l "r2_2l.dta"
quietly margins g, dydx(h) at(x1=0) saving("r2_2m.dta", replace)
snap_r2 r2m "r2_2m.dta"
quietly margins, at((asobserved) _all) saving("r2_2n.dta", replace)
snap_r2 r2n "r2_2n.dta"
quietly margins, at((asobserved) _all) asbalanced saving("r2_2o.dta", replace)
snap_r2 r2o "r2_2o.dta"
quietly margins, at(x1 =   0) saving("r2_2p.dta", replace)
snap_r2 r2p "r2_2p.dta"

* Subgrid _deriv / _derivl omits dropped base-level code 1
quietly margins, dydx(g) at(x1=(0 1)) saving("r2_2q.dta", replace)
preserve
use "r2_2q.dta", clear
local d1 : label _deriv 1, strict
local d2 : label _deriv 2, strict
local d3 : label _deriv 3, strict
local dl1 : label _derivl 1, strict
local dl2 : label _derivl 2, strict
local dl3 : label _derivl 3, strict
scalar r2q_deriv = "`d1'|`d2'|`d3'==`dl1'|`dl2'|`dl3'"
restore

* 3. No-factor model asbalanced -> k_at=0
quietly regress y x1 x2
quietly margins, asbalanced saving("r2_3a.dta", replace)
snap_r2 r3a "r2_3a.dta"

* 4. ologit & mlogit zero-factor-left asbalanced, ologit contrast r.g, mlogit value-labeled outcome
quietly ologit y3 i.g x1
quietly margins g, asbalanced saving("r2_4a.dta", replace)
snap_r2 r4a "r2_4a.dta"
quietly margins r.g, saving("r2_4b.dta", replace)
snap_r2 r4b "r2_4b.dta"

quietly mlogit g x1 x2
quietly margins, predict(outcome(2)) saving("r2_4c.dta", replace)
snap_r2 r4c "r2_4c.dta"
quietly margins, predict(xb outcome(2)) saving("r2_4d.dta", replace)
snap_r2 r4d "r2_4d.dta"

quietly mlogit y3 i.g x1
quietly margins g, asbalanced saving("r2_4e.dta", replace)
snap_r2 r4e "r2_4e.dta"

* @OBSERVE
"#;

    let case = DiffCase::new("wave2c_m7_r2_asbalanced_contrast_title_parity", script)
        .require_scalars(scalars(&[
            "r1a",
            "r1b",
            "r1c",
            "r1d",
            "r1e",
            "r1f",
            "r1g",
            "r1h",
            "r2a",
            "r2b",
            "r2c",
            "r2d",
            "r2e",
            "r2f",
            "r2g",
            "r2h",
            "r2i",
            "r2j",
            "r2k",
            "r2l",
            "r2m",
            "r2n",
            "r2o",
            "r2p",
            "r2q_deriv",
            "r3a",
            "r4a",
            "r4b",
            "r4c",
            "r4d",
            "r4e",
        ]));
    run(&case);
}

#[test]
fn wave2c_m7_margins_pwcompare_saving_keeps_existing_file() {
    use rustata_kernel::StataSession;

    let td = std::env::temp_dir().join(format!("rustata_m7_pwc_save_{}", std::process::id()));
    let _ = std::fs::create_dir_all(&td);
    let sentinel = td.join("keep_me.dta");
    std::fs::write(&sentinel, b"SENTINEL_BYTES").expect("write sentinel");

    let mut session = StataSession::new(&td);
    let script = format!(
        "clear\nset obs 40\ngen byte g = mod(_n, 3) + 1\ngen double y = g + mod(_n, 5)\nquietly regress y i.g\nmargins g, pwcompare saving(\"{}\")\n",
        sentinel.display()
    );
    let err = session
        .run_script(&script)
        .expect_err("saving() without replace must refuse an existing file");
    assert_eq!(err.rc(), 602, "expected r(602), got {err:?}");
    assert_eq!(
        std::fs::read(&sentinel).expect("sentinel preserved"),
        b"SENTINEL_BYTES"
    );
    let _ = std::fs::remove_dir_all(&td);
}
