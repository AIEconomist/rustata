//! Clean-room synthetic differential parity tests:
//!
//! 1. `xtgls` — Cross-sectional time-series FGLS / IGLS (`panels(iid|heteroskedastic|correlated)`,
//!    `corr(independent|ar1|psar1)`, `igls`, `nmk`, `force`,
//!    `rhotype(regress|freg|tscorr|dw|theil|nagar)`, `noconstant`, `iterate(#)`, `tolerance(#)`,
//!    `[aweight]`, collinearity/factor/TS variables, unbalanced/gap/singleton/`T < N_g` edge cases,
//!    no-arg replay, `predict` `xb`/`stdp`, `test`/`lincom`, `by:`, and fail-closed `r(...)` codes).
//! 2. Standalone `ranktest` — Anderson canonical correlations LM, Cragg-Donald Wald, and
//!    Kleibergen-Paap robust/cluster/AC/HAC/Driscoll-Kraay/Thompson rk LM & Wald tests
//!    (`(v1) (v2)`, `v1 (v2)`, `v1 v2`, `K1 > K2`, `partial()`, `noconstant`, `robust`,
//!    1-way & 2-way `cluster()`, `bw()`, all 8 `kernel()` types, `wald`, `null`/`full`/`allrank`/`rr()`,
//!    `small`, `center`, `psd0`/`psda`, `[aw|fw|pw|iw]`, factor & TS vars, `version`, `e()`
//!    preservation, and fail-closed `r(...)` codes).
//!
//! All scripts are clean-room synthetic probes observing only scalars, matrices, and return codes.

use std::sync::{Mutex, MutexGuard};

use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env, scalar_key};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2i parity failed for {}: {e:?}", case.case_id));
}

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

fn matrices(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_string()).collect()
}

#[test]
fn wave2i_xtgls_panels_corr_igls_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set obs 40
gen int id = ceil(_n / 10)
bysort id: gen int t = _n
xtset id t
gen double x1 = sin(_n * 0.7) + 0.2 * id
gen double x2 = cos(_n * 0.5) - 0.1 * t
gen double y = 1.5 + 2.0 * x1 - 0.8 * x2 + 0.3 * sin(_n * 1.3) + 0.2 * id * cos(_n * 0.9)
gen int grp = (id > 2)

* 1. Default xtgls (panels(iid) corr(indep))
xtgls y x1 x2
matrix B_iid = e(b)
matrix V_iid = e(V)
matrix S_iid = e(Sigma)
scalar iid_N = e(N)
scalar iid_Ng = e(N_g)
scalar iid_Nt = e(N_t)
scalar iid_gmin = e(g_min)
scalar iid_gavg = e(g_avg)
scalar iid_gmax = e(g_max)
scalar iid_ncf = e(n_cf)
scalar iid_ncv = e(n_cv)
scalar iid_ncr = e(n_cr)
scalar iid_dfp = e(df_pear)
scalar iid_df = e(df)
scalar iid_chi2 = e(chi2)
scalar iid_ll = e(ll)
scalar iid_pc = e(PC)
scalar iid_rank = e(rank)
scalar iid_macros_ok = ("`e(cmd)'" == "xtgls" & "`e(depvar)'" == "y" & "`e(ivar)'" == "id" ///
    & "`e(vt)'" == "homoskedastic" & "`e(corr)'" == "no autocorrelation" ///
    & "`e(rhotype)'" == "regress" & "`e(predict)'" == "xtgls_p" & "`e(tvar)'" == "")

* 2. panels(iid) nmk and panels(iid) igls
xtgls y x1 x2, panels(iid) nmk
matrix V_iid_nmk = e(V)
scalar iid_nmk_chi2 = e(chi2)
scalar iid_nmk_ll = e(ll)

xtgls y x1 x2, panels(iid) igls
scalar iid_igls_ll = e(ll)
scalar iid_igls_Nic = e(N_ic)
scalar iid_igls_dfic = e(df_ic)

* 3. panels(het) 2-step, igls, iterate(2), nmk
xtgls y x1 x2, panels(het)
matrix B_het = e(b)
matrix V_het = e(V)
matrix S_het = e(Sigma)
scalar het_chi2 = e(chi2)
scalar het_ncv = e(n_cv)
scalar het_dfp = e(df_pear)
scalar het_ll_miss = missing(e(ll))
scalar het_vt_ok = ("`e(vt)'" == "heteroskedastic")

xtgls y x1 x2, panels(het) igls
matrix B_het_igls = e(b)
matrix V_het_igls = e(V)
matrix S_het_igls = e(Sigma)
scalar het_igls_ll = e(ll)
scalar het_igls_Nic = e(N_ic)
scalar het_igls_dfic = e(df_ic)

xtgls y x1 x2, panels(het) igls iterate(2)
matrix B_het_it2 = e(b)
scalar het_it2_ll = e(ll)

xtgls y x1 x2, panels(het) nmk
matrix V_het_nmk = e(V)

* 4. panels(corr) 2-step, igls, nmk
xtgls y x1 x2, panels(corr)
matrix B_corr = e(b)
matrix V_corr = e(V)
matrix S_corr = e(Sigma)
scalar corr_chi2 = e(chi2)
scalar corr_pc = e(PC)
scalar corr_ncv = e(n_cv)
scalar corr_dfp = e(df_pear)
scalar corr_meta_ok = ("`e(vt)'" == "heteroskedastic with cross-sectional correlation" ///
    & "`e(tvar)'" == "t" & "`: rownames e(Sigma)'" == "_ee _ee2 _ee3 _ee4")

xtgls y x1 x2, panels(corr) igls
matrix B_corr_igls = e(b)
matrix V_corr_igls = e(V)
matrix S_corr_igls = e(Sigma)
scalar corr_igls_ll = e(ll)
scalar corr_igls_dfic = e(df_ic)

xtgls y x1 x2, panels(corr) nmk
matrix V_corr_nmk = e(V)

* 5. corr(ar1) across iid, het, het+igls, corr, corr+igls
xtgls y x1 x2, corr(ar1)
matrix B_iid_ar1 = e(b)
matrix V_iid_ar1 = e(V)
matrix S_iid_ar1 = e(Sigma)
scalar iid_ar1_rho = real("`e(rho)'")
scalar iid_ar1_ncr = e(n_cr)
scalar iid_ar1_ll_miss = missing(e(ll))
scalar iid_ar1_corr_ok = ("`e(corr)'" == "common AR(1) coefficient for all panels" & "`e(tvar)'" == "t")

xtgls y x1 x2, panels(het) corr(ar1)
matrix B_het_ar1 = e(b)
matrix V_het_ar1 = e(V)
matrix S_het_ar1 = e(Sigma)

xtgls y x1 x2, panels(het) corr(ar1) igls
matrix B_het_ar1_igls = e(b)
matrix V_het_ar1_igls = e(V)
scalar het_ar1_igls_ll_miss = missing(e(ll))

xtgls y x1 x2, panels(corr) corr(ar1)
matrix B_corr_ar1 = e(b)
matrix V_corr_ar1 = e(V)
matrix S_corr_ar1 = e(Sigma)

xtgls y x1 x2, panels(corr) corr(ar1) igls
matrix B_corr_ar1_igls = e(b)
matrix V_corr_ar1_igls = e(V)

* 6. corr(psar1) across iid, het, corr, corr+igls
xtgls y x1 x2, corr(psar1)
matrix B_iid_psar1 = e(b)
matrix V_iid_psar1 = e(V)
scalar psar1_ncr = e(n_cr)
scalar psar1_corr_ok = ("`e(corr)'" == "panel-specific AR(1)")

xtgls y x1 x2, panels(het) corr(psar1)
matrix B_het_psar1 = e(b)
matrix V_het_psar1 = e(V)
matrix S_het_psar1 = e(Sigma)

xtgls y x1 x2, panels(corr) corr(psar1)
matrix B_corr_psar1 = e(b)
matrix V_corr_psar1 = e(V)
matrix S_corr_psar1 = e(Sigma)

xtgls y x1 x2, panels(corr) corr(psar1) igls
matrix B_corr_psar1_igls = e(b)
matrix V_corr_psar1_igls = e(V)

* 7. Replay, predict (xb/stdp), test, lincom, by:
xtgls y x1 x2, panels(het) corr(ar1)
xtgls, level(90)
scalar replay_ok = ("`e(cmd)'" == "xtgls")
predict double yhat_gls, xb
predict double se_gls, stdp
summarize yhat_gls
scalar pred_xb_mean = r(mean)
summarize se_gls
scalar pred_se_mean = r(mean)
test x1 = x2
scalar post_test_chi2 = r(chi2)
lincom x1 - x2
scalar post_lincom_est = r(estimate)
scalar post_lincom_se = r(se)

bysort grp: xtgls y x1 x2
scalar by_N = e(N)
scalar by_b1 = _b[x1]
* @OBSERVE
"#;

    let case = DiffCase::new("wave2i_xtgls_panels_corr_igls_parity", script)
        .require_scalars(scalars(&[
            "iid_N",
            "iid_Ng",
            "iid_Nt",
            "iid_gmin",
            "iid_gavg",
            "iid_gmax",
            "iid_ncf",
            "iid_ncv",
            "iid_ncr",
            "iid_dfp",
            "iid_df",
            "iid_chi2",
            "iid_ll",
            "iid_pc",
            "iid_rank",
            "iid_macros_ok",
            "iid_nmk_chi2",
            "iid_nmk_ll",
            "iid_igls_ll",
            "iid_igls_Nic",
            "iid_igls_dfic",
            "het_chi2",
            "het_ncv",
            "het_dfp",
            "het_ll_miss",
            "het_vt_ok",
            "het_igls_ll",
            "het_igls_Nic",
            "het_igls_dfic",
            "het_it2_ll",
            "corr_chi2",
            "corr_pc",
            "corr_ncv",
            "corr_dfp",
            "corr_meta_ok",
            "corr_igls_ll",
            "corr_igls_dfic",
            "iid_ar1_rho",
            "iid_ar1_ncr",
            "iid_ar1_ll_miss",
            "iid_ar1_corr_ok",
            "het_ar1_igls_ll_miss",
            "psar1_ncr",
            "psar1_corr_ok",
            "replay_ok",
            "pred_xb_mean",
            "pred_se_mean",
            "post_test_chi2",
            "post_lincom_est",
            "post_lincom_se",
            "by_N",
            "by_b1",
        ]))
        .require_matrices(matrices(&[
            "B_iid",
            "V_iid",
            "S_iid",
            "V_iid_nmk",
            "B_het",
            "V_het",
            "S_het",
            "B_het_igls",
            "V_het_igls",
            "S_het_igls",
            "B_het_it2",
            "V_het_nmk",
            "B_corr",
            "V_corr",
            "S_corr",
            "B_corr_igls",
            "V_corr_igls",
            "S_corr_igls",
            "V_corr_nmk",
            "B_iid_ar1",
            "V_iid_ar1",
            "S_iid_ar1",
            "B_het_ar1",
            "V_het_ar1",
            "S_het_ar1",
            "B_het_ar1_igls",
            "V_het_ar1_igls",
            "B_corr_ar1",
            "V_corr_ar1",
            "S_corr_ar1",
            "B_corr_ar1_igls",
            "V_corr_ar1_igls",
            "B_iid_psar1",
            "V_iid_psar1",
            "B_het_psar1",
            "V_het_psar1",
            "S_het_psar1",
            "B_corr_psar1",
            "V_corr_psar1",
            "S_corr_psar1",
            "B_corr_psar1_igls",
            "V_corr_psar1_igls",
        ]));
    run(&case);
}

#[test]
fn wave2i_xtgls_rhotypes_weights_unbal_errors_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set obs 40
gen int id = ceil(_n / 10)
bysort id: gen int t = _n
xtset id t
gen double x1 = sin(_n * 0.7) + 0.2 * id
gen double x2 = cos(_n * 0.5) - 0.1 * t
gen double x3 = sin(_n * 1.9)
gen double y = 1.5 + 2.0 * x1 - 0.8 * x2 + 0.5 * x3 + 0.3 * sin(_n * 1.3) + 0.2 * id * cos(_n * 0.9)
gen double aw = 1 + 0.1 * t
gen int fw = id + 1

* 1. All 6 rhotypes under ar1 and psar1
foreach rt in regress freg tscorr dw theil nagar {
    xtgls y x1 x2, corr(ar1) rhotype(`rt')
    scalar ar1_`rt'_rho = real("`e(rho)'")
    scalar ar1_`rt'_b1 = _b[x1]
    xtgls y x1 x2, corr(psar1) rhotype(`rt')
    scalar psar1_`rt'_b1 = _b[x1]
    scalar psar1_`rt'_se1 = _se[x1]
}
* nagar |rho| > 1 boundary case
xtgls y x1 x2 x3, nocons corr(psar1) rhotype(nagar)
matrix B_nagar_gt1 = e(b)
matrix V_nagar_gt1 = e(V)

* 2. aweights (varying within panel)
xtgls y x1 x2 [aw=aw], panels(iid)
matrix B_aw_iid = e(b)
matrix V_aw_iid = e(V)
scalar aw_iid_ll = e(ll)

xtgls y x1 x2 [aw=aw], panels(het) igls
matrix B_aw_het_igls = e(b)
matrix V_aw_het_igls = e(V)
scalar aw_het_igls_ll = e(ll)

xtgls y x1 x2 [aw=aw], panels(corr)
matrix B_aw_corr = e(b)
matrix V_aw_corr = e(V)

xtgls y x1 x2 [aw=aw], corr(ar1)
scalar aw_ar1_rho = real("`e(rho)'")
scalar aw_ar1_b1 = _b[x1]

* 3. noconstant, collinear, factor vars, TS ops, option abbrevs
xtgls y x1 x2, noconstant
scalar nocons_df = e(df)
scalar nocons_ncf = e(n_cf)
scalar nocons_chi2 = e(chi2)

gen double xdup = 2 * x1
xtgls y x1 xdup x2, panels(het)
scalar collin_ok = ("`: colnames e(b)'" == "x1 o.xdup x2 _cons" & e(rank) == 3 & e(df) == 2)
scalar collin_b1 = _b[x1]

xtgls y L.x1 i.id, panels(het)
matrix B_ts_fv = e(b)
scalar ts_fv_N = e(N)

xtgls y x1 x2, p(h) c(a)
scalar abbrev_opt_b1 = _b[x1]

* 4. Unbalanced panels & rhotypes
preserve
drop if id == 1 & t > 7
drop if id == 3 & t > 8
xtgls y x1 x2, panels(het) igls
matrix B_unbal_het = e(b)
scalar unbal_het_ll = e(ll)
scalar unbal_gmin = e(g_min)
scalar unbal_gavg = e(g_avg)
xtgls y x1 x2, corr(ar1) rhotype(theil)
scalar unbal_theil_rho = real("`e(rho)'")
scalar unbal_theil_b1 = _b[x1]
xtgls y x1 x2, corr(ar1) rhotype(nagar)
scalar unbal_nagar_rho = real("`e(rho)'")
capture xtgls y x1 x2, panels(corr)
scalar rc_unbal_corr = _rc
capture xtgls y x1 x2, panels(corr) force
scalar rc_unbal_corr_force = _rc
restore

* 5. Gaps, force, common gap, diff time periods
preserve
drop if id == 2 & t == 5
capture xtgls y x1 x2, corr(ar1)
scalar rc_gap_ar1 = _rc
xtgls y x1 x2, corr(ar1) force
scalar gap_ar1_force_rho = real("`e(rho)'")
scalar gap_ar1_force_b1 = _b[x1]
restore

preserve
drop if t == 5
xtgls y x1 x2, panels(corr)
scalar commongap_corr_b1 = _b[x1]
restore

preserve
drop if (id == 1 & t == 10) | (id == 2 & t == 1) | (id == 3 & t == 10) | (id == 4 & t == 10)
capture xtgls y x1 x2, panels(corr)
scalar rc_difft_corr = _rc
xtgls y x1 x2, panels(corr) force
scalar difft_corr_force_b1 = _b[x1]
restore

* 6. Singleton panel & T < N_g with panels(corr)
preserve
drop if id == 1 & t > 1
xtgls y x1 x2, panels(het)
scalar single_het_N = e(N)
scalar single_het_Ng = e(N_g)
xtgls y x1 x2, corr(ar1)
scalar single_ar1_N = e(N)
scalar single_ar1_Ng = e(N_g)
scalar single_ar1_b1 = _b[x1]
restore

preserve
keep if t <= 3
xtgls y x1 x2, panels(corr)
matrix B_t3_ng4 = e(b)
matrix V_t3_ng4 = e(V)
restore

* 7. Fail-closed error codes
capture xtgl y x1 x2
scalar rc_abbrev_xtgl = _rc
capture xtgls y x1 x2 [fw=fw]
scalar rc_fw = _rc
capture xtgls y x1 x2 [pw=aw]
scalar rc_pw = _rc
capture xtgls y x1 x2 [iw=aw]
scalar rc_iw = _rc
capture xtgls y x1 x2, panels(het) igls iterate(0)
scalar rc_iter0 = _rc
capture xtgls y x1 x2, panels(bogus)
scalar rc_bad_panels = _rc
capture xtgls y x1 x2, corr(bogus)
scalar rc_bad_corr = _rc
capture xtgls y x1 x2, rhotype(bogus)
scalar rc_bad_rho = _rc
capture xtgls y x1 x2 if id > 99
scalar rc_zero_obs = _rc
preserve
xtset id
capture xtgls y x1 x2, panels(corr)
scalar rc_notvar_corr = _rc
capture xtgls y x1 x2, corr(ar1)
scalar rc_notvar_ar1 = _rc
xtset, clear
capture xtgls y x1 x2
scalar rc_noxtset = _rc
restore
* @OBSERVE
"#;

    let case = DiffCase::new("wave2i_xtgls_rhotypes_weights_unbal_errors_parity", script)
        .require_scalars(scalars(&[
            "ar1_regress_rho",
            "ar1_regress_b1",
            "psar1_regress_b1",
            "psar1_regress_se1",
            "ar1_freg_rho",
            "ar1_freg_b1",
            "psar1_freg_b1",
            "psar1_freg_se1",
            "ar1_tscorr_rho",
            "ar1_tscorr_b1",
            "psar1_tscorr_b1",
            "psar1_tscorr_se1",
            "ar1_dw_rho",
            "ar1_dw_b1",
            "psar1_dw_b1",
            "psar1_dw_se1",
            "ar1_theil_rho",
            "ar1_theil_b1",
            "psar1_theil_b1",
            "psar1_theil_se1",
            "ar1_nagar_rho",
            "ar1_nagar_b1",
            "psar1_nagar_b1",
            "psar1_nagar_se1",
            "aw_iid_ll",
            "aw_het_igls_ll",
            "aw_ar1_rho",
            "aw_ar1_b1",
            "nocons_df",
            "nocons_ncf",
            "nocons_chi2",
            "collin_ok",
            "collin_b1",
            "ts_fv_N",
            "abbrev_opt_b1",
            "unbal_het_ll",
            "unbal_gmin",
            "unbal_gavg",
            "unbal_theil_rho",
            "unbal_theil_b1",
            "unbal_nagar_rho",
            "rc_unbal_corr",
            "rc_unbal_corr_force",
            "rc_gap_ar1",
            "gap_ar1_force_rho",
            "gap_ar1_force_b1",
            "commongap_corr_b1",
            "rc_difft_corr",
            "difft_corr_force_b1",
            "single_het_N",
            "single_het_Ng",
            "single_ar1_N",
            "single_ar1_Ng",
            "single_ar1_b1",
            "rc_abbrev_xtgl",
            "rc_fw",
            "rc_pw",
            "rc_iw",
            "rc_iter0",
            "rc_bad_panels",
            "rc_bad_corr",
            "rc_bad_rho",
            "rc_zero_obs",
            "rc_notvar_corr",
            "rc_notvar_ar1",
            "rc_noxtset",
        ]))
        .require_matrices(matrices(&[
            "B_nagar_gt1",
            "V_nagar_gt1",
            "B_aw_iid",
            "V_aw_iid",
            "B_aw_het_igls",
            "V_aw_het_igls",
            "B_aw_corr",
            "V_aw_corr",
            "B_ts_fv",
            "B_unbal_het",
            "B_t3_ng4",
            "V_t3_ng4",
        ]));
    run(&case);
}

#[test]
fn wave2i_ranktest_iid_robust_cluster_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set obs 80
gen int id = ceil(_n / 10)
bysort id: gen int t = _n
xtset id t
gen double z1 = sin(_n * 0.4) + 0.1 * id
gen double z2 = cos(_n * 0.6) - 0.1 * t
gen double z3 = sin(_n * 1.1) + cos(_n * 0.2)
gen double w1 = cos(_n * 0.9)
gen double y1 = 1.0 + 0.8 * z1 - 0.5 * z2 + 0.2 * z3 + 0.4 * w1 + 0.3 * sin(_n * 1.7)
gen double y2 = -0.5 + 0.3 * z1 + 0.9 * z2 - 0.4 * z3 - 0.2 * w1 + 0.25 * cos(_n * 1.9)
gen double y3 = 0.2 + 0.4 * z1 - 0.3 * z2 + 0.8 * z3 + 0.2 * sin(_n * 2.3)
gen int cl1 = mod(_n, 10) + 1
gen int cl2 = mod(_n, 8) + 1
gen str4 scl = "g" + string(id)
gen int g = mod(_n, 3)

* 1. IID 1x2 and 2x3 (default, null, full, allrank, wald)
ranktest (y1) (z1 z2)
matrix S_1x2 = r(S)
matrix V_1x2 = r(V)
matrix EV_1x2 = r(eval)
matrix CC_1x2 = r(ccorr)
matrix RK_1x2 = r(rkmatrix)
scalar r1x2_N = r(N)
scalar r1x2_K1 = r(K1)
scalar r1x2_K2 = r(K2)
scalar r1x2_K3 = r(K3)
scalar r1x2_cons = r(cons)
scalar r1x2_chi2 = r(chi2)
scalar r1x2_df = r(df)
scalar r1x2_p = r(p)
scalar r1x2_rank = r(rank)
scalar r1x2_macros_ok = ("`r(cmd)'" == "ranktest" & "`r(testtype)'" == "LM" ///
    & "`r(testdesc)'" == "Anderson canonical correlations LM" ///
    & "`r(varlist1)'" == "y1" & "`r(varlist2)'" == "z1 z2")

ranktest (y1 y2) (z1 z2 z3)
matrix S_2x3 = r(S)
matrix V_2x3 = r(V)
matrix RK_2x3 = r(rkmatrix)

ranktest (y1 y2) (z1 z2 z3), null
matrix RK_2x3_null = r(rkmatrix)
scalar r2x3_null_rank = r(rank)
scalar r2x3_null_chi2 = r(chi2)

ranktest (y1 y2) (z1 z2 z3), full
matrix RK_2x3_full = r(rkmatrix)

ranktest (y1 y2) (z1 z2 z3), wald
matrix S_2x3_wald = r(S)
matrix V_2x3_wald = r(V)
matrix RK_2x3_wald = r(rkmatrix)
scalar r2x3_wald_ok = ("`r(testtype)'" == "Wald" & "`r(testdesc)'" == "Cragg-Donald Wald")

* 2. 3x3 with rr(0), rr(1), rr(2), rr(3), robust, robust wald
ranktest (y1 y2 y3) (z1 z2 z3), rr(2)
scalar r3x3_rr2_rank = r(rank)
scalar r3x3_rr2_df = r(df)
scalar r3x3_rr2_chi2 = r(chi2)

ranktest (y1 y2 y3) (z1 z2 z3), robust
matrix RK_3x3_rob = r(rkmatrix)

ranktest (y1 y2 y3) (z1 z2 z3), robust wald
matrix RK_3x3_rob_wald = r(rkmatrix)

* 3. Robust, 1-way & 2-way cluster, string cluster, psd0/psda
ranktest (y1 y2) (z1 z2 z3), robust
matrix S_rob = r(S)
matrix V_rob = r(V)
matrix RK_rob = r(rkmatrix)
scalar rob_desc_ok = ("`r(testdesc)'" == "Kleibergen-Paap robust LIML-based (LM version)" ///
    & "`r(vcedesc1)'" == "Test statistic robust to heteroskedasticity")

ranktest (y1 y2) (z1 z2 z3), robust wald
matrix S_rob_w = r(S)
matrix V_rob_w = r(V)
matrix RK_rob_w = r(rkmatrix)

ranktest (y1 y2) (z1 z2 z3), cluster(cl1)
matrix S_cl1 = r(S)
matrix V_cl1 = r(V)
matrix RK_cl1 = r(rkmatrix)
scalar cl1_Nclust = r(N_clust)

ranktest (y1 y2) (z1 z2 z3), cluster(cl1 cl2)
matrix RK_cl12 = r(rkmatrix)
scalar cl12_Nclust = r(N_clust)
scalar cl12_Nclust1 = r(N_clust1)
scalar cl12_Nclust2 = r(N_clust2)

ranktest (y1 y2) (z1 z2 z3), cluster(cl1 cl2) psd0
scalar cl12_psd0_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3), cluster(cl1 cl2) psda
scalar cl12_psda_chi2 = r(chi2)

ranktest (y1 y2) (z1 z2 z3), cluster(scl)
scalar scl_Nclust = r(N_clust)
scalar scl_chi2 = r(chi2)

* 4. partial(), noconstant, small, center
ranktest (y1 y2) (z1 z2 z3), partial(w1) robust
matrix RK_part_rob = r(rkmatrix)
scalar part_K3 = r(K3)
scalar part_macro_ok = ("`r(partial)'" == "w1")

ranktest (y1 y2) (z1 z2 z3), noconstant
scalar nocons_cons = r(cons)
scalar nocons_K3 = r(K3)
scalar nocons_chi2 = r(chi2)

ranktest (y1 y2) (z1 z2 z3), small
scalar small_iid_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3), wald small
scalar small_wald_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3), robust small
scalar small_rob_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3), robust wald small
scalar small_rob_w_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3), cluster(cl1) small
scalar small_cl1_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3), robust center
scalar center_rob_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3), cluster(cl1) center
scalar center_cl1_chi2 = r(chi2)

* 5. K1 > K2 swap, unparenthesized forms, collinear, factor/TS vars, preserves e()
ranktest (z1 z2 z3) (y1 y2), robust
scalar swap_K1 = r(K1)
scalar swap_K2 = r(K2)
scalar swap_chi2 = r(chi2)
ranktest (z1 z2) (y1), robust wald small
scalar swap_small_w_chi2 = r(chi2)

ranktest y1 z1
scalar unp_11_chi2 = r(chi2)
ranktest y1 (z1 z2)
scalar unp_12_chi2 = r(chi2)

gen double zdup = 2 * z1
ranktest (y1 y2) (z1 zdup z2)
scalar coll_K2 = r(K2)
scalar coll_df = r(df)
scalar coll_chi2 = r(chi2)

ranktest (y1) (L.z1 L.z2)
scalar ts_N = r(N)
scalar ts_chi2 = r(chi2)

ranktest (y1) (i.g z1)
scalar fv_K2 = r(K2)
scalar fv_chi2 = r(chi2)

ranktest (y1) (z1 z2), partial(i.g)
scalar fv_part_K3 = r(K3)
scalar fv_part_chi2 = r(chi2)

regress y1 z1
scalar eb_before = _b[z1]
ranktest (y1) (z1 z2)
scalar e_preserved = ("`e(cmd)'" == "regress" & _b[z1] == eb_before)

* 6. Explicit in-memory `program define ranktest` shadows native ranktest, then restores on drop
capture program drop ranktest
program define ranktest, rclass
    return scalar custom_flag = 42
    return local custom_args "`0'"
end
ranktest alpha beta gamma
scalar shadow_flag = r(custom_flag)
scalar shadow_args_ok = ("`r(custom_args)'" == "alpha beta gamma")
program drop ranktest
ranktest (y1) (z1 z2)
scalar after_drop_chi2 = r(chi2)
* @OBSERVE
"#;

    let case = DiffCase::new("wave2i_ranktest_iid_robust_cluster_parity", script)
        .require_addons(["ranktest"])
        .require_scalars(scalars(&[
            "r1x2_N",
            "r1x2_K1",
            "r1x2_K2",
            "r1x2_K3",
            "r1x2_cons",
            "r1x2_chi2",
            "r1x2_df",
            "r1x2_p",
            "r1x2_rank",
            "r1x2_macros_ok",
            "r2x3_null_rank",
            "r2x3_null_chi2",
            "r2x3_wald_ok",
            "r3x3_rr2_rank",
            "r3x3_rr2_df",
            "r3x3_rr2_chi2",
            "rob_desc_ok",
            "cl1_Nclust",
            "cl12_Nclust",
            "cl12_Nclust1",
            "cl12_Nclust2",
            "cl12_psd0_chi2",
            "cl12_psda_chi2",
            "scl_Nclust",
            "scl_chi2",
            "part_K3",
            "part_macro_ok",
            "nocons_cons",
            "nocons_K3",
            "nocons_chi2",
            "small_iid_chi2",
            "small_wald_chi2",
            "small_rob_chi2",
            "small_rob_w_chi2",
            "small_cl1_chi2",
            "center_rob_chi2",
            "center_cl1_chi2",
            "swap_K1",
            "swap_K2",
            "swap_chi2",
            "swap_small_w_chi2",
            "unp_11_chi2",
            "unp_12_chi2",
            "coll_K2",
            "coll_df",
            "coll_chi2",
            "ts_N",
            "ts_chi2",
            "fv_K2",
            "fv_chi2",
            "fv_part_K3",
            "fv_part_chi2",
            "e_preserved",
            "shadow_flag",
            "shadow_args_ok",
            "after_drop_chi2",
        ]))
        .require_matrices(matrices(&[
            "S_1x2",
            "V_1x2",
            "EV_1x2",
            "CC_1x2",
            "RK_1x2",
            "S_2x3",
            "V_2x3",
            "RK_2x3",
            "RK_2x3_null",
            "RK_2x3_full",
            "S_2x3_wald",
            "V_2x3_wald",
            "RK_2x3_wald",
            "RK_3x3_rob",
            "RK_3x3_rob_wald",
            "S_rob",
            "V_rob",
            "RK_rob",
            "S_rob_w",
            "V_rob_w",
            "RK_rob_w",
            "S_cl1",
            "V_cl1",
            "RK_cl1",
            "RK_cl12",
            "RK_part_rob",
        ]));
    run(&case);
}

#[test]
fn wave2i_ranktest_hac_weights_errors_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set obs 80
gen int id = ceil(_n / 10)
bysort id: gen int t = _n
xtset id t
gen double z1 = sin(_n * 0.4) + 0.1 * id
gen double z2 = cos(_n * 0.6) - 0.1 * t
gen double z3 = sin(_n * 1.1) + cos(_n * 0.2)
gen double w1 = cos(_n * 0.9)
gen double y1 = 1.0 + 0.8 * z1 - 0.5 * z2 + 0.2 * z3 + 0.4 * w1 + 0.3 * sin(_n * 1.7)
gen double y2 = -0.5 + 0.3 * z1 + 0.9 * z2 - 0.4 * z3 - 0.2 * w1 + 0.25 * cos(_n * 1.9)
gen int cl1 = mod(_n, 10) + 1
gen double aw = 1 + 0.2 * cl1
gen int fw = mod(_n, 3) + 1

* 1. Panel AC, HAC, HAC Wald, HAC center, all 8 kernels
ranktest (y1 y2) (z1 z2 z3), bw(3)
scalar ac_bw3_chi2 = r(chi2)
matrix S_ac_bw3 = r(S)
matrix V_ac_bw3 = r(V)

ranktest (y1 y2) (z1 z2 z3), bw(3) robust
scalar hac_bw3_chi2 = r(chi2)
matrix S_hac_bw3 = r(S)
matrix V_hac_bw3 = r(V)

ranktest (y1 y2) (z1 z2 z3), bw(3) robust wald
scalar hac_bw3_wald_chi2 = r(chi2)

ranktest (y1 y2) (z1 z2 z3), bw(3) robust center
scalar hac_bw3_center_chi2 = r(chi2)

ranktest (y1 y2) (z1 z2 z3), bw(3) kernel(parzen)
scalar k_par_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3), bw(3) kernel(truncated)
scalar k_tru_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3), bw(3) kernel(thann)
scalar k_thann_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3), bw(3) kernel(thamm)
scalar k_thamm_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3), bw(3) kernel(qs)
scalar k_qs_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3), bw(3) kernel(dan)
scalar k_dan_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3), bw(3) kernel(tent)
scalar k_ten_chi2 = r(chi2)

* 2. Panel Driscoll-Kraay cluster(t) bw(3) & Thompson cluster(id t) bw(3)
ranktest (y1 y2) (z1 z2 z3), cluster(t) bw(3)
scalar dk_chi2 = r(chi2)
scalar dk_Nclust = r(N_clust)

ranktest (y1 y2) (z1 z2 z3), cluster(id t) bw(3)
scalar thomp_chi2 = r(chi2)
scalar thomp_Nclust = r(N_clust)
scalar thomp_Nclust1 = r(N_clust1)
scalar thomp_Nclust2 = r(N_clust2)

* 3. Pure time series (tsset without panel)
preserve
gen int ts = _n
tsset ts
ranktest (y1 y2) (z1 z2 z3), bw(3)
scalar ts_ac_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3), bw(3) robust
scalar ts_hac_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3), bw(3) robust wald
scalar ts_hac_w_chi2 = r(chi2)
restore

* 4. Weights (aw, fw, pw, iw)
ranktest (y1 y2) (z1 z2 z3) [aw=aw]
scalar aw_iid_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3) [aw=aw], robust
scalar aw_rob_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3) [aw=aw], cluster(cl1)
scalar aw_cl1_chi2 = r(chi2)

ranktest (y1 y2) (z1 z2 z3) [fw=fw]
scalar fw_iid_N = r(N)
scalar fw_iid_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3) [fw=fw], robust
scalar fw_rob_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3) [fw=fw], cluster(cl1)
scalar fw_cl1_chi2 = r(chi2)

ranktest (y1 y2) (z1 z2 z3) [pw=aw]
scalar pw_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3) [pw=aw], cluster(cl1)
scalar pw_cl1_chi2 = r(chi2)

ranktest (y1 y2) (z1 z2 z3) [iw=aw]
scalar iw_iid_N = r(N)
scalar iw_iid_chi2 = r(chi2)

* 5. version and fail-closed errors
ranktest, version
scalar ver_ok = ("`r(version)'" == "02.0.04")

capture ranktest (y1 y2) (z1 z2 z3) [iw=aw], robust
scalar rc_iw_rob = _rc
capture ranktest (y1 y2) (z1 z2 z3) [iw=aw], cluster(cl1)
scalar rc_iw_cl = _rc
capture ranktest
scalar rc_empty = _rc
capture ranktest (y1) z1
scalar rc_paren_unp = _rc
capture ranktest y1 z1 z2
scalar rc_three_unp = _rc
capture ranktest (y1) (z1 z2), full null
scalar rc_full_null = _rc
capture ranktest (y1) (z1 z2), kernel(parzen)
scalar rc_kern_nobw = _rc
capture ranktest (y1 y2) (z1 z2 z3), bw(3) cluster(id)
scalar rc_bw_cl_id = _rc
capture ranktest (y1) (y1 z1)
scalar rc_overlap = _rc
capture bysort id: ranktest (y1) (z1 z2)
scalar rc_by_nonzero = (_rc != 0)
preserve
xtset, clear
capture ranktest (y1) (z1 z2), bw(3)
scalar rc_bw_notsset = _rc
restore
* @OBSERVE
"#;

    let case = DiffCase::new("wave2i_ranktest_hac_weights_errors_parity", script)
        .require_addons(["ranktest"])
        .require_scalars(scalars(&[
            "ac_bw3_chi2",
            "hac_bw3_chi2",
            "hac_bw3_wald_chi2",
            "hac_bw3_center_chi2",
            "k_par_chi2",
            "k_tru_chi2",
            "k_thann_chi2",
            "k_thamm_chi2",
            "k_qs_chi2",
            "k_dan_chi2",
            "k_ten_chi2",
            "dk_chi2",
            "dk_Nclust",
            "thomp_chi2",
            "thomp_Nclust",
            "thomp_Nclust1",
            "thomp_Nclust2",
            "ts_ac_chi2",
            "ts_hac_chi2",
            "ts_hac_w_chi2",
            "aw_iid_chi2",
            "aw_rob_chi2",
            "aw_cl1_chi2",
            "fw_iid_N",
            "fw_iid_chi2",
            "fw_rob_chi2",
            "fw_cl1_chi2",
            "pw_chi2",
            "pw_cl1_chi2",
            "iw_iid_N",
            "iw_iid_chi2",
            "ver_ok",
            "rc_iw_rob",
            "rc_iw_cl",
            "rc_empty",
            "rc_paren_unp",
            "rc_three_unp",
            "rc_full_null",
            "rc_kern_nobw",
            "rc_bw_cl_id",
            "rc_overlap",
            "rc_by_nonzero",
            "rc_bw_notsset",
        ]))
        .require_matrices(matrices(&[
            "S_ac_bw3",
            "V_ac_bw3",
            "S_hac_bw3",
            "V_hac_bw3",
        ]));
    run(&case);
}

#[test]
fn wave2i_r2_xtgls_regressions_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set obs 18
gen int id = ceil(_n / 6)
bysort id: gen int t = _n
xtset id t
gen double x1 = sin(_n * 0.7) + 0.3 * id
* Construct panel 2 with alternating-sign residuals so default rhotype(regress) yields |rho_2| > 1
gen double y = 1.5 + 2.0 * x1 + cond(id == 2, ((-1)^t) * (1.2 + 0.15 * t), 0.25 * sin(_n * 1.1))

* P1-1a: mixed |rho_i| >= 1 under panels(corr) corr(psar1) (2-step and igls)
xtgls y x1, panels(corr) corr(psar1)
matrix B_mix_2s = e(b)
matrix V_mix_2s = e(V)
matrix S_mix_2s = e(Sigma)
scalar mix_2s_chi2 = e(chi2)

xtgls y x1, panels(corr) corr(psar1) igls
matrix B_mix_igls = e(b)
matrix V_mix_igls = e(V)
matrix S_mix_igls = e(Sigma)
scalar mix_igls_chi2 = e(chi2)

* P1-1b: all panels |rho_i| >= 1 under panels(corr) corr(ar1)
preserve
replace y = 1.0 + 1.5 * x1 + ((-1)^t) * (1.0 + 0.25 * t) + 0.05 * id * t
xtgls y x1, panels(corr) corr(ar1)
matrix B_all_ar1 = e(b)
matrix V_all_ar1 = e(V)
matrix S_all_ar1 = e(Sigma)
scalar all_ar1_chi2 = e(chi2)
restore

* P2-6: legacy i() / t() options without xtset and persistent side effect
preserve
xtset, clear
xtgls y x1, i(id) t(t) corr(ar1)
scalar it_b1 = _b[x1]
scalar it_meta_ok = ("`e(ivar)'" == "id" & "`e(tvar)'" == "t")
xtgls y x1, panels(het)
scalar it_persisted_b1 = _b[x1]
restore

* P2-7: e(rc) = 430 on unconverged igls, 0 on converged igls
xtgls y x1, panels(het) igls iterate(1)
scalar rc_het_it1 = e(rc)
xtgls y x1, panels(corr) igls iterate(1)
scalar rc_corr_it1 = e(rc)
xtgls y x1, panels(het) igls
scalar rc_het_conv = e(rc)

* P3: e(N_miss), accepted & rejected option spellings, rhotype(nagar) T == k_slopes
preserve
replace y = . in 1/2
xtgls y x1
scalar nmiss_miss = e(N_miss)
xtgls y x1 if id <= 2
scalar nmiss_if = e(N_miss)
restore

xtgls y x1, panels(heteroscedastic)
scalar het_c_b1 = _b[x1]
xtgls y x1, corr(ar1) rho(dw)
scalar rho_alias_b1 = _b[x1]
xtgls y x1, corr(ar1) rhotype(th)
scalar rt_th_b1 = _b[x1]
xtgls y x1, panels(het) igls iterate(3) tol(0)
scalar tol0_rc = e(rc)
xtgls y x1, panels(het) igls iterate(3) tol(-1)
scalar tolneg_rc = e(rc)

capture xtgls y x1, correlation(ar1)
scalar rc_correlation = _rc
capture xtgls y x1, noc
scalar rc_noc = _rc
capture xtgls y x1, noco
scalar rc_noco = _rc
xtgls y x1, nocon
scalar nocon_df = e(df)
capture xtgls y x1, corr(ar1) rhotype(DW)
scalar rc_rt_DW = _rc
capture xtgls y x1, rhotype(dw)
scalar rc_rt_nocorr = _rc
capture xtgls y x1, noheader
scalar rc_noheader = _rc

preserve
keep if t <= 2
gen double x2 = cos(_n * 0.8)
capture xtgls y x1 x2, corr(psar1) rhotype(nagar)
scalar rc_nagar_psar1 = _rc
capture xtgls y x1 x2, corr(ar1) rhotype(nagar)
scalar rc_nagar_ar1 = _rc
restore
* @OBSERVE
"#;

    let case = DiffCase::new("wave2i_r2_xtgls_regressions_parity", script)
        .require_scalars(scalars(&[
            "mix_2s_chi2",
            "mix_igls_chi2",
            "all_ar1_chi2",
            "it_b1",
            "it_meta_ok",
            "it_persisted_b1",
            "rc_het_it1",
            "rc_corr_it1",
            "rc_het_conv",
            "nmiss_miss",
            "nmiss_if",
            "het_c_b1",
            "rho_alias_b1",
            "rt_th_b1",
            "tol0_rc",
            "tolneg_rc",
            "rc_correlation",
            "rc_noc",
            "rc_noco",
            "nocon_df",
            "rc_rt_DW",
            "rc_rt_nocorr",
            "rc_noheader",
            "rc_nagar_psar1",
            "rc_nagar_ar1",
        ]))
        .require_matrices(matrices(&[
            "B_mix_2s",
            "V_mix_2s",
            "S_mix_2s",
            "B_mix_igls",
            "V_mix_igls",
            "S_mix_igls",
            "B_all_ar1",
            "V_all_ar1",
            "S_all_ar1",
        ]));
    run(&case);
}

#[test]
fn wave2i_r2_ranktest_regressions_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set obs 80
gen int id = ceil(_n / 8)
bysort id: gen int t = _n
xtset id t
gen int cl1 = cond(id <= 3, 1, cond(id <= 7, 2, 3))
gen int cl2 = cond(t <= 3, 1, cond(t <= 6, 2, 3))
gen int cl3 = mod(_n, 4) + 1
gen double z1 = sin(_n * 0.4) + 0.1 * id
gen double z2 = cos(_n * 0.6) - 0.1 * t
gen double z3 = sin(_n * 1.1) + cos(_n * 0.2)
gen double w1 = cos(_n * 0.9)
gen double y1 = 1.0 + 0.8 * z1 - 0.5 * z2 + 0.2 * z3 + 0.4 * w1 + 0.3 * sin(_n * 1.7)
gen double y2 = -0.5 + 0.3 * z1 + 0.9 * z2 - 0.4 * z3 - 0.2 * w1 + 0.25 * cos(_n * 1.9)
gen double aw = 1.0 + 0.4 * abs(sin(_n * 0.5))
gen int fw = mod(_n, 3) + 1

* P2-3: center across 2-way cluster (both orders), DK, Thompson, and aw/pw/fw
ranktest (y1) (z1 z2), cluster(cl1 cl2) center
matrix S_cl12_c = r(S)
scalar chi2_cl12_c = r(chi2)

ranktest (y1) (z1 z2), cluster(cl2 cl1) center
matrix S_cl21_c = r(S)
scalar chi2_cl21_c = r(chi2)

ranktest (y1) (z1 z2), cluster(t) bw(3) center
matrix S_dk_c = r(S)
scalar chi2_dk_c = r(chi2)

ranktest (y1) (z1 z2), cluster(id t) bw(3) center
matrix S_thomp_c = r(S)
scalar chi2_thomp_c = r(chi2)

ranktest (y1) (z1 z2) [aw=aw], robust center
matrix S_aw_rob_c = r(S)
scalar chi2_aw_rob_c = r(chi2)

ranktest (y1) (z1 z2) [aw=aw], cluster(cl1) center
matrix S_aw_cl1_c = r(S)
scalar chi2_aw_cl1_c = r(chi2)

ranktest (y1) (z1 z2) [aw=aw], cluster(cl1 cl2) center
matrix S_aw_cl12_c = r(S)
scalar chi2_aw_cl12_c = r(chi2)

ranktest (y1) (z1 z2) [aw=aw], bw(3) robust center
matrix S_aw_hac_c = r(S)
scalar chi2_aw_hac_c = r(chi2)

ranktest (y1) (z1 z2) [aw=aw], cluster(id t) bw(3) center
matrix S_aw_thomp_c = r(S)
scalar chi2_aw_thomp_c = r(chi2)

ranktest (y1) (z1 z2) [pw=aw], robust center
scalar chi2_pw_rob_c = r(chi2)

ranktest (y1) (z1 z2) [fw=fw], robust center
matrix S_fw_rob_c = r(S)
scalar chi2_fw_rob_c = r(chi2)

ranktest (y1) (z1 z2) [fw=fw], cluster(cl1) center
matrix S_fw_cl1_c = r(S)
scalar chi2_fw_cl1_c = r(chi2)

ranktest (y1) (z1 z2) [fw=fw], cluster(cl1 cl2) center
matrix S_fw_cl12_c = r(S)
scalar chi2_fw_cl12_c = r(chi2)

ranktest (y1) (z1 z2) [fw=fw], bw(3) robust center
matrix S_fw_hac_c = r(S)
scalar chi2_fw_hac_c = r(chi2)

ranktest (y1) (z1 z2) [fw=fw], cluster(id t) bw(3) center
matrix S_fw_thomp_c = r(S)
scalar chi2_fw_thomp_c = r(chi2)

* P2-4: weighted AC (bw() without robust)
ranktest (y1) (z1 z2) [aw=aw], bw(3)
matrix S_aw_ac = r(S)
scalar chi2_aw_ac = r(chi2)

ranktest (y1) (z1 z2) [fw=fw], bw(3)
matrix S_fw_ac = r(S)
scalar chi2_fw_ac = r(chi2)

* P2-5: canonical correlation == 1 skipping & small-N r(3000)
ranktest (y1 y2) (y1 z1)
scalar ovlp_partial_rank = r(rank)
scalar ovlp_partial_df = r(df)
scalar ovlp_partial_chi2 = r(chi2)

gen double ydup = 2.0 * y1
ranktest (ydup z3) (y1 y2 z2)
scalar xcoll_rank = r(rank)
scalar xcoll_df = r(df)
scalar xcoll_chi2 = r(chi2)

capture ranktest (ydup) (y1 y2)
scalar rc_all_unity = _rc

capture ranktest (y1 y2) (z1 z2 z3) in 1/4
scalar rc_smalln_4 = _rc
ranktest (y1 y2) (z1 z2 z3) in 1/5
scalar smalln_5_chi2 = r(chi2)
ranktest (y1 y2) (z1 z2 z3) in 1/4, nocons
scalar smalln_4_noc_chi2 = r(chi2)
capture ranktest (y1 y2) (z1 z2 z3) in 1/3, nocons
scalar rc_smalln_3_noc = _rc

* P2-2 & P3: accepted spellings, dofminus, tvar/ivar, 3-way cluster, metadata & rejections
ranktest (y1 y2) (z1 z2 z3), nullrank
scalar sp_nullrank = r(rank)
ranktest (y1 y2) (z1 z2 z3), fullrank
scalar sp_fullrank = r(rank)
ranktest (y1 y2) (z1 z2 z3), all
scalar sp_all_chi2 = r(chi2)
ranktest (y1) (z1 z2), noc norobust partial()
scalar sp_noc_norob_chi2 = r(chi2)
ranktest (y1) (z1 z2), bw(2.5) kernel(qua) tvar(t) ivar(id)
scalar sp_qua_chi2 = r(chi2)
scalar sp_qua_v2_ok = ("`r(vcedesc2)'" == "Kernel: Quadratic Spectral   Bandwidth: 2.5")
ranktest (y1) (z1 z2), bw(2.5) kernel(quadratic spectral)
scalar sp_qs_space_chi2 = r(chi2)
ranktest (y1) (z1 z2), dofminus(2)
scalar dof2_chi2 = r(chi2)
ranktest (y1) (z1 z2), dofminus(2) small
scalar dof2_small_chi2 = r(chi2)
scalar small_macro_ok = ("`r(small)'" == "small")
ranktest (y1 y2) (z1 z2 z3), rr(1) null
scalar rr_wins_rank = r(rank)
scalar rr_scalar = r(rr)
ranktest (y1) (z1 z2), cluster(t id) bw(3)
scalar tid_nc1 = r(N_clust1)
scalar tid_nc2 = r(N_clust2)
scalar tid_vdesc_ok = ("`r(vcedesc2)'" == "and kernel-robust to common correlated disturbances" ///
    & "`r(vcedesc3)'" == "Kernel: Bartlett   Bandwidth: 3")
ranktest (y1) (z1 z2), cluster(cl1 cl2 cl3)
scalar cl3_nc1 = r(N_clust1)
scalar cl3_nc2 = r(N_clust2)
scalar cl3_chi2 = r(chi2)

gen double zdup = 3.0 * z1
ranktest (y1) (z1 zdup z2)
scalar collin_meta_ok = ("`r(collin)'" == "zdup" & "`r(varlist2)'" == "z1 zdup z2" & r(K2) == 2)

* Rejections & clearing stale r() on error
capture ranktest (y1) (z1 z2), notable
scalar rc_notable = _rc
capture ranktest (y1) (z1 z2), r
scalar rc_opt_r = _rc
scalar stale_cleared = missing(r(chi2))
capture ranktest (y1) (z1 z2), ro
scalar rc_opt_ro = _rc
capture ranktest (y1) (z1 z2), cl(cl1)
scalar rc_opt_cl = _rc
capture ranktest (y1) (z1 z2), clust(cl1)
scalar rc_opt_clust = _rc
capture ranktest (y1) (z1 z2), kern(bar) bw(2)
scalar rc_opt_kern = _rc
capture ranktest (y1) (z1 z2), ROBUST
scalar rc_opt_upper = _rc
capture ranktest (y1) (z1 z2), robust norobust
scalar rc_rob_norob = _rc
capture ranktest (y1) (z1 z2), partial(w1) partial(z3)
scalar rc_dup_partial = _rc
capture ranktest (y1 y2) (z1 z2 z3), rr(3)
scalar rc_rr_oob = _rc
capture ranktest (y1) (z1 z2), bw(2) tvar(cl1)
scalar rc_bad_tvar = _rc
* @OBSERVE
"#;

    let case = DiffCase::new("wave2i_r2_ranktest_regressions_parity", script)
        .require_addons(["ranktest"])
        .require_scalars(scalars(&[
            "chi2_cl12_c",
            "chi2_cl21_c",
            "chi2_dk_c",
            "chi2_thomp_c",
            "chi2_aw_rob_c",
            "chi2_aw_cl1_c",
            "chi2_aw_cl12_c",
            "chi2_aw_hac_c",
            "chi2_aw_thomp_c",
            "chi2_pw_rob_c",
            "chi2_fw_rob_c",
            "chi2_fw_cl1_c",
            "chi2_fw_cl12_c",
            "chi2_fw_hac_c",
            "chi2_fw_thomp_c",
            "chi2_aw_ac",
            "chi2_fw_ac",
            "ovlp_partial_rank",
            "ovlp_partial_df",
            "ovlp_partial_chi2",
            "xcoll_rank",
            "xcoll_df",
            "xcoll_chi2",
            "rc_all_unity",
            "rc_smalln_4",
            "smalln_5_chi2",
            "smalln_4_noc_chi2",
            "rc_smalln_3_noc",
            "sp_nullrank",
            "sp_fullrank",
            "sp_all_chi2",
            "sp_noc_norob_chi2",
            "sp_qua_chi2",
            "sp_qua_v2_ok",
            "sp_qs_space_chi2",
            "dof2_chi2",
            "dof2_small_chi2",
            "small_macro_ok",
            "rr_wins_rank",
            "rr_scalar",
            "tid_nc1",
            "tid_nc2",
            "tid_vdesc_ok",
            "cl3_nc1",
            "cl3_nc2",
            "cl3_chi2",
            "collin_meta_ok",
            "rc_notable",
            "rc_opt_r",
            "stale_cleared",
            "rc_opt_ro",
            "rc_opt_cl",
            "rc_opt_clust",
            "rc_opt_kern",
            "rc_opt_upper",
            "rc_rob_norob",
            "rc_dup_partial",
            "rc_rr_oob",
            "rc_bad_tvar",
        ]))
        .require_matrices(matrices(&[
            "S_cl12_c",
            "S_cl21_c",
            "S_dk_c",
            "S_thomp_c",
            "S_aw_rob_c",
            "S_aw_cl1_c",
            "S_aw_cl12_c",
            "S_aw_hac_c",
            "S_aw_thomp_c",
            "S_fw_rob_c",
            "S_fw_cl1_c",
            "S_fw_cl12_c",
            "S_fw_hac_c",
            "S_fw_thomp_c",
            "S_aw_ac",
            "S_fw_ac",
        ]));
    run(&case);
}

#[test]
fn wave2i_r2_shadow_recursion_ado_context_and_matsize() {
    use rustata_kernel::session::{StataScalar, StataSession};

    let scalar_f64 = |session: &StataSession, name: &str| -> Option<f64> {
        match session.scalar(name)? {
            StataScalar::Float(v) => Some(*v),
            _ => None,
        }
    };

    // Direct and indirect recursion through `ranktest` shadow runner must return an
    // error catchable by `capture` instead of overflowing the Rust call stack.
    let mut session = StataSession::new(std::env::temp_dir());
    let rec_script = r#"
program define ranktest
    ranktest `0'
end
capture ranktest x y
scalar rc_direct = _rc
program drop ranktest

program define wrap_rt
    ranktest `0'
end
program define ranktest
    wrap_rt `0'
end
capture ranktest x y
scalar rc_indirect = _rc
"#;
    session
        .run_script(rec_script)
        .expect("recursion script should unwind cleanly");
    assert_eq!(scalar_f64(&session, "rc_direct"), Some(198.0));
    assert_eq!(scalar_f64(&session, "rc_indirect"), Some(198.0));

    // Project-local `ranktest.ado` calling a private subprogram in the same `.ado` file
    // must resolve its private subprogram via `push_ado_context`.
    let td = tempfile::tempdir().expect("tempdir");
    let ado_path = td.path().join("ranktest.ado");
    std::fs::write(
        &ado_path,
        "program define ranktest, rclass\n    _rt_private_helper `0'\n    return scalar from_helper = r(val)\nend\nprogram define _rt_private_helper, rclass\n    return scalar val = 777\nend\n",
    )
    .expect("write local ranktest.ado");
    let mut ado_session = StataSession::new(td.path());
    let ado_script = format!(
        "adopath ++ \"{}\"\nranktest foo\nscalar got_val = r(from_helper)\n",
        td.path().display()
    );
    ado_session
        .run_script(&ado_script)
        .expect("project-local ado private subprogram");
    assert_eq!(scalar_f64(&ado_session, "got_val"), Some(777.0));

    // `xtgls` fails closed with r(915) when `N_g > 11_000` before allocating `N_g x N_g`.
    let mut mat_session = StataSession::new(std::env::temp_dir());
    let mat_script = r#"
clear all
set obs 22002
gen long id = ceil(_n / 2)
bysort id: gen int t = _n
xtset id t
gen double x = mod(_n, 7)
gen double y = 1 + 2 * x + mod(_n, 5)
capture xtgls y x
scalar rc_matsize = _rc
"#;
    mat_session
        .run_script(mat_script)
        .expect("matsize guard script");
    assert_eq!(scalar_f64(&mat_session, "rc_matsize"), Some(915.0));
}
