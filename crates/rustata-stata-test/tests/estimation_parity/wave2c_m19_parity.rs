//! Clean-room synthetic differential parity tests:
//! - `estat mindices [, minchi2(#) showpclass(classlist)]` after `sem`:
//!   exact `r(N_groups)`, `r(nobs)`, `r(mindices)` (`MI`, `df`, `P>MI`, `EPC`, `Standard:EPC`),
//!   `r(mindices_pclass)` (`1..=9`), exact Stata 19.5 row/col stripes & ordering, zero-row
//!   omission, `showpclass(...)` filtering, `xconditional`/`noxconditional`, `nomeans`,
//!   `noconstant`, fixed `@val` & equality `@label` (`df=1` and `df=2`) constraints via `e(Cns)`,
//!   `estimates restore`, extreme & mixed scales, CFA / latent mediation / MIMIC / 2nd-order /
//!   mixed all-9-pclass / `nocapslatent` / non-recursive / `var(*@0)` (`SEPC == .`),
//!   `vce(oim|eim|robust|cluster)`, `[fw]`/`[iw]`/`[pw]`, and missing-data `method(mlmv)`.
//! - Further cases in `estat teffects` (`standardized noci`/`nopvalues`
//!   `r(198)`, `level(1e1)`/`level(95e0)` `r(198)`, `nofvlabel`/`fvwrap(#)`/`fvwrapon(word|width)`/
//!   `nocnsreport`, `selegend` stdout SE values & `o.` no-path legend, `e(mvars)` `@0` indicator)
//!   and `estat residuals` (`format(w1-y2)` range varlist & `_n`/`_N`/`_pi`/`_cons`).

use std::sync::{Mutex, MutexGuard};

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env, scalar_key};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m19 parity failed for {}: {e:?}", case.case_id));
}

fn scalars(list: &str) -> Vec<String> {
    list.split_whitespace().map(scalar_key::scalar).collect()
}

#[test]
fn wave2c_m19_sem_estat_mindices_core_options_cns_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 191919
set obs 150
gen double w1 = rnormal() + 0.6
gen double w2 = 0.3*w1 + rnormal() - 0.4
gen double w3 = -0.2*w1 + 0.25*w2 + rnormal() + 0.2
gen double y1 = 0.5 + 0.5*w1 + 0.45*w2 + rnormal()
gen double y2 = -0.2 + 0.6*y1 + 0.35*w2 + rnormal()
gen double y3 = 0.3 + 0.5*y2 + 0.25*w3 + rnormal()

* 1. Observed 3-equation path model: default threshold, minchi2(0), minchi2(1000), trailing commas
sem (y1 <- w1) (y2 <- y1 w2) (y3 <- y2 w3)
estimates store m19_path
estat mindices
scalar p1_ng = r(N_groups)
matrix NOBS = r(nobs)
local nrn : rowfullnames NOBS
local ncn : colfullnames NOBS
scalar p1_nobs_ok = (rowsof(NOBS) == 1) & (colsof(NOBS) == 1) & (`"`nrn'"' == "N") & (`"`ncn'"' == "c1") & (NOBS[1,1] == 150)
matrix MDEF = r(mindices)
matrix PCDEF = r(mindices_pclass)
local cdef : colfullnames MDEF
local rdef_eq : roweq MDEF
local rdef_nm : rownames MDEF
local pcdef_r : rowfullnames PCDEF
local pcdef_ce : coleq PCDEF
local pcdef_cn : colnames PCDEF
scalar p1_def_rows = rowsof(MDEF)
scalar p1_def_stripes_ok = (`"`cdef'"' == "MI df P>MI EPC Standard:EPC") & (`"`pcdef_r'"' == "r1") & (`"`pcdef_ce'"' == `"`rdef_eq'"') & (`"`pcdef_cn'"' == `"`rdef_nm'"')
scalar p1_def_mi1 = MDEF[1,1]
scalar p1_def_df1 = MDEF[1,2]
scalar p1_def_p1  = MDEF[1,3]
scalar p1_def_ep1 = MDEF[1,4]
scalar p1_def_se1 = MDEF[1,5]
scalar p1_def_pc1 = PCDEF[1,1]

* Min abbrev `estat mi, min(0)` + trailing commas
estat mi, min(0),
matrix M0 = r(mindices)
matrix PC0 = r(mindices_pclass)
local r0_eq : roweq M0
local r0_nm : rownames M0
local exp_r0_eq "y1 y1 y1 y1 y2 y2 y2 y3 y3 y3 / / /"
local exp_r0_nm "y2 y3 w2 w3 y3 w1 w3 y1 w1 w2 cov(e.y1,e.y2) cov(e.y1,e.y3) cov(e.y2,e.y3)"
scalar p1_m0_ok = (rowsof(M0) == 13) & (`"`r0_eq'"' == `"`exp_r0_eq'"') & (`"`r0_nm'"' == `"`exp_r0_nm'"') & (rownumb(M0, "/cov(e.y1,e.y2)") == 11)
scalar p1_m0_r1_mi = M0[1,1]
scalar p1_m0_r1_ep = M0[1,4]
scalar p1_m0_r1_se = M0[1,5]
scalar p1_m0_r3_mi = M0[3,1]
scalar p1_m0_r3_p  = M0[3,3]
scalar p1_m0_r3_ep = M0[3,4]
scalar p1_m0_r3_se = M0[3,5]
scalar p1_m0_r6_mi = M0[6,1]
scalar p1_m0_r6_ep = M0[6,4]
scalar p1_m0_r11_mi = M0[11,1]
scalar p1_m0_r11_ep = M0[11,4]
scalar p1_m0_r11_se = M0[11,5]
scalar p1_m0_r11_pc = PC0[1,11]
scalar p1_m0_r13_mi = M0[13,1]
scalar p1_m0_r13_se = M0[13,5]

* High threshold -> zero rows (no r(mindices), no r(mindices_pclass))
estat mindices, minchi2(1000)
capture confirm matrix r(mindices)
local has_m = (_rc == 0)
capture confirm matrix r(mindices_pclass)
local has_pc = (_rc == 0)
scalar p1_zero_ok = (r(N_groups) == 1) & (!`has_m') & (!`has_pc')

* Empty minchi2() == default, trailing double comma
estat mindices, minchi2()
matrix ME = r(mindices)
estat mindices,,
matrix MC = r(mindices)
scalar p1_empty_ok = (rowsof(ME) == rowsof(MDEF)) & (abs(ME[1,1] - MDEF[1,1]) < 1e-12) & (abs(MC[1,1] - MDEF[1,1]) < 1e-12)

* 2. showpclass() filtering (single, multi, abbrevs, empty, zero-match)
estat mindices, min(0) showp(scoe)
matrix MS1 = r(mindices)
estat mindices, min(0) showp(serr)
matrix MS5 = r(mindices)
estat mindices, min(0) showpclass(scoef serrvar)
matrix MS15 = r(mindices)
estat mindices, min(0) showpclass()
matrix MSEM = r(mindices)
estat mindices, min(0) showpclass(mcoef)
capture confirm matrix r(mindices)
local has_m2 = (_rc == 0)
scalar p2_show_ok = (rowsof(MS1) == 10) & (rowsof(MS5) == 3) & (rowsof(MS15) == 13) & (rowsof(MSEM) == 13) & (!`has_m2') & (abs(MS5[1,1] - M0[11,1]) < 1e-12)

* 3. Saturated model -> 0 rows
sem (y1 <- w1 w2) (y2 <- y1 w1 w2)
estat mindices, minchi2(0)
capture confirm matrix r(mindices)
local sat_has = (_rc == 0)
scalar p3_sat_ok = (r(N_groups) == 1) & (!`sat_has')

* 4. noxconditional with mean/var/cov constraints on exogenous variables (pc 8 and pc 9)
sem (y1 <- w1) (y2 <- y1 w2), means(w1@0) var(w1@1) cov(w1*w2@0)
estat mindices, min(0)
matrix MNX = r(mindices)
matrix PCNX = r(mindices_pclass)
local rnx_eq : roweq MNX
local rnx_nm : rownames MNX
scalar p4_nx_ok = (`"`rnx_eq'"' == "y1 y1 y2 / / / /") & (`"`rnx_nm'"' == "y2 w2 w1 mean(w1) var(w1) cov(e.y1,e.y2) cov(w1,w2)") & (PCNX[1,4] == 8) & (PCNX[1,5] == 9) & (PCNX[1,6] == 5) & (PCNX[1,7] == 9)
scalar p4_mean_mi = MNX[4,1]
scalar p4_mean_ep = MNX[4,4]
scalar p4_mean_se = MNX[4,5]
scalar p4_var_mi  = MNX[5,1]
scalar p4_var_ep  = MNX[5,4]
scalar p4_var_se  = MNX[5,5]
scalar p4_cov_mi  = MNX[7,1]
scalar p4_cov_ep  = MNX[7,4]
scalar p4_cov_se  = MNX[7,5]

* 5. nomeans & noconstant (exercises d != 0 cross-term on complete data!)
sem (y1 <- w1) (y2 <- y1 w2), nomeans
estat mindices, min(0)
matrix MNM = r(mindices)
local rnm_eq : roweq MNM
local rnm_nm : rownames MNM
scalar p5_nm_ok = (rowsof(MNM) == 4) & (`"`rnm_eq'"' == "y1 y1 y2 /") & (`"`rnm_nm'"' == "y2 w2 w1 cov(e.y1,e.y2)")
scalar p5_nm_mi1 = MNM[1,1]
scalar p5_nm_ep1 = MNM[1,4]
scalar p5_nm_se4 = MNM[4,5]

sem (y1 <- w1) (y2 <- y1 w2), nocons
estat mindices, min(0)
matrix MNC = r(mindices)
matrix PCNC = r(mindices_pclass)
local rnc_eq : roweq MNC
local rnc_nm : rownames MNC
scalar p5_nc_ok = (rowsof(MNC) == 6) & (`"`rnc_eq'"' == "y1 y1 y1 y2 y2 /") & (`"`rnc_nm'"' == "y2 w2 _cons w1 _cons cov(e.y1,e.y2)") & (PCNC[1,3] == 3) & (PCNC[1,5] == 3)
scalar p5_nc_c1_mi = MNC[3,1]
scalar p5_nc_c1_ep = MNC[3,4]
scalar p5_nc_c1_se = MNC[3,5]
scalar p5_nc_c2_mi = MNC[5,1]
scalar p5_nc_c2_ep = MNC[5,4]
scalar p5_nc_b1_mi = MNC[1,1]
scalar p5_nc_b1_ep = MNC[1,4]

* 6. Constraints: @0.5, @0, 2-way @a, 3-way @a (df=1 & df=2!), var(e.y1@1.0), cov(e.y1*e.y2@0)
sem (y1 <- w1@0.5 w2@0) (y2 <- y1@a w2@a) (y3 <- y2 w3), var(e.y1@1.0) cov(e.y1*e.y2@0)
estat mindices, min(0)
matrix MC1 = r(mindices)
matrix PCC1 = r(mindices_pclass)
scalar p6_c1_w1_mi = MC1[3,1]
scalar p6_c1_w1_ep = MC1[3,4]
scalar p6_c1_w2_mi = MC1[4,1]
scalar p6_c1_w2_ep = MC1[4,4]
scalar p6_c1_a1_mi = MC1[6,1]
scalar p6_c1_a1_ep = MC1[6,4]
scalar p6_c1_a2_mi = MC1[9,1]
scalar p6_c1_a2_ep = MC1[9,4]
scalar p6_c1_ve_mi = MC1[14,1]
scalar p6_c1_ve_ep = MC1[14,4]
scalar p6_c1_ve_se = MC1[14,5]
scalar p6_c1_ve_pc = PCC1[1,14]

* 3-way @a equality constraint: w1 (df=1), w2 (df=1), w3 pivot (df=2!)
sem (y1 <- w1@a w2@a w3@a) (y2 <- y1 w2) (y3 <- y2 w3)
estat mindices, min(0)
matrix MC3 = r(mindices)
scalar p6_c3_w1_mi = MC3[3,1]
scalar p6_c3_w1_df = MC3[3,2]
scalar p6_c3_w1_ep = MC3[3,4]
scalar p6_c3_w2_mi = MC3[4,1]
scalar p6_c3_w2_df = MC3[4,2]
scalar p6_c3_w2_ep = MC3[4,4]
scalar p6_c3_w3_mi = MC3[5,1]
scalar p6_c3_w3_df = MC3[5,2]
scalar p6_c3_w3_p  = MC3[5,3]
scalar p6_c3_w3_ep = MC3[5,4]
scalar p6_c3_w3_se = MC3[5,5]

* 7. estimates restore after clear (pure e() mode)
clear
estimates restore m19_path
estat mindices, min(0)
matrix MR = r(mindices)
scalar p7_restore_ok = (rowsof(MR) == 13) & (abs(MR[1,1] - p1_m0_r1_mi) < 1e-12) & (abs(MR[3,4] - p1_m0_r3_ep) < 1e-12) & (abs(MR[11,5] - p1_m0_r11_se) < 1e-12)

* 8. Extreme & mixed scales (1e-5 and 1e+5)
clear
set seed 2027
set obs 150
gen double w1 = (rnormal() + 0.5) * 1e-5
gen double w2 = (0.3*w1*1e5 + rnormal()) * 1e5
gen double y1 = (0.5*w1*1e5 + 0.35*w2*1e-5 + rnormal()) * 1e5
gen double y2 = (0.6*y1*1e-5 + 0.25*w2*1e-5 + rnormal()) * 1e-5
sem (y1 <- w1) (y2 <- y1 w2)
estat mindices, min(0)
matrix MSC = r(mindices)
scalar p8_sc_mi1 = MSC[1,1]
scalar p8_sc_ep1 = MSC[1,4]
scalar p8_sc_se1 = MSC[1,5]
scalar p8_sc_mi2 = MSC[2,1]
scalar p8_sc_ep2 = MSC[2,4]
scalar p8_sc_se2 = MSC[2,5]
scalar p8_sc_mi4 = MSC[4,1]
scalar p8_sc_se4 = MSC[4,5]

* 9. M18 R2 P3-2: @0-attached indicator in e(mvars), estat teffects, estat mindices, and estat residuals format()
clear
set seed 123
set obs 200
gen double f1t = rnormal()
gen double x1 = f1t + rnormal()
gen double x2 = 0.8*f1t + rnormal()
gen double x3 = 0.9*f1t + rnormal()
gen double x4 = rnormal()
gen double y1 = 0.6*f1t + rnormal()
sem (F1 -> x1@1 x2 x3 x4@0) (y1 <- F1)
estat teffects
matrix TP3 = r(b_pclass)
scalar p9_teff_ok = (colsof(TP3) == 4) & (TP3[1,1] == 2) & (TP3[1,4] == 2)
estat mindices, min(0)
matrix MP3 = r(mindices)
matrix PCP3 = r(mindices_pclass)
local rp3 : rowfullnames MP3
scalar p9_mi_x4_pc = PCP3[1,1]
scalar p9_mi_x4_mi = MP3[1,1]
scalar p9_mi_x4_ep = MP3[1,4]
scalar p9_mi_c_pc  = PCP3[1,4]
capture estat residuals, format(x1-x4)
local r_rng = _rc
capture estat residuals, format(_n)
local r_n = _rc
capture estat residuals, format(_N)
local r_N = _rc
capture estat residuals, format(_pi)
local r_pi = _rc
capture estat residuals, format(_cons)
local r_cons = _rc
scalar p9_resfmt_ok = (`r_rng' == 0) & (`r_n' == 0) & (`r_N' == 0) & (`r_pi' == 0) & (`r_cons' == 0)

* 10. R2 closures (live StataNow/SE 19.5 verified):
*     (a) P1-2 Repro A: cross-block @a (scoef + scons + serrvar) -> e(Cns) anchors to y1:_cons
clear
set seed 20261111
set obs 180
gen double w1 = rnormal() + 0.3
gen double w2 = 0.35*w1 + rnormal() - 0.2
gen double y1 = 0.4 + 0.5*w1 + 0.4*w2 + rnormal()
gen double y2 = -0.1 + 0.55*y1 + 0.3*w2 + rnormal()
sem (y1 <- w1@a _cons@a) (y2 <- y1 w2), var(e.y1@a)
matrix CA = e(Cns)
* b cols: 1=y1:w1, 2=y1:_cons, 3=y2:y1, 4=y2:w2, 5=y2:_cons, 6=/var(e.y1), 7=/var(e.y2)
* Stata RAM order: r1: y1:w1 - y1:_cons = 0; r2: /var(e.y1) - y1:_cons = 0
scalar p10_cns_a_ok = (rowsof(CA) == 2) & (colsof(CA) == 8) ///
    & (CA[1,1] == 1) & (CA[1,2] == -1) & (CA[1,6] == 0) & (CA[1,8] == 0) ///
    & (CA[2,1] == 0) & (CA[2,2] == -1) & (CA[2,6] == 1) & (CA[2,8] == 0)
estat mindices, min(0)
matrix MA = r(mindices)
local ra_r = rowsof(MA)
local ra_eq : roweq MA
local ra_nm : rownames MA
local idx_cons = 0
local idx_var  = 0
forvalues i = 1/`ra_r' {
    local eqi : word `i' of `ra_eq'
    local nmi : word `i' of `ra_nm'
    if (`"`eqi'"' == "y1") & (`"`nmi'"' == "_cons") local idx_cons = `i'
    if (`"`eqi'"' == "/")  & (`"`nmi'"' == "var(e.y1)") local idx_var = `i'
}
scalar p10_a_cons_df = MA[`idx_cons',2]
scalar p10_a_cons_mi = MA[`idx_cons',1]
scalar p10_a_cons_ep = MA[`idx_cons',4]
scalar p10_a_cons_se = MA[`idx_cons',5]
scalar p10_a_var_df  = MA[`idx_var',2]
scalar p10_a_var_mi  = MA[`idx_var',1]
scalar p10_a_var_ep  = MA[`idx_var',4]
scalar p10_a_var_se  = MA[`idx_var',5]

*     (b) P2-2: Live estat teffects option grammar
sem (y1 <- w1@0.5) (y2 <- y1 w1)
capture estat teffects, cnsreport
local t1 = _rc
capture estat teffects, cnsr
local t2 = _rc
capture estat teffects, cns
local t3 = _rc
capture estat teffects, cnsreport cnsreport
local t4 = _rc
capture estat teffects, nocnsreport
local t5 = _rc
capture estat teffects, nocnsr
local t6 = _rc
capture estat teffects, nocns
local t7 = _rc
capture estat teffects, nocnsreport nocnsreport
local t8 = _rc
capture estat teffects, cnsreport nocnsreport
local t9 = _rc
capture estat teffects, nofvlabel
local t10 = _rc
capture estat teffects, nofvlab
local t11 = _rc
capture estat teffects, nofvla
local t12 = _rc
capture estat teffects, nofvlabel nofvlabel
local t13 = _rc
capture estat teffects, fvlabel
local t14 = _rc
capture estat teffects, fvlab
local t15 = _rc
capture estat teffects, fvla
local t16 = _rc
capture estat teffects, fvlabel fvlabel
local t17 = _rc
capture estat teffects, fvlabel nofvlabel
local t18 = _rc
capture estat teffects, fvwrap()
local t19 = _rc
capture estat teffects, fvwrap(+5)
local t20 = _rc
capture estat teffects, fvwrap(5.0)
local t21 = _rc
capture estat teffects, fvwrap(5.5)
local t22 = _rc
capture estat teffects, fvwrap(5) fvwrap(10)
local t23 = _rc
capture estat teffects, fvwrap() fvwrap(5)
local t24 = _rc
capture estat teffects, fvwrap(5) fvwrap()
local t25 = _rc
capture estat teffects, fvwrapon()
local t26 = _rc
capture estat teffects, fvwrapon(wo)
local t27 = _rc
capture estat teffects, fvwrapon(wi)
local t28 = _rc
capture estat teffects, fvwrapon(w)
local t29 = _rc
capture estat teffects, fvwrapon(word) fvwrapon(width)
local t30 = _rc
capture estat teffects, fvwrapon() fvwrapon(word)
local t31 = _rc
capture estat teffects, fvwrapon(word) fvwrapon()
local t32 = _rc
capture estat teffects, level(+95)
local t33 = _rc
capture estat teffects, level(+95.5)
local t34 = _rc
capture estat teffects, level(95) level(95)
local t35 = _rc
capture estat teffects, level(95) level(90)
local t36 = _rc
capture estat teffects, level(90) level(90)
local t37 = _rc
capture estat teffects, level(90) level(95)
local t38 = _rc
scalar p10_teff_opts_ok = (`t1'==0) & (`t2'==0) & (`t3'==198) & (`t4'==0) & (`t5'==0) & (`t6'==0) ///
    & (`t7'==198) & (`t8'==198) & (`t9'==198) & (`t10'==0) & (`t11'==0) & (`t12'==198) & (`t13'==0) ///
    & (`t14'==0) & (`t15'==0) & (`t16'==198) & (`t17'==198) & (`t18'==198) & (`t19'==0) & (`t20'==0) ///
    & (`t21'==0) & (`t22'==198) & (`t23'==198) & (`t24'==198) & (`t25'==0) & (`t26'==0) & (`t27'==0) ///
    & (`t28'==0) & (`t29'==198) & (`t30'==198) & (`t31'==198) & (`t32'==0) & (`t33'==0) & (`t34'==0) ///
    & (`t35'==0) & (`t36'==198) & (`t37'==198) & (`t38'==0)

*     (c) P3-2: Live estat residuals, format(...) edge cases
capture estat residuals, format(w*)
local f1 = _rc
capture estat residuals, format(w?)
local f2 = _rc
capture estat residuals, format(_rc)
local f3 = _rc
capture estat residuals, format(%9.3f w1)
local f4 = _rc
capture estat residuals, format(w1 %9.3f)
local f5 = _rc
capture estat residuals, format(%9.3f %8.2f)
local f6 = _rc
capture estat residuals, format(%bad w1)
local f7 = _rc
capture estat residuals, format(w1 %bad)
local f8 = _rc
capture estat residuals, format(%9.3f bogus)
local f9 = _rc
capture estat residuals, format(bogus %bad)
local f10 = _rc
capture estat residuals, format(%bad bogus)
local f11 = _rc
capture estat residuals, format(w1-y2)
local f12 = _rc
capture estat residuals, format(y2-w1)
local f13 = _rc
capture estat residuals, format(123)
local f14 = _rc
capture estat residuals, format(w1 123)
local f15 = _rc
capture estat residuals, format(%9.3f 123)
local f16 = _rc
scalar p10_resfmt_r2_ok = (`f1'==111) & (`f2'==198) & (`f3'==0) & (`f4'==0) & (`f5'==0) & (`f6'==0) ///
    & (`f7'==120) & (`f8'==120) & (`f9'==111) & (`f10'==111) & (`f11'==120) & (`f12'==0) & (`f13'==0) ///
    & (`f14'==0) & (`f15'==0) & (`f16'==0)

*     (d) P3-1: Live estat mindices option & error-precedence edge cases
capture estat mindices, showpclass(all all)
local m1 = _rc
capture estat mindices, showpclass(all scoef)
local m2 = _rc
capture estat mindices, showpclass(scoef scoef)
local m3 = _rc
capture estat mindices, showpclass(scoe scoef)
local m4 = _rc
capture estat mindices, showpclass(none) minchi2(-1)
local m5 = _rc
capture estat mindices, showpclass(none) bogus
local m6 = _rc
capture estat mindices, minchi2(+5)
local m7 = _rc
capture estat mindices, minchi2(1 2)
local m8 = _rc
capture estat mindices, minchi2(1, 2)
local m9 = _rc
capture estat mindices, minchi2(1/2)
local m10 = _rc
capture estat mindices, minchi2(-1 2)
local m11 = _rc
capture estat mindices, minchi2(1 -2)
local m12 = _rc
capture estat mindices, minchi2(abc 2)
local m13 = _rc
capture estat mindices, minchi2(. 1)
local m14 = _rc
capture estat mindices, minchi2(0), showpclass(all)
local m15 = _rc
sem (y1 <- w1) (y2 <- y1 w2), vce(sbentler)
capture estat mindices w1
local m16 = _rc
capture estat mindices, bogus
local m17 = _rc
capture estat mindices, minchi2(-1)
local m18 = _rc
capture estat mindices, showpclass(none)
local m19 = _rc
scalar p10_mi_prec_ok = (`m1'==198) & (`m2'==0) & (`m3'==198) & (`m4'==198) & (`m5'==125) & (`m6'==198) ///
    & (`m7'==0) & (`m8'==123) & (`m9'==123) & (`m10'==123) & (`m11'==125) & (`m12'==125) ///
    & (`m13'==121) & (`m14'==127) & (`m15'==198) & (`m16'==322) & (`m17'==322) & (`m18'==322) & (`m19'==322)

*     (e) P2-1: All-parameters-fixed sem (d0 == 0 -> r(3200))
sem (y1 <- w1@0.2 _cons@0.1), var(e.y1@1.5)
capture estat mindices, min(0)
local d1 = _rc
capture estat mindices, showpclass(none)
local d2 = _rc
capture estat mindices, minchi2(-1)
local d3 = _rc
capture estat mindices, bogus
local d4 = _rc
capture estat mindices w1
local d5 = _rc
sem (y1 <- w1@0.2 _cons@0.1), var(e.y1@1.5) noxconditional
capture estat mindices, min(0)
local d6 = _rc
sem (y1 <- w1@0.2 _cons@0.1), var(e.y1@1.5 w1@1) mean(w1@0) noxconditional
capture estat mindices, min(0)
local d7 = _rc
sem (y1 <- w1@0.2 _cons@0.1), var(e.y1@1.5) vce(robust)
capture estat mindices, min(0)
local d8 = _rc
scalar p10_d0_ok = (`d1'==3200) & (`d2'==3200) & (`d3'==125) & (`d4'==198) & (`d5'==101) ///
    & (`d6'==0) & (`d7'==3200) & (`d8'==3200)
"#;

    let keys = scalars(
        "p1_ng p1_nobs_ok p1_def_rows p1_def_stripes_ok \
         p1_def_mi1 p1_def_df1 p1_def_p1 p1_def_ep1 p1_def_se1 p1_def_pc1 \
         p1_m0_ok p1_m0_r1_mi p1_m0_r1_ep p1_m0_r1_se p1_m0_r3_mi p1_m0_r3_p p1_m0_r3_ep p1_m0_r3_se \
         p1_m0_r6_mi p1_m0_r6_ep p1_m0_r11_mi p1_m0_r11_ep p1_m0_r11_se p1_m0_r11_pc p1_m0_r13_mi p1_m0_r13_se \
         p1_zero_ok p1_empty_ok p2_show_ok p3_sat_ok \
         p4_nx_ok p4_mean_mi p4_mean_ep p4_mean_se p4_var_mi p4_var_ep p4_var_se p4_cov_mi p4_cov_ep p4_cov_se \
         p5_nm_ok p5_nm_mi1 p5_nm_ep1 p5_nm_se4 \
         p5_nc_ok p5_nc_c1_mi p5_nc_c1_ep p5_nc_c1_se p5_nc_c2_mi p5_nc_c2_ep p5_nc_b1_mi p5_nc_b1_ep \
         p6_c1_w1_mi p6_c1_w1_ep p6_c1_w2_mi p6_c1_w2_ep p6_c1_a1_mi p6_c1_a1_ep p6_c1_a2_mi p6_c1_a2_ep \
         p6_c1_ve_mi p6_c1_ve_ep p6_c1_ve_se p6_c1_ve_pc \
         p6_c3_w1_mi p6_c3_w1_df p6_c3_w1_ep p6_c3_w2_mi p6_c3_w2_df p6_c3_w2_ep \
         p6_c3_w3_mi p6_c3_w3_df p6_c3_w3_p p6_c3_w3_ep p6_c3_w3_se \
         p7_restore_ok \
         p8_sc_mi1 p8_sc_ep1 p8_sc_se1 p8_sc_mi2 p8_sc_ep2 p8_sc_se2 p8_sc_mi4 p8_sc_se4 \
         p9_teff_ok p9_mi_x4_pc p9_mi_x4_mi p9_mi_x4_ep p9_mi_c_pc p9_resfmt_ok \
         p10_cns_a_ok p10_a_cons_df p10_a_cons_mi p10_a_cons_ep p10_a_cons_se \
         p10_a_var_df p10_a_var_mi p10_a_var_ep p10_a_var_se \
         p10_teff_opts_ok p10_resfmt_r2_ok p10_mi_prec_ok p10_d0_ok",
    );

    let case = DiffCase::new("wave2c_m19_sem_estat_mindices_core_options_cns", script)
        .require_scalars(keys)
        .tolerances(1e-4, 1e-4);
    run(&case);
}

#[test]
fn wave2c_m19_sem_estat_mindices_latent_vce_weights_mlmv_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 202619
set obs 200
gen double w1 = rnormal() + 0.3
gen double w2 = 0.25*w1 + rnormal() - 0.2
gen double F1t = rnormal()
gen double F2t = 0.45*F1t + 0.3*w1 + rnormal()
gen double x1 = 1.0*F1t + rnormal()
gen double x2 = 0.85*F1t + 0.25*F2t + rnormal()
gen double x3 = 0.9*F1t + rnormal()
gen double m1 = 1.0*F2t + rnormal()
gen double m2 = 0.75*F2t + rnormal()
gen double m3 = 0.8*F2t + rnormal()
gen double y1 = 0.5*F2t + 0.25*w1 + rnormal()
gen double y2 = 0.4*y1 + 0.3*w2 + 0.2*w1 + rnormal()

* 1. Pure 2-factor CFA (vce(oim)): only lx cross-loadings & merrcov, unidentified excluded
sem (F1 -> x1 x2 x3) (F2 -> m1 m2 m3), vce(oim)
estat mindices, min(0)
matrix MCFA1 = r(mindices)
matrix PCCFA1 = r(mindices_pclass)
local rcfa1 : rowfullnames MCFA1
scalar q1_cfa_rows = rowsof(MCFA1)
scalar q1_cfa_no_meas_path = (strpos(`"`rcfa1'"', "x1:x2") == 0) & (strpos(`"`rcfa1'"', "x1:F1") == 0)
scalar q1_cfa_r1_mi = MCFA1[1,1]
scalar q1_cfa_r1_ep = MCFA1[1,4]
scalar q1_cfa_r1_se = MCFA1[1,5]
scalar q1_cfa_r1_pc = PCCFA1[1,1]
scalar q1_cfa_r2_mi = MCFA1[2,1]
scalar q1_cfa_r2_se = MCFA1[2,5]
scalar q1_cfa_c1_mi = MCFA1[7,1]
scalar q1_cfa_c1_se = MCFA1[7,5]
scalar q1_cfa_c1_pc = PCCFA1[1,7]

* CFA with fixed var(F1@1) var(e.x1@0.8) cov(F1*F2@0) -> x1:F1, /var(F1), /var(e.x1), /cov(F1,F2) identified!
sem (F1 -> x1@1 x2 x3) (F2 -> m1@1 m2 m3), var(F1@1 e.x1@0.8) cov(F1*F2@0)
estat mindices, min(0)
matrix MCFAF = r(mindices)
matrix PCCFAF = r(mindices_pclass)
scalar q1_cfaf_rows = rowsof(MCFAF)
scalar q1_cfaf_x1f1_mi = MCFAF[1,1]
scalar q1_cfaf_x1f1_ep = MCFAF[1,4]
scalar q1_cfaf_last_mi = MCFAF[rowsof(MCFAF),1]
scalar q1_cfaf_last_se = MCFAF[rowsof(MCFAF),5]
scalar q1_cfaf_last_pc = PCCFAF[1,rowsof(MCFAF)]

* Zero-variance var(F1@0) with fixed loadings -> Standard:EPC is missing `.` on /var(F1)!
sem (F1 -> x1@1 x2@0.8 x3@0.9), var(F1@0)
estat mindices, min(0)
matrix MZF = r(mindices)
scalar q1_zf_mi = MZF[1,1]
scalar q1_zf_ep = MZF[1,4]
scalar q1_zf_se_miss = missing(MZF[1,5])

* 2. Full mixed topology covering ALL 9 pclass codes (1..=9) & exact Stata row ordering!
sem (F1 -> x1 x2 x3) (F2 -> m1 m2 m3) (F2 <- F1 w1) (y1 <- F2 w1) (y2 <- y1 w2) ///
    , means(w1@0 w2@0) var(w1@1 w2@1 e.y1@1 e.x1@1) cov(w1*w2@0 e.y1*e.y2@0 e.x1*e.x2@0 e.y1*e.x1@0) nocons
estat mindices, min(0)
matrix MMIX = r(mindices)
matrix PCMIX = r(mindices_pclass)
local rmix : rowfullnames MMIX
scalar q2_mix_rows = rowsof(MMIX)
* Check presence & pclass across all 9 classes
local seen1 = 0
local seen2 = 0
local seen3 = 0
local seen4 = 0
local seen5 = 0
local seen6 = 0
local seen7 = 0
local seen8 = 0
local seen9 = 0
forvalues i = 1/`=rowsof(MMIX)' {
    local pc = PCMIX[1,`i']
    if `pc' == 1 local seen1 = 1
    if `pc' == 2 local seen2 = 1
    if `pc' == 3 local seen3 = 1
    if `pc' == 4 local seen4 = 1
    if `pc' == 5 local seen5 = 1
    if `pc' == 6 local seen6 = 1
    if `pc' == 7 local seen7 = 1
    if `pc' == 8 local seen8 = 1
    if `pc' == 9 local seen9 = 1
}
scalar q2_all9_ok = (`seen1' & `seen2' & `seen3' & `seen4' & `seen5' & `seen6' & `seen7' & `seen8' & `seen9')
* Spot-check rows across blocks: y1:x1 (1, pc=1), F2:_cons (30, pc=3), x1:_cons (41, pc=4), /mean(F1) (99, pc=8), /var(e.x1) (100, pc=6), /var(e.y1) (101, pc=5), /var(w1) (102, pc=9), /cov(e.x1,e.y1) (109, pc=7), /cov(w1,w2) (140, pc=9)
local rmix_eq : roweq MMIX
local rmix_nm : rownames MMIX
local e1 : word 1 of `rmix_eq'
local n1 : word 1 of `rmix_nm'
local e30 : word 30 of `rmix_eq'
local n30 : word 30 of `rmix_nm'
local e41 : word 41 of `rmix_eq'
local n41 : word 41 of `rmix_nm'
local e99 : word 99 of `rmix_eq'
local n99 : word 99 of `rmix_nm'
local e100 : word 100 of `rmix_eq'
local n100 : word 100 of `rmix_nm'
local e101 : word 101 of `rmix_eq'
local n101 : word 101 of `rmix_nm'
local e102 : word 102 of `rmix_eq'
local n102 : word 102 of `rmix_nm'
local e109 : word 109 of `rmix_eq'
local n109 : word 109 of `rmix_nm'
local e140 : word 140 of `rmix_eq'
local n140 : word 140 of `rmix_nm'
scalar q2_order_ok = (`"`e1':`n1'"' == "y1:x1") & (`"`e30':`n30'"' == "F2:_cons") & (`"`e41':`n41'"' == "x1:_cons") ///
    & (`"`e99'"' == "/") & (`"`n99'"' == "mean(F1)") & (`"`e100'"' == "/") & (`"`n100'"' == "var(e.x1)") ///
    & (`"`e101'"' == "/") & (`"`n101'"' == "var(e.y1)") & (`"`e102'"' == "/") & (`"`n102'"' == "var(w1)") ///
    & (`"`e109'"' == "/") & (`"`n109'"' == "cov(e.x1,e.y1)") & (`"`e140'"' == "/") & (`"`n140'"' == "cov(w1,w2)")
scalar q2_r30_mi = MMIX[30,1]
scalar q2_r30_se = MMIX[30,5]
scalar q2_r99_mi = MMIX[99,1]
scalar q2_r99_se = MMIX[99,5]
scalar q2_r109_mi = MMIX[109,1]
scalar q2_r109_se = MMIX[109,5]
scalar q2_r140_mi = MMIX[140,1]
scalar q2_r140_se = MMIX[140,5]

* Check showpclass on smerrcov, mcons, meanex, covex
estat mindices, min(0) showp(smer)
scalar q2_smer_rows = rowsof(r(mindices))
estat mindices, min(0) showp(mcon)
scalar q2_mcon_rows = rowsof(r(mindices))
estat mindices, min(0) showp(mean)
scalar q2_mean_rows = rowsof(r(mindices))
estat mindices, min(0) showp(cov)
scalar q2_cov_rows  = rowsof(r(mindices))

* 3. MIMIC, nocapslatent, and non-recursive feedback cycle
sem (f1 -> x1 x2 x3) (f1 <- w1 w2), nocapslatent latent(f1)
estat mindices, min(0)
matrix MMIM = r(mindices)
scalar q3_mim_rows = rowsof(MMIM)
scalar q3_mim_mi1  = MMIM[1,1]
scalar q3_mim_ep1  = MMIM[1,4]

sem (y1 <- y2 w1) (y2 <- y1 w2)
estat mindices, min(0)
matrix MNR = r(mindices)
scalar q3_nr_rows = rowsof(MNR)
scalar q3_nr_mi1  = MNR[1,1]
scalar q3_nr_ep1  = MNR[1,4]

* 4. VCEs & weights: robust, cluster, 3-way @a robust (df=2!), fw, iw, pw (xcond/noxcond/cluster)
clear
set seed 4242
set obs 150
gen double w1 = rnormal()
gen double w2 = 0.25*w1 + rnormal()
gen double w3 = -0.2*w1 + 0.2*w2 + rnormal()
gen double y1 = 0.5*w1 + 0.35*w2 + rnormal()
gen double y2 = 0.45*y1 + 0.25*w2 + rnormal()
gen double y3 = 0.4*y2 + 0.2*w3 + rnormal()
gen int fw = mod(_n, 4) + 1
gen double iw = fw * 1.25
gen double pw = fw * 1.5
gen int cl = mod(_n, 15) + 1

sem (y1 <- w1) (y2 <- y1 w2), vce(robust)
estat mindices, min(0)
matrix MROB = r(mindices)
scalar q4_rob_mi1 = MROB[1,1]
scalar q4_rob_ep1 = MROB[1,4]
scalar q4_rob_mi2 = MROB[2,1]
scalar q4_rob_mi4 = MROB[4,1]

sem (y1 <- w1) (y2 <- y1 w2), vce(cluster cl)
estat mindices, min(0)
matrix MCL = r(mindices)
scalar q4_cl_mi1 = MCL[1,1]
scalar q4_cl_ep1 = MCL[1,4]
scalar q4_cl_mi2 = MCL[2,1]

* 3-way @a equality constraint under vce(robust) (df=1 and df=2!)
sem (y1 <- w1@a w2@a w3@a) (y2 <- y1 w2) (y3 <- y2 w3), vce(robust)
estat mindices, min(0)
matrix MC3R = r(mindices)
scalar q4_c3r_w1_mi = MC3R[3,1]
scalar q4_c3r_w1_ep = MC3R[3,4]
scalar q4_c3r_w3_mi = MC3R[5,1]
scalar q4_c3r_w3_df = MC3R[5,2]
scalar q4_c3r_w3_ep = MC3R[5,4]

sem (y1 <- w1) (y2 <- y1 w2) [fw=fw]
estat mindices, min(0)
matrix MFW = r(mindices)
scalar q4_fw_mi1 = MFW[1,1]
scalar q4_fw_ep1 = MFW[1,4]

sem (y1 <- w1) (y2 <- y1 w2) [iw=iw]
estat mindices, min(0)
matrix MIW = r(mindices)
scalar q4_iw_mi1 = MIW[1,1]
scalar q4_iw_ep1 = MIW[1,4]
scalar q4_iw_mi2 = MIW[2,1]
scalar q4_iw_wsum = el(e(wsum),1,1)
scalar q4_iw_rnobs = el(r(nobs),1,1)
* Verify [iw] OIM uses e(wsum) and survives weight mutation & clear+restore!
estimates store m_q4_iw
replace iw = iw * 10
estat mindices, min(0)
matrix MIW_MUT = r(mindices)
scalar q4_iw_mut_ok = (abs(MIW_MUT[2,1] - MIW[2,1]) < 1e-10) & (el(r(nobs),1,1) == 150)
replace iw = iw / 10

sem (y1 <- w1) (y2 <- y1 w2) [pw=pw]
estat mindices, min(0)
matrix MPW = r(mindices)
scalar q4_pw_mi1 = MPW[1,1]
scalar q4_pw_ep1 = MPW[1,4]
scalar q4_pw_mi2 = MPW[2,1]

sem (y1 <- w1) (y2 <- y1 w2) [pw=pw], noxconditional
estat mindices, min(0)
matrix MPWNX = r(mindices)
scalar q4_pwnx_mi1 = MPWNX[1,1]
scalar q4_pwnx_ep1 = MPWNX[1,4]

sem (y1 <- w1) (y2 <- y1 w2) [pw=pw], vce(cluster cl)
estat mindices, min(0)
matrix MPWCL = r(mindices)
scalar q4_pwcl_mi1 = MPWCL[1,1]
scalar q4_pwcl_ep1 = MPWCL[1,4]

* 5. method(mlmv) with non-monotone missingness: oim, robust, cluster, fw, pw
replace y1 = . in 1/20
replace w2 = . in 21/35

sem (y1 <- w1) (y2 <- y1 w2), method(mlmv) vce(oim) noxconditional
estat mindices, min(0)
matrix MMO = r(mindices)
scalar q5_oim_mi1 = MMO[1,1]
scalar q5_oim_ep1 = MMO[1,4]
scalar q5_oim_mi2 = MMO[2,1]
scalar q5_oim_se4 = MMO[4,5]

sem (y1 <- w1) (y2 <- y1 w2), method(mlmv) vce(robust) noxconditional
estat mindices, min(0)
matrix MMR = r(mindices)
scalar q5_rob_mi1 = MMR[1,1]
scalar q5_rob_ep1 = MMR[1,4]
scalar q5_rob_mi2 = MMR[2,1]

sem (y1 <- w1) (y2 <- y1 w2), method(mlmv) vce(cluster cl) noxconditional
estat mindices, min(0)
matrix MMCL = r(mindices)
scalar q5_cl_mi1 = MMCL[1,1]
scalar q5_cl_mi2 = MMCL[2,1]

sem (y1 <- w1) (y2 <- y1 w2) [fw=fw], method(mlmv) noxconditional
estat mindices, min(0)
matrix MMFW = r(mindices)
scalar q5_fw_mi1 = MMFW[1,1]
scalar q5_fw_ep1 = MMFW[1,4]

sem (y1 <- w1) (y2 <- y1 w2) [pw=pw], method(mlmv) noxconditional
estat mindices, min(0)
matrix MMPW = r(mindices)
scalar q5_pw_mi1 = MMPW[1,1]
scalar q5_pw_ep1 = MMPW[1,4]

* 6. R2 P1-1 ([iw] large-MI reproducer + clear+restore) & P1-2 (Repro B mixed measurement+structural e(Cns) & MI)
clear
estimates restore m_q4_iw
estat mindices, min(0)
matrix MIW_RST = r(mindices)
scalar q6_iw_rst_mi2 = MIW_RST[2,1]
scalar q6_iw_rst_nobs = el(r(nobs),1,1)

clear
set seed 20261221
set obs 220
gen double w1 = rnormal()
gen double w2 = rnormal()
gen double f1 = rnormal()
gen double f2 = 0.5*f1 + 0.3*w1 + rnormal()
gen double x1 = f1 + rnormal()
gen double x2 = 0.8*f1 + rnormal()
gen double x3 = 0.7*f1 + rnormal()
gen double m1 = f2 + rnormal()
gen double m2 = 0.8*f2 + rnormal()
gen double m3 = 0.7*f2 + rnormal()
gen double y1 = 0.6*f2 + 0.3*w1 + rnormal()
gen double y2 = 0.5*y1 + 0.4*w2 + rnormal()
gen double iw_big = (mod(_n, 4) + 1) * 2.3
sem (y1 <- w1) (y2 <- y1 w2) [iw=iw_big], vce(oim)
estat mindices, min(0)
matrix MIWB = r(mindices)
scalar q6_iwb_wsum = el(e(wsum),1,1)
scalar q6_iwb_nobs = el(r(nobs),1,1)
scalar q6_iwb_mi1  = MIWB[1,1]
scalar q6_iwb_mi2  = MIWB[2,1]
scalar q6_iwb_ep2  = MIWB[2,4]

* Repro B: mixed measurement + structural @a / @b / @c + fixed var/mean + nocons
sem (F1 -> x1 x2@b x3@a) (F2 -> m1 m2@b m3@a) (F2 <- F1@a w1) (y1 <- F2 w1@b) (y2 <- y1 w2), ///
    means(w1@0) var(w1@1 e.y1@c e.x1@c) nocons
matrix CB = e(Cns)
* Verify Stata's RAM-order e(Cns) anchors (@b -> y1:w1 col 2, @a -> F2:F1 col 8, @c -> /var(e.y1) col 29)
scalar q6_cns_b_ok = (rowsof(CB) == 17) & (CB[1,15] == 1) & (CB[1,38] == 1) ///
    & (CB[2,17] == 1) & (CB[2,2] == -1) & (CB[3,19] == 1) & (CB[3,8] == -1) ///
    & (CB[4,9] == 1) & (CB[4,38] == 1) & (CB[5,11] == 1) & (CB[5,2] == -1) ///
    & (CB[6,13] == 1) & (CB[6,8] == -1) & (CB[7,23] == 1) & (CB[7,29] == -1) ///
    & (CB[8,32] == 1) & (CB[8,38] == 1) & (CB[17,21] == 1) & (CB[17,38] == 0)
estat mindices, min(0)
matrix MB = r(mindices)
local rb_r = rowsof(MB)
local rb_eq : roweq MB
local rb_nm : rownames MB
local iy1w1 = 0
local im2f2 = 0
local if2f1 = 0
local im3f2 = 0
forvalues i = 1/`rb_r' {
    local eqi : word `i' of `rb_eq'
    local nmi : word `i' of `rb_nm'
    if (`"`eqi'"' == "y1") & (`"`nmi'"' == "w1") local iy1w1 = `i'
    if (`"`eqi'"' == "m2") & (`"`nmi'"' == "F2") local im2f2 = `i'
    if (`"`eqi'"' == "F2") & (`"`nmi'"' == "F1") local if2f1 = `i'
    if (`"`eqi'"' == "m3") & (`"`nmi'"' == "F2") local im3f2 = `i'
}
scalar q6_b_y1w1_df = MB[`iy1w1',2]
scalar q6_b_y1w1_mi = MB[`iy1w1',1]
scalar q6_b_y1w1_ep = MB[`iy1w1',4]
scalar q6_b_m2f2_df = MB[`im2f2',2]
scalar q6_b_m2f2_mi = MB[`im2f2',1]
scalar q6_b_f2f1_df = MB[`if2f1',2]
scalar q6_b_f2f1_mi = MB[`if2f1',1]
scalar q6_b_m3f2_df = MB[`im3f2',2]
scalar q6_b_m3f2_mi = MB[`im3f2',1]
"#;

    let keys = scalars(
        "q1_cfa_rows q1_cfa_no_meas_path q1_cfa_r1_mi q1_cfa_r1_ep q1_cfa_r1_se q1_cfa_r1_pc \
         q1_cfa_r2_mi q1_cfa_r2_se q1_cfa_c1_mi q1_cfa_c1_se q1_cfa_c1_pc \
         q1_cfaf_rows q1_cfaf_x1f1_mi q1_cfaf_x1f1_ep q1_cfaf_last_mi q1_cfaf_last_se q1_cfaf_last_pc \
         q1_zf_mi q1_zf_ep q1_zf_se_miss \
         q2_mix_rows q2_all9_ok q2_order_ok \
         q2_r30_mi q2_r30_se q2_r99_mi q2_r99_se q2_r109_mi q2_r109_se q2_r140_mi q2_r140_se \
         q2_smer_rows q2_mcon_rows q2_mean_rows q2_cov_rows \
         q3_mim_rows q3_mim_mi1 q3_mim_ep1 q3_nr_rows q3_nr_mi1 q3_nr_ep1 \
         q4_rob_mi1 q4_rob_ep1 q4_rob_mi2 q4_rob_mi4 \
         q4_cl_mi1 q4_cl_ep1 q4_cl_mi2 \
         q4_c3r_w1_mi q4_c3r_w1_ep q4_c3r_w3_mi q4_c3r_w3_df q4_c3r_w3_ep \
         q4_fw_mi1 q4_fw_ep1 q4_iw_mi1 q4_iw_ep1 q4_iw_mi2 q4_iw_wsum q4_iw_rnobs q4_iw_mut_ok \
         q4_pw_mi1 q4_pw_ep1 q4_pw_mi2 q4_pwnx_mi1 q4_pwnx_ep1 q4_pwcl_mi1 q4_pwcl_ep1 \
         q5_oim_mi1 q5_oim_ep1 q5_oim_mi2 q5_oim_se4 \
         q5_rob_mi1 q5_rob_ep1 q5_rob_mi2 \
         q5_cl_mi1 q5_cl_mi2 q5_fw_mi1 q5_fw_ep1 q5_pw_mi1 q5_pw_ep1 \
         q6_iw_rst_mi2 q6_iw_rst_nobs q6_iwb_wsum q6_iwb_nobs q6_iwb_mi1 q6_iwb_mi2 q6_iwb_ep2 \
         q6_cns_b_ok q6_b_y1w1_df q6_b_y1w1_mi q6_b_y1w1_ep q6_b_m2f2_df q6_b_m2f2_mi \
         q6_b_f2f1_df q6_b_f2f1_mi q6_b_m3f2_df q6_b_m3f2_mi",
    );

    let case = DiffCase::new(
        "wave2c_m19_sem_estat_mindices_latent_vce_weights_mlmv",
        script,
    )
    .require_scalars(keys)
    .tolerances(1e-4, 1e-4);
    run(&case);
}

#[test]
fn wave2c_m19_estat_mindices_and_m18_p3_unit() {
    let mut s = StataSession::new(std::env::temp_dir());
    let rc_of = |sess: &mut StataSession, cmd: &str| -> i32 {
        match sess.run_script(cmd) {
            Ok(_) => 0,
            Err(e) => e.rc(),
        }
    };

    // r(301) before estimation
    assert_eq!(rc_of(&mut s, "estat mindices"), 301);

    s.run_script(
        r#"
clear
set seed 101
set obs 80
gen double w1 = rnormal()
gen double w2 = 0.3*w1 + rnormal()
gen double y1 = 0.5*w1 + 0.3*w2 + rnormal()
gen double y2 = 0.4*y1 + 0.2*w2 + rnormal()
gen int cl = mod(_n, 8) + 1
gen double pw = mod(_n, 3) + 1
regress y1 w1 w2
"#,
    )
    .unwrap();

    // Non-SEM -> r(321), taking precedence over positional args and bad options
    for cmd in [
        "estat mindices",
        "estat mi",
        "estat mindices w1",
        "estat mindices, bogus",
    ] {
        assert_eq!(rc_of(&mut s, cmd), 321, "expected r(321) for `{cmd}`");
    }

    s.run_script("sem (y1 <- w1) (y2 <- y1 w2)").unwrap();

    // Case-sensitivity and under-abbreviation -> r(321)
    for cmd in ["estat m", "estat MI", "estat Mindices", "estat mindices2"] {
        assert_eq!(rc_of(&mut s, cmd), 321, "expected r(321) for `{cmd}`");
    }

    // Positional / if / in -> r(101)
    for cmd in [
        "estat mindices w1",
        "estat mindices if w1 > 0",
        "estat mindices in 1/20",
    ] {
        assert_eq!(rc_of(&mut s, cmd), 101, "expected r(101) for `{cmd}`");
    }

    // minchi2(#) error codes: r(121), r(123), r(125), r(127)
    assert_eq!(rc_of(&mut s, "estat mindices, minchi2(abc)"), 121);
    assert_eq!(rc_of(&mut s, "estat mindices, minchi2(NaN)"), 121);
    assert_eq!(rc_of(&mut s, "estat mindices, minchi2(-1)"), 125);
    assert_eq!(rc_of(&mut s, "estat mindices, minchi2(-0.001)"), 125);
    assert_eq!(rc_of(&mut s, "estat mindices, minchi2(.)"), 127);
    assert_eq!(rc_of(&mut s, "estat mindices, minchi2(.a)"), 127);
    assert_eq!(rc_of(&mut s, "estat mindices, minchi2(1 .)"), 127);

    // showpclass(none) -> r(9801), deferred after option loop
    assert_eq!(rc_of(&mut s, "estat mindices, showpclass(none)"), 9801);

    // r(198): bad/under-abbreviated/uppercase/duplicate options & mid/leading commas
    for cmd in [
        "estat mindices, mi(0)",
        "estat mindices, minchi2",
        "estat mindices, minchi2(0) minchi2(1)",
        "estat mindices, show(all)",
        "estat mindices, showpclass",
        "estat mindices, showpclass(all) showpclass(scoef)",
        "estat mindices, showpclass(SCOEF)",
        "estat mindices, showpclass(varex)",
        "estat mindices, showpclass(var)",
        "estat mindices, showpclass(merrcov)",
        "estat mindices, showpclass(none scoef)",
        "estat mindices, showpclass(all none)",
        "estat mindices, showall",
        "estat mindices, format(%9.3f)",
        "estat mindices, detail",
        "estat mindices, compact",
        "estat mindices, standardized",
        "estat mindices,, minchi2(0)",
    ] {
        assert_eq!(rc_of(&mut s, cmd), 198, "expected r(198) for `{cmd}`");
    }

    // vce(opg) and vce(sbentler) -> r(322) taking precedence over args/options; vce(eim) -> rc=0 matching oim
    s.run_script("sem (y1 <- w1) (y2 <- y1 w2), vce(sbentler)")
        .unwrap();
    for cmd in ["estat mindices", "estat mindices w1"] {
        assert_eq!(rc_of(&mut s, cmd), 322, "expected r(322) for `{cmd}`");
    }
    s.run_script("sem (y1 <- w1) (y2 <- y1 w2)").unwrap();
    s.run_script("estat mindices, min(0)").unwrap();
    let mi_oim = s.r_returns().get_matrix("mindices").unwrap().clone();
    s.e_returns_mut().set_macro("vce", "eim");
    assert_eq!(rc_of(&mut s, "estat mindices, min(0)"), 0);
    let mi_eim = s.r_returns().get_matrix("mindices").unwrap().clone();
    assert_eq!(mi_oim.values, mi_eim.values);
    s.e_returns_mut().set_macro("vce", "opg");
    assert_eq!(rc_of(&mut s, "estat mindices, bogus"), 322);

    // Unit checks on estat teffects and estat residuals
    s.run_script("sem (y1 <- w1) (y2 <- y1)").unwrap();
    for bad in [
        "estat teffects, standardized noci",
        "estat teffects, standardized nopvalues",
        "estat teffects, level(1e1)",
        "estat teffects, level(95e0)",
        "estat teffects, fvwrap(-1)",
        "estat teffects, fvwrapon(bogus)",
        "estat teffects, fvwrapon(widths)",
    ] {
        assert_eq!(rc_of(&mut s, bad), 198, "expected r(198) for `{bad}`");
    }
    for ok in [
        "estat teffects, cnsreport cnsreport nofvlabel nofvlabel fvwrap() fvwrapon() level(+95)",
        "estat teffects, nofvlab fvwrap(+5) fvwrapon(wo) nocnsr",
        "estat teffects, fvlabel fvwrap(0) fvwrapon(wi)",
    ] {
        assert_eq!(rc_of(&mut s, ok), 0, "expected rc=0 for `{ok}`");
    }

    // selegend stdout prints "Std. err." header, SE values, and `_se[y2:o.w1]` on no-path row
    s.clear_output();
    s.run_script("estat teffects, selegend").unwrap();
    let sl_out = s.output().to_string();
    assert!(
        sl_out.contains("Std. err.")
            && sl_out.contains("_se[y2:o.w1]")
            && sl_out.contains("_se[y1:w1]"),
        "expected selegend Std. err. header and _se[y2:o.w1] in stdout:\n{sl_out}"
    );
    let vd = s.r_returns().get_matrix("V_direct").expect("r(V_direct)");
    let se_y1_w1 = match vd.values[0] {
        rustata_kernel::session::MatrixCell::Finite(v) => v.sqrt(),
        _ => panic!("expected finite V_direct[1,1]"),
    };
    let se_str = format!("{se_y1_w1:.4}");
    let se_needle = se_str.trim_start_matches('0');
    assert!(
        sl_out.contains(se_needle),
        "expected SE value `{se_needle}` in selegend output:\n{sl_out}"
    );

    // vce(robust), vce(cluster), [pw], and missing-data method(mlmv) require dataset -> r(111) after clear; restore
    s.run_script(
        r#"
sem (y1 <- w1) (y2 <- y1 w2), vce(robust)
estimates store m_rob
sem (y1 <- w1) (y2 <- y1 w2), vce(cluster cl)
estimates store m_cl
sem (y1 <- w1) (y2 <- y1 w2) [pw=pw]
estimates store m_pw
replace y1 = . in 1/10
sem (y1 <- w1) (y2 <- y1 w2), method(mlmv) noxconditional
estimates store m_mlmv
clear
"#,
    )
    .unwrap();
    for est_nm in ["m_rob", "m_cl", "m_pw", "m_mlmv"] {
        s.run_script(&format!("estimates restore {est_nm}"))
            .unwrap();
        for cmd in [
            "estat mindices, min(0)",
            "estat mindices w1",
            "estat mindices, bogus",
            "estat mindices, minchi2(-1)",
            "estat mindices, showpclass(none)",
        ] {
            assert_eq!(
                rc_of(&mut s, cmd),
                111,
                "expected r(111) after clear + restore for {est_nm} on `{cmd}`"
            );
        }
    }
}
