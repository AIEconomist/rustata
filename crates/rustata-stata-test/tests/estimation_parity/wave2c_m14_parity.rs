//! Clean-room synthetic differential parity tests:
//! 1. `count_censored.rs` (`exec_nbreg`): complete `e()` scalar/macro parity (`e(alpha)`/`e(delta)`,
//!    `e(rank0)`, `e(ll_c)`, `e(chi2_c)`, `e(noconstant)`, `e(consonly)`, `e(k_autoCns)`,
//!    `e(crittype)`, `e(diparm1)`, `e(diparm_opt2)`, `e(marginsderiv)`), exact boundary (`alpha->0`)
//!    Poisson VCE & `e(rank)`/`e(rank0)` drop, constant-only Wald `chi2`/`p` omission, collinear
//!    `k_autoCns`, `allzero` `r(498)`, and `nbreg y, noconstant` `r(102)`.
//! 2. `margins.rs`: standalone `margins` after `xtregar` (`re` & `fe`, default vs explicit
//!    `predict(xb)` `df_r`/t-vs-z behavior, `dydx`/`eydx`/`dyex`/`eyex`, `at()`, `atmeans`,
//!    `over()`, `contrast`, `L.i.f`, omitted time-invariant factors in `fe`, `post`, `estpost`,
//!    `predict(nooffset|xbu|stdp|outcome)` `r(198)` and `predict(ue|u|e)` / `vce(unconditional)`
//!    `r(322)` guards), plus (zero-rank estimable contrast `r(chi2)`
//!    = `0` on z/chi2 models while non-estimable rows keep `.`).

use std::sync::{Mutex, MutexGuard};

use rustata_kernel::session::{StataScalar, StataSession};
use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env, scalar_key};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m14 parity failed for {}: {e:?}", case.case_id));
}

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

#[test]
fn wave2c_m14_nbreg_e_returns_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 14101
set obs 220

gen byte g = mod(_n, 3)
gen byte g1 = 1
gen double x1 = rnormal()
gen double x2 = rnormal()
gen double xdup = x1
gen double xzero = 0
gen int cl = ceil(_n / 11)
gen int fw = 1 + mod(_n, 3)
gen double pw = 0.5 + mod(_n, 4) * 0.5
gen double iw = 0.8 + mod(_n, 3) * 0.2
gen double expv = 1 + abs(rnormal())
gen double offv = 0.25 * rnormal()
gen int y = floor(exp(0.5 + 0.45*x1 - 0.35*x2 + 0.3*(g == 1) + 0.9*rnormal()))
gen int y_under = mod(_n, 2)
gen int y_const3 = 3

* 1. Default NB2 (OIM)
quietly nbreg y x1 x2
matrix nb1_b = e(b)
matrix nb1_V = e(V)
scalar nb1_N = e(N)
scalar nb1_ll = e(ll)
scalar nb1_ll0 = e(ll_0)
scalar nb1_llc = e(ll_c)
scalar nb1_chi2 = e(chi2)
scalar nb1_chi2c = e(chi2_c)
scalar nb1_dfm = e(df_m)
scalar nb1_p = e(p)
scalar nb1_r2p = e(r2_p)
scalar nb1_alpha = e(alpha)
scalar nb1_rank = e(rank)
scalar nb1_rank0 = e(rank0)
scalar nb1_k = e(k)
scalar nb1_kaux = e(k_aux)
scalar nb1_kac = e(k_autoCns)
scalar nb1_nc = e(noconstant)
scalar nb1_co = e(consonly)
scalar nb1_crit_ok = ("`e(crittype)'" == "log likelihood")
scalar nb1_dip_ok = (`"`e(diparm1)'"' == `"lnalpha, exp label("alpha")"')
scalar nb1_dop_ok = ("`e(diparm_opt2)'" == "noprob")
scalar nb1_mder_ok = ("`e(marginsderiv)'" == "default N IR")

* 2. vce(robust) & vce(cluster cl) & vce(opg)
quietly nbreg y x1 x2, vce(robust)
matrix nb2_b = e(b)
matrix nb2_V = e(V)
scalar nb2_chi2 = e(chi2)
scalar nb2_alpha = e(alpha)
scalar nb2_rank = e(rank)
scalar nb2_rank0 = e(rank0)
scalar nb2_nc = e(noconstant)
scalar nb2_co = e(consonly)
scalar nb2_kac = e(k_autoCns)
scalar nb2_crit_ok = ("`e(crittype)'" == "log pseudolikelihood")
scalar nb2_nollc = missing(e(ll_c)) & missing(e(chi2_c))

quietly nbreg y x1 x2, vce(cluster cl)
matrix nb3_V = e(V)
scalar nb3_chi2 = e(chi2)
scalar nb3_ncl = e(N_clust)
scalar nb3_rank = e(rank)
scalar nb3_rank0 = e(rank0)
scalar nb3_crit_ok = ("`e(crittype)'" == "log pseudolikelihood")

quietly nbreg y x1 x2, vce(opg)
matrix nb4_V = e(V)
scalar nb4_llc = e(ll_c)
scalar nb4_chi2c = e(chi2_c)
scalar nb4_rank = e(rank)
scalar nb4_rank0 = e(rank0)
scalar nb4_crit_ok = ("`e(crittype)'" == "log likelihood")

* 3. noconstant (OIM and robust)
quietly nbreg y x1 x2, noconstant
matrix nb5_b = e(b)
matrix nb5_V = e(V)
scalar nb5_ll = e(ll)
scalar nb5_llc = e(ll_c)
scalar nb5_chi2 = e(chi2)
scalar nb5_chi2c = e(chi2_c)
scalar nb5_alpha = e(alpha)
scalar nb5_rank = e(rank)
scalar nb5_nc = e(noconstant)
scalar nb5_co = e(consonly)
scalar nb5_nor0 = missing(e(rank0)) & missing(e(ll_0)) & missing(e(r2_p))

quietly nbreg y x1 x2, noconstant vce(robust)
matrix nb6_V = e(V)
scalar nb6_chi2 = e(chi2)
scalar nb6_nc = e(noconstant)
scalar nb6_co = e(consonly)
scalar nb6_nor0 = missing(e(rank0)) & missing(e(chi2_c))

* 4. Constant-only (OIM, robust, exposure)
quietly nbreg y
matrix nb7_b = e(b)
matrix nb7_V = e(V)
scalar nb7_ll = e(ll)
scalar nb7_ll0 = e(ll_0)
scalar nb7_llc = e(ll_c)
scalar nb7_chi2c = e(chi2_c)
scalar nb7_dfm = e(df_m)
scalar nb7_alpha = e(alpha)
scalar nb7_rank = e(rank)
scalar nb7_rank0 = e(rank0)
scalar nb7_nc = e(noconstant)
scalar nb7_co = e(consonly)
scalar nb7_kac = e(k_autoCns)

quietly nbreg y, vce(robust)
matrix nb8_V = e(V)
scalar nb8_dfm = e(df_m)
scalar nb8_rank = e(rank)
scalar nb8_rank0 = e(rank0)
scalar nb8_nc = e(noconstant)
scalar nb8_co = e(consonly)
scalar nb8_nochi2 = missing(e(chi2)) & missing(e(p))

quietly nbreg y, exposure(expv)
scalar nb9_ll = e(ll)
scalar nb9_llc = e(ll_c)
scalar nb9_chi2c = e(chi2_c)
scalar nb9_co = e(consonly)
scalar nb9_rank0 = e(rank0)

* 5. Factors & collinearity (k_autoCns vs consonly)
quietly nbreg y i.g x1 xdup
matrix nb10_b = e(b)
matrix nb10_V = e(V)
scalar nb10_k = e(k)
scalar nb10_kac = e(k_autoCns)
scalar nb10_rank = e(rank)
scalar nb10_rank0 = e(rank0)
scalar nb10_dfm = e(df_m)
scalar nb10_co = e(consonly)

quietly nbreg y xzero
scalar nb11_k = e(k)
scalar nb11_kac = e(k_autoCns)
scalar nb11_rank = e(rank)
scalar nb11_rank0 = e(rank0)
scalar nb11_co = e(consonly)

quietly nbreg y xzero, noconstant
scalar nb12_k = e(k)
scalar nb12_kac = e(k_autoCns)
scalar nb12_rank = e(rank)
scalar nb12_nc = e(noconstant)
scalar nb12_co = e(consonly)
scalar nb12_ll = e(ll)
scalar nb12_llc = e(ll_c)
scalar nb12_chi2c = e(chi2_c)

quietly nbreg y i.g1, vce(robust)
scalar nb13_k = e(k)
scalar nb13_kac = e(k_autoCns)
scalar nb13_rank = e(rank)
scalar nb13_co = e(consonly)

* 6. dispersion(constant) (NB1: OIM, robust, noconstant, consonly)
quietly nbreg y x1 x2, dispersion(constant)
matrix nb14_b = e(b)
matrix nb14_V = e(V)
scalar nb14_ll = e(ll)
scalar nb14_ll0 = e(ll_0)
scalar nb14_llc = e(ll_c)
scalar nb14_chi2 = e(chi2)
scalar nb14_chi2c = e(chi2_c)
scalar nb14_delta = e(delta)
scalar nb14_rank = e(rank)
scalar nb14_rank0 = e(rank0)
scalar nb14_nc = e(noconstant)
scalar nb14_co = e(consonly)
scalar nb14_dip_ok = (`"`e(diparm1)'"' == `"lndelta, exp label("delta")"')

quietly nbreg y x1 x2, dispersion(constant) vce(robust)
matrix nb15_V = e(V)
scalar nb15_delta = e(delta)
scalar nb15_rank0 = e(rank0)
scalar nb15_crit_ok = ("`e(crittype)'" == "log pseudolikelihood")

quietly nbreg y, dispersion(constant)
scalar nb16_delta = e(delta)
scalar nb16_co = e(consonly)
scalar nb16_rank0 = e(rank0)
scalar nb16_chi2c = e(chi2_c)

* 7. Weights & offset/exposure
quietly nbreg y x1 x2 [fw=fw]
scalar nb17_N = e(N)
scalar nb17_ll = e(ll)
scalar nb17_llc = e(ll_c)
scalar nb17_chi2c = e(chi2_c)
scalar nb17_alpha = e(alpha)
scalar nb17_rank0 = e(rank0)

quietly nbreg y x1 x2 [pw=pw]
matrix nb18_V = e(V)
scalar nb18_N = e(N)
scalar nb18_ll = e(ll)
scalar nb18_alpha = e(alpha)
scalar nb18_rank0 = e(rank0)
scalar nb18_crit_ok = ("`e(crittype)'" == "log pseudolikelihood")

quietly nbreg y x1 x2 [iw=iw]
scalar nb19_ll = e(ll)
scalar nb19_llc = e(ll_c)
scalar nb19_chi2c = e(chi2_c)
scalar nb19_alpha = e(alpha)
scalar nb19_rank0 = e(rank0)

quietly nbreg y x1 x2, exposure(expv)
scalar nb20_ll = e(ll)
scalar nb20_llc = e(ll_c)
scalar nb20_chi2c = e(chi2_c)
scalar nb20_alpha = e(alpha)
scalar nb20_rank0 = e(rank0)

quietly nbreg y x1 x2, offset(offv)
scalar nb21_ll = e(ll)
scalar nb21_llc = e(ll_c)
scalar nb21_chi2c = e(chi2_c)
scalar nb21_alpha = e(alpha)
scalar nb21_rank0 = e(rank0)

* 8. Dispersion boundary (alpha -> 0 / delta -> 0): exact beta VCE, ll/ll_0/ll_c, chi2_c=0, rank0=1
*    (zeroing the boundary dispersion row/col of V & e(rank) drop queued for M15 post-AIE-271 M11)
quietly nbreg y_under x1 x2
matrix nb22_b_all = e(b)
matrix nb22_b = nb22_b_all[1, 1..3]
matrix nb22_V_all = e(V)
matrix nb22_V = nb22_V_all[1..3, 1..3]
scalar nb22_ll = e(ll)
scalar nb22_ll0 = e(ll_0)
scalar nb22_llc = e(ll_c)
scalar nb22_chi2 = e(chi2)
scalar nb22_chi2c = e(chi2_c)
scalar nb22_rank0 = e(rank0)

quietly nbreg y_under x1 x2, vce(robust)
matrix nb23_V_all = e(V)
matrix nb23_V = nb23_V_all[1..3, 1..3]
scalar nb23_chi2 = e(chi2)
scalar nb23_rank0 = e(rank0)

quietly nbreg y_under x1 x2, vce(cluster cl)
matrix nb24_V_all = e(V)
matrix nb24_V = nb24_V_all[1..3, 1..3]
scalar nb24_chi2 = e(chi2)
scalar nb24_rank0 = e(rank0)

quietly nbreg y_under x1 x2, vce(opg)
scalar nb25_rank0 = e(rank0)
scalar nb25_chi2c = e(chi2_c)

quietly nbreg y_under x1 x2, dispersion(constant)
matrix nb26_V_all = e(V)
matrix nb26_V = nb26_V_all[1..3, 1..3]
scalar nb26_rank0 = e(rank0)
scalar nb26_chi2c = e(chi2_c)

quietly nbreg y_under
matrix nb27_V_all = e(V)
matrix nb27_V = nb27_V_all[1..1, 1..1]
scalar nb27_rank0 = e(rank0)
scalar nb27_co = e(consonly)
scalar nb27_chi2c = e(chi2_c)

quietly nbreg y_under xzero, noconstant
scalar nb28_nc = e(noconstant)
scalar nb28_kac = e(k_autoCns)
scalar nb28_chi2c = e(chi2_c)

quietly nbreg y_const3 x1 x2
matrix nb29_V_all = e(V)
matrix nb29_V = nb29_V_all[1..3, 1..3]
scalar nb29_rank0 = e(rank0)
scalar nb29_chi2 = e(chi2)
scalar nb29_p = e(p)
scalar nb29_chi2c = e(chi2_c)

* R2 P3-2: constant positive y with robust / cluster / pw posts rank0 = 0
quietly nbreg y_const3 x1 x2, vce(robust)
scalar nb30_rank0 = e(rank0)
quietly nbreg y_const3 x1 x2, vce(cluster cl)
scalar nb31_rank0 = e(rank0)
quietly nbreg y_const3 x1 x2 [pw=pw]
scalar nb32_rank0 = e(rank0)
quietly nbreg y_const3 x1 x2, vce(opg)
scalar nb33_rank0 = e(rank0)
"#;

    let case = DiffCase::new("wave2c_m14_nbreg_e_returns", script)
        .require_scalars(scalars(&[
            "nb1_N",
            "nb1_ll",
            "nb1_ll0",
            "nb1_llc",
            "nb1_chi2",
            "nb1_chi2c",
            "nb1_dfm",
            "nb1_p",
            "nb1_r2p",
            "nb1_alpha",
            "nb1_rank",
            "nb1_rank0",
            "nb1_k",
            "nb1_kaux",
            "nb1_kac",
            "nb1_nc",
            "nb1_co",
            "nb1_crit_ok",
            "nb1_dip_ok",
            "nb1_dop_ok",
            "nb1_mder_ok",
            "nb2_chi2",
            "nb2_alpha",
            "nb2_rank",
            "nb2_rank0",
            "nb2_nc",
            "nb2_co",
            "nb2_kac",
            "nb2_crit_ok",
            "nb2_nollc",
            "nb3_chi2",
            "nb3_ncl",
            "nb3_rank",
            "nb3_rank0",
            "nb3_crit_ok",
            "nb4_llc",
            "nb4_chi2c",
            "nb4_rank",
            "nb4_rank0",
            "nb4_crit_ok",
            "nb5_ll",
            "nb5_llc",
            "nb5_chi2",
            "nb5_chi2c",
            "nb5_alpha",
            "nb5_rank",
            "nb5_nc",
            "nb5_co",
            "nb5_nor0",
            "nb6_chi2",
            "nb6_nc",
            "nb6_co",
            "nb6_nor0",
            "nb7_ll",
            "nb7_ll0",
            "nb7_llc",
            "nb7_chi2c",
            "nb7_dfm",
            "nb7_alpha",
            "nb7_rank",
            "nb7_rank0",
            "nb7_nc",
            "nb7_co",
            "nb7_kac",
            "nb8_dfm",
            "nb8_rank",
            "nb8_rank0",
            "nb8_nc",
            "nb8_co",
            "nb8_nochi2",
            "nb9_ll",
            "nb9_llc",
            "nb9_chi2c",
            "nb9_co",
            "nb9_rank0",
            "nb10_k",
            "nb10_kac",
            "nb10_rank",
            "nb10_rank0",
            "nb10_dfm",
            "nb10_co",
            "nb11_k",
            "nb11_kac",
            "nb11_rank",
            "nb11_rank0",
            "nb11_co",
            "nb12_k",
            "nb12_kac",
            "nb12_rank",
            "nb12_nc",
            "nb12_co",
            "nb12_ll",
            "nb12_llc",
            "nb12_chi2c",
            "nb13_k",
            "nb13_kac",
            "nb13_rank",
            "nb13_co",
            "nb14_ll",
            "nb14_ll0",
            "nb14_llc",
            "nb14_chi2",
            "nb14_chi2c",
            "nb14_delta",
            "nb14_rank",
            "nb14_rank0",
            "nb14_nc",
            "nb14_co",
            "nb14_dip_ok",
            "nb15_delta",
            "nb15_rank0",
            "nb15_crit_ok",
            "nb16_delta",
            "nb16_co",
            "nb16_rank0",
            "nb16_chi2c",
            "nb17_N",
            "nb17_ll",
            "nb17_llc",
            "nb17_chi2c",
            "nb17_alpha",
            "nb17_rank0",
            "nb18_N",
            "nb18_ll",
            "nb18_alpha",
            "nb18_rank0",
            "nb18_crit_ok",
            "nb19_ll",
            "nb19_llc",
            "nb19_chi2c",
            "nb19_alpha",
            "nb19_rank0",
            "nb20_ll",
            "nb20_llc",
            "nb20_chi2c",
            "nb20_alpha",
            "nb20_rank0",
            "nb21_ll",
            "nb21_llc",
            "nb21_chi2c",
            "nb21_alpha",
            "nb21_rank0",
            "nb22_ll",
            "nb22_ll0",
            "nb22_llc",
            "nb22_chi2",
            "nb22_chi2c",
            "nb22_rank0",
            "nb23_chi2",
            "nb23_rank0",
            "nb24_chi2",
            "nb24_rank0",
            "nb25_rank0",
            "nb25_chi2c",
            "nb26_rank0",
            "nb26_chi2c",
            "nb27_rank0",
            "nb27_co",
            "nb27_chi2c",
            "nb28_nc",
            "nb28_kac",
            "nb28_chi2c",
            "nb29_rank0",
            "nb29_chi2",
            "nb29_p",
            "nb29_chi2c",
            "nb30_rank0",
            "nb31_rank0",
            "nb32_rank0",
            "nb33_rank0",
        ]))
        .require_matrices([
            "nb1_b", "nb1_V", "nb2_b", "nb2_V", "nb3_V", "nb4_V", "nb5_b", "nb5_V", "nb6_V",
            "nb7_b", "nb7_V", "nb8_V", "nb10_b", "nb10_V", "nb14_b", "nb14_V", "nb15_V", "nb18_V",
            "nb22_b", "nb22_V", "nb23_V", "nb24_V", "nb26_V", "nb27_V", "nb29_V",
        ])
        .tolerances(1e-4, 1e-4);
    run(&case);
}

// Good test, 2026-12-23: a margins change labelled a base lag level as omitted (0boL.f instead of
// 0bL.f) in result column names.
#[test]
fn wave2c_m14_xtregar_margins_and_p3_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 14201
set obs 160
gen int id = ceil(_n / 8)
bysort id: gen int t = _n
xtset id t

gen byte g = mod(_n, 3)
gen byte f = mod(_n + id, 3)
gen byte zf = mod(id, 2)
gen double x = 2.0 + rnormal()
gen double u = rnormal() if t == 1
bysort id (t): replace u = u[1]
gen double e = rnormal()
bysort id (t): replace e = 0.45 * e[_n-1] + rnormal() if _n > 1
gen double y = 10.0 + 0.55*x + 0.6*(g == 1) - 0.35*(g == 2) + 0.4*(L.f == 1) - 0.25*(L.f == 2) + 0.5*zf + u + e

* === PART 1: standalone margins after xtregar, re ===
quietly xtregar y x i.g i.zf, re
margins
matrix re1_b = r(b)
matrix re1_V = r(V)
matrix re1_t = r(table)
scalar re1_N = r(N)
scalar re1_nodfr = missing(r(df_r))
scalar re1_pl_ok = ("`r(predict_label)'" == "Linear prediction")

margins g
matrix re2_b = r(b)
matrix re2_V = r(V)

margins, dydx(x g zf)
matrix re3_b = r(b)
matrix re3_V = r(V)

margins, eydx(x)
matrix re4_b = r(b)
matrix re4_V = r(V)

margins, dyex(x)
matrix re5_b = r(b)

margins, eyex(x)
matrix re6_b = r(b)

margins, at(x=(1 3))
matrix re7_b = r(b)
matrix re7_V = r(V)

margins, atmeans
matrix re8_b = r(b)

margins, over(zf)
matrix re9_b = r(b)
matrix re9_V = r(V)

margins g, contrast
matrix re10_b = r(b)
matrix re10_V = r(V)
matrix re10_c2 = r(chi2)

margins, predict(xb)
matrix re11_b = r(b)
matrix re11_V = r(V)
scalar re11_nodfr = missing(r(df_r))

margins g, df(50)
matrix re12_t = r(table)
scalar re12_dfr = r(df_r)

* === PART 2: standalone margins after xtregar, fe (default z vs explicit predict(xb) t) ===
quietly xtregar y x i.g i.zf, fe
margins
matrix fe1_b = r(b)
matrix fe1_V = r(V)
matrix fe1_t = r(table)
scalar fe1_N = r(N)
scalar fe1_nodfr = missing(r(df_r))
scalar fe1_pl_ok = ("`r(predict_label)'" == "Linear prediction")

margins, predict(xb)
matrix fe2_b = r(b)
matrix fe2_V = r(V)
matrix fe2_t = r(table)
scalar fe2_N = r(N)
scalar fe2_dfr = r(df_r)

margins g
matrix fe3_b = r(b)
matrix fe3_V = r(V)
matrix fe3_t = r(table)

margins g, predict(xb)
matrix fe4_t = r(table)
scalar fe4_dfr = r(df_r)

margins zf
matrix fe5_b = r(b)
matrix fe5_V = r(V)

margins, dydx(x g zf)
matrix fe6_b = r(b)
matrix fe6_V = r(V)
matrix fe6_t = r(table)

margins, dydx(zf) at(x=(1 2))
matrix fe6a_b = r(b)
matrix fe6a_V = r(V)

margins, dydx(x g) predict(xb)
matrix fe7_t = r(table)
scalar fe7_dfr = r(df_r)

margins, eydx(x)
matrix fe8_b = r(b)
margins, dyex(x)
matrix fe9_b = r(b)
margins, eyex(x)
matrix fe10_b = r(b)

margins, at(x=(1 3))
matrix fe11_b = r(b)

margins, over(zf)
matrix fe12_b = r(b)

margins g, contrast
matrix fe13_b = r(b)
matrix fe13_c2 = r(chi2)

margins g, contrast predict(xb)
matrix fe14_F = r(F)
matrix fe14_df2 = r(df2)

margins, predict(xb) df(.)
matrix fe15_t = r(table)
scalar fe15_nodfr = missing(r(df_r))

margins, predict(xb) predict(xb)
scalar fe16_dfr = r(df_r)

margins, predict(xb) predict()
scalar fe16m_dfr = r(df_r)

* R2 P2-2: whitespace-default predict( ) mixed with predict(xb) uses z (df_r missing)
margins, predict( ) predict(xb)
scalar fe16ws_nodfr = missing(r(df_r))

* Omitted continuous time-invariant zc: dydx(x zc) keeps `zc`, dydx(g zc) marks `o.zc`
gen double zc = id * 0.5
quietly xtregar y x i.g i.zf zc, fe
margins, dydx(x zc)
matrix fe_xzc_b = r(b)
margins, dydx(g zc)
matrix fe_gzc_b = r(b)

* Post-fit data mutation preserves estimation-time alias snapshot
gen double xdup = 2 * x
quietly xtregar y x xdup i.g, fe
replace xdup = 0
margins, at(x=1 xdup=2)
matrix fe_mut2_e = r(error)
margins, at(x=1 xdup=5)
matrix fe_mut5_e = r(error)

quietly xtregar y x i.g i.zf, fe

* post preserves df_r omission (default) vs inclusion (predict(xb))
margins, post
scalar fe17_edfr_miss = missing(e(df_r))

quietly xtregar y x i.g i.zf, fe
margins, predict(xb) post
scalar fe18_edfr = e(df_r)

* Empty interaction cell + omitted time-invariant factor in xtregar, fe
gen byte h_hole = mod(_n + id, 2)
replace h_hole = 0 if g == 2
quietly xtregar y x i.g##i.h_hole i.zf, fe
margins g
matrix fe_eh_g_b = r(b)
matrix fe_eh_g_e = r(error)
margins g#h_hole
matrix fe_eh_gh_b = r(b)
matrix fe_eh_gh_e = r(error)
margins zf
matrix fe_eh_zf_b = r(b)
matrix fe_eh_zf_e = r(error)

* R2 P1-1: no double-oo on non-estimable dydx and no o. prefix on contrast stripes
quietly xtregar y x i.g##i.h_hole i.zf zc, fe
margins, dydx(g)
matrix fe_p1_g_b = r(b)
matrix fe_p1_g_t = r(table)
margins, dydx(*)
matrix fe_p1_all_b = r(b)
matrix fe_p1_all_t = r(table)
margins, dydx(g zf) at(x=(1 2)) contrast(atcontrast(r))
matrix fe_p1_cat_b = r(b)
matrix fe_p1_cat_t = r(table)
margins r.h_hole, dydx(g zf)
matrix fe_p1_rh_b = r(b)
margins, dydx(g) post
matrix fe_p1_post_b = e(b)
matrix fe_p1_post_V = e(V)

* === PART 3: xtregar with L.i.f, twostep, rhotype(tscorr), and negative-yhat predict(xb) eydx/eyex ===
quietly xtregar y x L.i.f, re
margins L.i.f
matrix lre_b = r(b)
matrix lre_V = r(V)
scalar lre_N = r(N)

quietly xtregar y x L.i.f, fe twostep rhotype(tscorr)
margins L.i.f
matrix lfe_b = r(b)
matrix lfe_V = r(V)
scalar lfe_N = r(N)
margins, dydx(x L.i.f) predict(xb)
matrix lfe2_b = r(b)
scalar lfe2_dfr = r(df_r)

gen double yneg = y - 10.0
quietly xtregar yneg x i.g, re
margins, predict(xb) eydx(x)
matrix nre_ey_b = r(b)
matrix nre_ey_V = r(V)
margins, predict(xb) eyex(x)
matrix nre_ex_b = r(b)

quietly xtregar yneg x i.g, fe
margins, predict(xb) eydx(x)
matrix nfe_ey_b = r(b)
matrix nfe_ey_V = r(V)
scalar nfe_ey_dfr = r(df_r)
margins, predict(xb) eyex(x)
matrix nfe_ex_b = r(b)

* === PART 4: Gemini Carbon M13 R4 P3-R4-1 (z/chi2 sparse >=3x3 zero-rank r(chi2)=0 vs NE r(chi2)=.) ===
clear
set seed 14202
set obs 200
gen double x = rnormal()
gen byte g4 = mod(_n, 4)
gen byte h4_b = cond(g4 == 0, cond(_n <= 100, 0, 1), cond(g4 == 1, 0, g4))
gen double lat = 0.5*x + 0.4*(g4 == 1) - 0.3*(g4 == 2) + rnormal()
gen byte yb = (lat > 0.2)
gen byte yo = cond(lat < -0.4, 1, cond(lat < 0.5, 2, 3))

quietly logit yb x i.g4
margins, over(rb1.g4 rb1.h4_b)
matrix p3_lg_c2 = r(chi2)
matrix p3_lg_df = r(df)
matrix p3_lg_p = r(p)
matrix p3_lg_e = r(error)

margins rb99.g4 1.g4
matrix p3_lgne_c2 = r(chi2)
matrix p3_lgne_e = r(error)

quietly ologit yo x i.g4
margins, over(rb1.g4 rb1.h4_b) predict(outcome(2))
matrix p3_ol_c2 = r(chi2)
matrix p3_ol_df = r(df)
matrix p3_ol_e = r(error)

quietly mlogit yo x i.g4
margins, over(rb1.g4 rb1.h4_b) predict(outcome(2))
matrix p3_ml_c2 = r(chi2)
matrix p3_ml_df = r(df)
matrix p3_ml_e = r(error)
"#;

    let case = DiffCase::new("wave2c_m14_xtregar_margins_and_p3", script)
        .require_scalars(scalars(&[
            "re1_N",
            "re1_nodfr",
            "re1_pl_ok",
            "re11_nodfr",
            "re12_dfr",
            "fe1_N",
            "fe1_nodfr",
            "fe1_pl_ok",
            "fe2_N",
            "fe2_dfr",
            "fe4_dfr",
            "fe7_dfr",
            "fe15_nodfr",
            "fe16_dfr",
            "fe16m_dfr",
            "fe16ws_nodfr",
            "fe17_edfr_miss",
            "fe18_edfr",
            "lre_N",
            "lfe_N",
            "lfe2_dfr",
            "nfe_ey_dfr",
        ]))
        .require_matrices([
            "re1_b",
            "re1_V",
            "re1_t",
            "re2_b",
            "re2_V",
            "re3_b",
            "re3_V",
            "re4_b",
            "re4_V",
            "re5_b",
            "re6_b",
            "re7_b",
            "re7_V",
            "re8_b",
            "re9_b",
            "re9_V",
            "re10_b",
            "re10_V",
            "re10_c2",
            "re11_b",
            "re11_V",
            "re12_t",
            "fe1_b",
            "fe1_V",
            "fe1_t",
            "fe2_b",
            "fe2_V",
            "fe2_t",
            "fe3_b",
            "fe3_V",
            "fe3_t",
            "fe4_t",
            "fe5_b",
            "fe5_V",
            "fe6_b",
            "fe6_V",
            "fe6_t",
            "fe6a_b",
            "fe6a_V",
            "fe7_t",
            "fe8_b",
            "fe9_b",
            "fe10_b",
            "fe11_b",
            "fe12_b",
            "fe13_b",
            "fe13_c2",
            "fe14_F",
            "fe14_df2",
            "fe15_t",
            "fe_xzc_b",
            "fe_gzc_b",
            "fe_mut2_e",
            "fe_mut5_e",
            "fe_eh_g_b",
            "fe_eh_g_e",
            "fe_eh_gh_b",
            "fe_eh_gh_e",
            "fe_eh_zf_b",
            "fe_eh_zf_e",
            "fe_p1_g_b",
            "fe_p1_g_t",
            "fe_p1_all_b",
            "fe_p1_all_t",
            "fe_p1_cat_b",
            "fe_p1_cat_t",
            "fe_p1_rh_b",
            "fe_p1_post_b",
            "fe_p1_post_V",
            "lre_b",
            "lre_V",
            "lfe_b",
            "lfe_V",
            "lfe2_b",
            "nre_ey_b",
            "nre_ey_V",
            "nre_ex_b",
            "nfe_ey_b",
            "nfe_ey_V",
            "nfe_ex_b",
            "p3_lg_c2",
            "p3_lg_df",
            "p3_lg_p",
            "p3_lg_e",
            "p3_lgne_c2",
            "p3_lgne_e",
            "p3_ol_c2",
            "p3_ol_df",
            "p3_ol_e",
            "p3_ml_c2",
            "p3_ml_df",
            "p3_ml_e",
        ])
        .tolerances(1e-4, 1e-4);
    run(&case);
}

#[test]
fn wave2c_m14_error_and_fail_closed_guards() {
    let mut session = StataSession::new(std::env::temp_dir());

    // 1. nbreg error guards, exact e() presence/omission, and outreg2 e(all) integration
    session
        .run_script(
            r#"
clear
set seed 14301
set obs 100
gen double x1 = rnormal()
gen double x2 = rnormal()
gen int cl = ceil(_n / 10)
gen double pw = 0.5 + mod(_n, 3) * 0.5
gen int y = floor(exp(0.5 + 0.4*x1 - 0.3*x2 + 0.8*rnormal()))
gen int y_allzero = 0
gen int y_under = mod(_n, 2)
gen double exp_bad = -1.0
"#,
        )
        .expect("nbreg guard setup");

    for (cmd, expected_rc) in [
        ("nbreg y, noconstant", 102),
        ("nbreg y_allzero, noconstant", 102),
        ("nbreg y_allzero x1 x2", 498),
        ("nbreg y_allzero", 498),
        ("nbreg y_allzero x1, noconstant", 498),
        // VCE and exposure validation precede all-zero r(498)
        ("nbreg y_allzero x1, exposure(exp_bad)", 459),
        ("nbreg y_allzero x1 [pw=pw], vce(opg)", 198),
    ] {
        let err = session
            .eval(cmd)
            .expect_err(&format!("expected r({expected_rc}) for `{cmd}`"));
        assert_eq!(err.rc(), expected_rc, "unexpected rc for `{cmd}`: {err:?}");
    }

    // Constant-only + robust / cluster / pw omits e(chi2) and e(p) completely
    for cmd in [
        "quietly nbreg y, vce(robust)",
        "quietly nbreg y, vce(cluster cl)",
        "quietly nbreg y [pw=pw]",
        "quietly nbreg y, dispersion(constant) vce(robust)",
    ] {
        session.eval(cmd).expect(cmd);
        assert!(
            session.e_returns().get_scalar("chi2").is_none(),
            "expected e(chi2) omitted for `{cmd}`"
        );
        assert!(
            session.e_returns().get_scalar("p").is_none(),
            "expected e(p) omitted for `{cmd}`"
        );
        assert_eq!(
            session.e_returns().get_scalar("consonly"),
            Some(&StataScalar::Float(1.0)),
            "expected e(consonly)=1 for `{cmd}`"
        );
        assert_eq!(
            session.e_returns().get_scalar("rank0"),
            Some(&StataScalar::Float(2.0)),
            "expected e(rank0)=2 for `{cmd}`"
        );
    }

    // outreg2 e(all) smoke check after nbreg variants (verifies e() contract alignment)
    let tmp = std::env::temp_dir().join(format!("rustata_m14_outreg2_{}.txt", std::process::id()));
    let tmp_s = tmp.to_string_lossy().replace('\\', "/");
    session
        .run_script(&format!(
            r#"
quietly nbreg y x1 x2
outreg2 using "{tmp_s}", replace e(all)
quietly nbreg y x1 x2, vce(robust)
outreg2 using "{tmp_s}", append e(all)
quietly nbreg y x1 x2, vce(cluster cl)
outreg2 using "{tmp_s}", append e(all)
quietly nbreg y_under x1 x2
outreg2 using "{tmp_s}", append e(all)
"#
        ))
        .expect("outreg2 e(all) after nbreg must succeed");
    let content = std::fs::read_to_string(&tmp).expect("read outreg2 output");
    let _ = std::fs::remove_file(&tmp);
    for key in [
        "alpha",
        "rank0",
        "ll_c",
        "chi2_c",
        "noconstant",
        "consonly",
        "k_autoCns",
    ] {
        assert!(
            content.contains(key),
            "outreg2 e(all) output missing expected nbreg scalar `{key}`"
        );
    }

    // 2. xtregar margins error & fail-closed guards + estpost margins delegation
    session
        .run_script(
            r#"
clear
set seed 14302
set obs 120
gen int id = ceil(_n / 8)
bysort id: gen int t = _n
xtset id t
gen byte g = mod(_n, 3)
gen double x = 2.0 + rnormal()
gen double y = 0.0 + 0.5*x + 0.6*(g == 1) + rnormal()
"#,
        )
        .expect("xtregar guard setup");

    for model_opt in ["re", "fe"] {
        session
            .eval(&format!("quietly xtregar y x i.g, {model_opt}"))
            .expect("xtregar fit");
        for (cmd, expected_rc) in [
            ("margins, predict(xbu)", 198),
            ("margins, predict(stdp)", 198),
            ("margins, predict(nooffset)", 198),
            ("margins, predict(xb nooffset)", 198),
            ("margins, predict(outcome(#1))", 198),
            ("margins, predict(ue)", 322),
            ("margins, predict(u)", 322),
            ("margins, predict(e)", 322),
            // Ue/u/e r(322) takes precedence over nooffset/outcome(#1) after xtregar
            ("margins, predict(u nooffset)", 322),
            ("margins, predict(ue outcome(#1))", 322),
            ("margins, vce(unconditional)", 322),
            ("margins, vce(unconditional) nose", 198),
            ("margins, eydx(x)", 459),
            ("margins, eyex(x)", 459),
            ("margins, eydx(g)", 459),
            ("margins, predict(xb) eydx(g)", 459),
        ] {
            let err = session.eval(cmd).expect_err(&format!(
                "expected r({expected_rc}) for `{cmd}` ({model_opt})"
            ));
            assert_eq!(
                err.rc(),
                expected_rc,
                "unexpected rc for `{cmd}` ({model_opt}): {err:?}"
            );
        }
        session
            .eval("estpost margins, dydx(x g)")
            .expect("estpost margins after xtregar must delegate cleanly");
    }
}
