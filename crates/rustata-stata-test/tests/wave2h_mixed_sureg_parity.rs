//! Clean-room synthetic differential parity tests:
//!
//! 1. `mixed` / `xtmixed` sampling weights (`[pw=exp]`, level-specific `pweight(exp)` / `pw(exp)`,
//!    `pwscale(size|effective|gk)`, 2-level and 3-level nested random intercepts & slopes,
//!    `cov(unstructured)`, `vce(robust|cluster|oim)`, `residuals(ar 1, t())` with level-2 pweight,
//!    zero/missing weights, `predict xb/reffects/fitted`, and error contracts);
//! 2. `sureg` / `reg3` equation syntax & replay parity (unparenthesized single/multi-depvar
//!    `sureg y1 y2 = x1 x2`, `sureg y1 x1 x2`, `sureg y1-y3 = x1 x2`, `sureg eq1: y1 = x1 x2`,
//!    mixed bare + parenthesized equations, parenthesized `if (...)` and factor/TS expressions
//!    `c.(x1 x2)#i.g` / `L(1/2).x1`, duplicate implicit eqname disambiguation `y1 2y1 3y1`,
//!    `sureg` replay with `corr` / `level(90)`, and error contracts).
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
        .unwrap_or_else(|e| panic!("wave2h parity failed for {}: {e:?}", case.case_id));
}

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

fn matrices(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_string()).collect()
}

#[test]
fn wave2h_mixed_pweight_2lvl_and_pwscale_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set obs 120
gen int g2 = ceil(_n / 8)
replace g2 = 1 if _n <= 5
replace g2 = 2 if _n > 5 & _n <= 15
gen int g3 = ceil(g2 / 3)
gen int sup = ceil(g3 / 2)

gen double w1 = 0.6 + 2.2 * abs(sin(_n * 0.73))
gen double w2 = 1.0 + 0.3 * g2 + 0.1 * mod(g2, 4)
gen double u2 = 1.1 * cos(g2 * 0.85)
gen double u2s = 0.85 * sin(g2 * 2.3 + 0.7)
gen double x1 = sin(_n * 0.41) + 0.4 * cos(_n * 0.17)
gen double x2 = cos(_n * 0.53) - 0.3 * sin(_n * 0.29)
gen double eps = 0.9 * sin(_n * 1.37) + 0.6 * cos(_n * 2.11)
gen double y = 2.0 + 1.5 * x1 - 0.8 * x2 + u2 + u2s * x1 + eps

* 1. 2-level random intercept with obs-level [pw=w1] (unscaled)
mixed y x1 x2 [pw=w1] || g2:
matrix B_pw1 = e(b)
matrix V_pw1 = e(V)
matrix Ng_pw1 = e(N_g)
scalar N_pw1 = e(N)
scalar ll_pw1 = e(ll)
scalar Ncl_pw1 = e(N_clust)
scalar rk_pw1 = e(rank)
scalar chi2_pw1 = e(chi2)
scalar p_pw1 = e(p)
scalar meta_pw1 = ("`e(vce)'" == "cluster" & "`e(vcetype)'" == "Robust" & "`e(clustvar)'" == "g2" & "`e(wtype)'" == "pweight" & "`e(wexp)'" == "= w1" & "`e(pwscale)'" == "" & "`e(title)'" == "Mixed-effects regression" & missing(e(ll_c)))

* 2. pwscale(size), pwscale(effective), pwscale(eff), pwscale(gk)
mixed y x1 x2 [pw=w1] || g2:, pwscale(size)
matrix B_size = e(b)
matrix V_size = e(V)
scalar ll_size = e(ll)
scalar meta_size = ("`e(pwscale)'" == "size")

mixed y x1 x2 [pw=w1] || g2:, pwscale(effective)
matrix B_eff = e(b)
matrix V_eff = e(V)
scalar ll_eff = e(ll)
scalar meta_eff = ("`e(pwscale)'" == "effective")

mixed y x1 x2 [pw=w1] || g2:, pwscale(eff)
scalar ll_eff_abbr = e(ll)
scalar meta_eff_abbr = ("`e(pwscale)'" == "eff")

mixed y x1 x2 [pw=w1] || g2:, pwscale(gk)
matrix B_gk = e(b)
matrix V_gk = e(V)
scalar ll_gk = e(ll)
scalar meta_gk = ("`e(pwscale)'" == "gk")

* 3. Combined obs-level [pw=w1] + level-2 pweight(w2) across all scaling modes + predict
mixed y x1 x2 [pw=w1] || g2:, pweight(w2)
matrix B_pw12 = e(b)
matrix V_pw12 = e(V)
scalar ll_pw12 = e(ll)
scalar meta_pw12 = ("`e(pweight1)'" == "w2" & "`e(wtype)'" == "pweight")

mixed y x1 x2 [pw=w1] || g2:, pweight(w2) pwscale(size)
matrix B_pw12_sz = e(b)
matrix V_pw12_sz = e(V)
scalar ll_pw12_sz = e(ll)
predict double p_xb, xb
predict double p_re, reffects
predict double p_fit, fitted
scalar pred_xb1 = p_xb[1]
scalar pred_re1 = p_re[1]
scalar pred_re6 = p_re[6]
scalar pred_fit1 = p_fit[1]
scalar pred_fit6 = p_fit[6]

mixed y x1 x2 [pw=w1] || g2:, pweight(w2) pwscale(effective)
matrix B_pw12_ef = e(b)
scalar ll_pw12_ef = e(ll)

mixed y x1 x2 [pw=w1] || g2:, pweight(w2) pwscale(gk)
matrix B_pw12_gk = e(b)
matrix V_pw12_gk = e(V)
scalar ll_pw12_gk = e(ll)

* 4. Level-2 pweight(w2) only (no obs-level weight)
mixed y x1 x2 || g2:, pweight(w2)
matrix B_pw2 = e(b)
matrix V_pw2 = e(V)
scalar ll_pw2 = e(ll)
scalar meta_pw2 = ("`e(wtype)'" == "" & "`e(wexp)'" == "" & "`e(pweight1)'" == "w2" & "`e(vce)'" == "cluster" & "`e(vcetype)'" == "Robust")

* 5. Random intercept + slope cov(unstructured) with abbreviated pw(w2) + pwscale(size)
mixed y x1 x2 [pw=w1] || g2: x1, cov(unstructured) pw(w2) pwscale(size)
matrix B_rs_un = e(b)
matrix V_rs_un = e(V)
scalar ll_rs_un = e(ll)

* 6. Explicit vce(cluster sup) & explicit vce(oim) with pweight
mixed y x1 x2 [pw=w1] || g2:, pweight(w2) vce(cluster sup)
matrix V_cl_sup = e(V)
scalar Ncl_sup = e(N_clust)
scalar meta_cl_sup = ("`e(clustvar)'" == "sup" & "`e(vce)'" == "cluster" & "`e(vcetype)'" == "Robust")

mixed y x1 x2 [pw=w1] || g2:, vce(oim)
matrix B_oim = e(b)
matrix V_oim = e(V)
scalar ll_oim = e(ll)
scalar meta_oim = ("`e(vce)'" == "" & "`e(vcetype)'" == "" & missing(e(ll_c)))

* 7. xtmixed alias & pwscale() in fixed-equation options
xtmixed y x1 [pw=w1] || g2:, pweight(w2)
scalar ll_xt = e(ll)
scalar meta_xt = ("`e(cmd)'" == "xtmixed" & "`e(pweight1)'" == "w2")

mixed y x1 [pw=w1], level(90) pwscale(size) || g2:
scalar ll_fixopt = e(ll)
scalar meta_fixopt = ("`e(pwscale)'" == "size")

mixed y x1, reml level(90) || g2:
scalar ll_fix_reml = e(ll)
scalar meta_fix_reml = ("`e(method)'" == "REML")

* 8. if / in / [pw=...] placed after `|| level:` and trailing `||, global_opts`
mixed y x1 [pw=w1] || g2: if x2 > 0
matrix B_if_post = e(b)
matrix V_if_post = e(V)
scalar N_if_post = e(N)
scalar ll_if_post = e(ll)

mixed y x1 || g2: x1 [pw=w1] if x2 > 0, cov(un) pweight(w2)
matrix B_rs_post = e(b)
scalar N_rs_post = e(N)
scalar ll_rs_post = e(ll)

mixed y x1 || g2: if x2 > 0 [pw=w1]
scalar N_if_pw_post = e(N)
scalar ll_if_pw_post = e(ll)

mixed y x1 [pw=w1] || g2: in 1/80
scalar N_in_post = e(N)
scalar ll_in_post = e(ll)

mixed y x1 [pw=w1] || g2:, pweight(w2) ||, pwscale(size)
scalar ll_trail_opts = e(ll)
scalar meta_trail_opts = ("`e(pwscale)'" == "size" & "`e(pweight1)'" == "w2" & "`e(marginswtype)'" == "pweight" & "`e(marginswexp)'" == "= (w1)*(w2)")

* 9. P1-1: repeated level variable with pweight() on a later equation & pwscale()
mixed y x1 x2 || g2: || g2: x2, nocons pweight(w2)
matrix B_rep_pw2 = e(b)
matrix V_rep_pw2 = e(V)
scalar ll_rep_pw2 = e(ll)
scalar meta_rep_pw2 = ("`e(pweight1)'" == "w2" & "`e(pweight2)'" == "" & "`e(marginswtype)'" == "pweight" & "`e(marginswexp)'" == "= (w2)")

mixed y x1 x2 [pw=w1] || g2: x1, nocons || g2: x2, nocons pweight(w2)
matrix B_rep_pw12 = e(b)
matrix V_rep_pw12 = e(V)
scalar ll_rep_pw12 = e(ll)
scalar meta_rep_pw12 = ("`e(pweight1)'" == "w2" & "`e(pweight2)'" == "" & "`e(marginswexp)'" == "= (w1)*(w2)")

mixed y x1 x2 [pw=w1] || g2: || g2: x2, nocons pwscale(size)
matrix B_rep_pws = e(b)
scalar ll_rep_pws = e(ll)
scalar meta_rep_pws = ("`e(pwscale)'" == "size")

* 10. P1-2: exact weighted predict, reses under vce(oim)
mixed y x1 [pw=w1] || g2:, pweight(w2) vce(oim)
predict double re_o12, reffects reses(se_o12)
scalar re_o12_1 = re_o12[1]
scalar se_o12_1 = se_o12[1]
scalar se_o12_6 = se_o12[6]

mixed y x1 || g2:, pweight(w2) vce(oim)
predict double se_o2, reses
scalar se_o2_1 = se_o2[1]
scalar se_o2_6 = se_o2[6]

mixed y x1 [pw=w1] || g2: x1, cov(un) pweight(w2) vce(oim)
predict double re_oun1 re_oun2, reffects reses(se_oun1 se_oun2)
scalar se_oun1_1 = se_oun1[1]
scalar se_oun2_1 = se_oun2[1]

* 11. P1-3: margins after obs-only [pw=w1] matches Stata
gen int grp3 = mod(_n, 3)
mixed y x1 i.grp3 [pw=w1] || g2:
margins grp3
matrix M_pw1 = r(b)
matrix MV_pw1 = r(V)
"#;

    let case = DiffCase::new("wave2h_mixed_pweight_2lvl_and_pwscale_parity", script)
        .require_scalars(scalars(&[
            "N_pw1",
            "ll_pw1",
            "Ncl_pw1",
            "rk_pw1",
            "chi2_pw1",
            "p_pw1",
            "meta_pw1",
            "ll_size",
            "meta_size",
            "ll_eff",
            "meta_eff",
            "ll_eff_abbr",
            "meta_eff_abbr",
            "ll_gk",
            "meta_gk",
            "ll_pw12",
            "meta_pw12",
            "ll_pw12_sz",
            "pred_xb1",
            "pred_re1",
            "pred_re6",
            "pred_fit1",
            "pred_fit6",
            "ll_pw12_ef",
            "ll_pw12_gk",
            "ll_pw2",
            "meta_pw2",
            "ll_rs_un",
            "Ncl_sup",
            "meta_cl_sup",
            "ll_oim",
            "meta_oim",
            "ll_xt",
            "meta_xt",
            "ll_fixopt",
            "meta_fixopt",
            "ll_fix_reml",
            "meta_fix_reml",
            "N_if_post",
            "ll_if_post",
            "N_rs_post",
            "ll_rs_post",
            "N_if_pw_post",
            "ll_if_pw_post",
            "N_in_post",
            "ll_in_post",
            "ll_trail_opts",
            "meta_trail_opts",
            "ll_rep_pw2",
            "meta_rep_pw2",
            "ll_rep_pw12",
            "meta_rep_pw12",
            "ll_rep_pws",
            "meta_rep_pws",
            "re_o12_1",
            "se_o12_1",
            "se_o12_6",
            "se_o2_1",
            "se_o2_6",
            "se_oun1_1",
            "se_oun2_1",
        ]))
        .require_matrices(matrices(&[
            "B_pw1",
            "V_pw1",
            "Ng_pw1",
            "B_size",
            "V_size",
            "B_eff",
            "V_eff",
            "B_gk",
            "V_gk",
            "B_pw12",
            "V_pw12",
            "B_pw12_sz",
            "V_pw12_sz",
            "B_pw12_ef",
            "B_pw12_gk",
            "V_pw12_gk",
            "B_pw2",
            "V_pw2",
            "B_rs_un",
            "V_rs_un",
            "V_cl_sup",
            "B_oim",
            "V_oim",
            "B_if_post",
            "V_if_post",
            "B_rs_post",
            "B_rep_pw2",
            "V_rep_pw2",
            "B_rep_pw12",
            "V_rep_pw12",
            "B_rep_pws",
            "M_pw1",
            "MV_pw1",
        ]))
        .tolerances(1e-4, 1e-4);
    run(&case);
}

#[test]
fn wave2h_mixed_pweight_3lvl_ar1_and_edges_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set obs 120
gen int g2 = ceil(_n / 8)
replace g2 = 1 if _n <= 5
replace g2 = 2 if _n > 5 & _n <= 15
gen int g3 = ceil(g2 / 3)
bysort g2: gen int t = _n
gen int f = mod(_n, 3)

gen double w1 = 0.6 + 2.2 * abs(sin(_n * 0.73))
gen double w2 = 1.0 + 0.3 * g2 + 0.1 * mod(g2, 4)
gen double w3 = 0.8 + 0.5 * g3
gen double w_one = 1.0
gen double w_const = 2.0
gen double w1_z1 = cond(_n == 1, 0, w1)
gen double w1_zg = cond(g2 == 1, 0, w1)
gen double w1_miss = cond(_n == 1, ., w1)
gen double w1_neg = cond(_n == 1, -0.5, w1)
gen double w2_bad = w2 + 0.1 * (_n == 1)
gen double w2_zero = cond(g2 == 1, 0, w2)
gen double w2_neg = cond(g2 == 1, -1, w2)
gen double w2_miss = cond(g2 == 1, ., w2)
gen int fw = 1 + mod(g3, 3)

gen double u3 = 0.9 * sin(g3 * 1.1)
gen double u3s = 0.75 * cos(g3 * 1.9 + 0.3)
gen double u2 = 1.1 * cos(g2 * 0.85)
gen double u2s = 0.8 * sin(g2 * 2.1 + 0.5)
gen double x1 = sin(_n * 0.41) + 0.4 * cos(_n * 0.17)
gen double x2 = cos(_n * 0.53) - 0.3 * sin(_n * 0.29)
gen double eps = 0.9 * sin(_n * 1.37) + 0.6 * cos(_n * 2.11)
gen double y = 2.0 + 1.5 * x1 - 0.8 * x2 + u3 + u2 + eps
gen double y_rs = 2.0 + 1.5 * x1 - 0.8 * x2 + u3 + u3s * x1 + u2 + u2s * x2 + 0.4 * eps
gen double y_rep = 2.0 + 1.5 * x1 - 0.8 * x2 + u3 + u3s * x1 + 0.6 * cos(g3 * 2.7) * x2 + u2 + 0.7 * sin(g2 * 1.5) * x1 + u2s * x2 + 0.4 * eps
gen double w_int = 1 + mod(_n, 3)

* 1. 3-level nested model with weights at all 3 levels
mixed y x1 x2 [pw=w1] || g3:, pweight(w3) || g2:, pweight(w2)
matrix B_3lvl = e(b)
matrix V_3lvl = e(V)
scalar ll_3lvl = e(ll)
scalar Ncl_3lvl = e(N_clust)
scalar meta_3lvl = ("`e(pweight1)'" == "w3" & "`e(pweight2)'" == "w2" & "`e(clustvar)'" == "g3" & "`e(wtype)'" == "pweight")

* 2. 3-level random slopes with weights at all 3 levels
mixed y_rs x1 x2 [pw=w1] || g3: x1, pweight(w3) || g2: x2, pweight(w2)
matrix B_3rs = e(b)
scalar ll_3rs = e(ll)

* 3. 3-level with inner-level pweight only
mixed y x1 x2 || g3: || g2:, pweight(w2)
matrix B_3w2 = e(b)
scalar ll_3w2 = e(ll)
scalar meta_3w2 = ("`e(pweight1)'" == "" & "`e(pweight2)'" == "w2" & "`e(wtype)'" == "")

* 4. Level-2 pweight + AR(1) residuals
mixed y x1 || g2:, pweight(w2) residuals(ar 1, t(t))
matrix B_ar1 = e(b)
scalar ll_ar1 = e(ll)

* 5. Zero obs-level weight kept in N and pwscale(size); missing obs/level weights excluded; expression pweight; factor vars
mixed y x1 [pw=w1_z1] || g2:, pwscale(size)
scalar N_z1 = e(N)
scalar ll_z1 = e(ll)

mixed y x1 [pw=w1_zg] || g2:
scalar N_zg = e(N)
scalar ll_zg = e(ll)

mixed y x1 [pw=w1_zg] || g2:, pwscale(gk)
scalar ll_zg_gk = e(ll)
scalar Ncl_zg_gk = e(N_clust)
matrix V_zg_gk = e(V)

* 3-level repeated level pweight() & 3-level weighted reses (OIM)
mixed y_rep x1 x2 || g3: || g2: x1, nocons || g2: x2, nocons pweight(w2)
matrix B_3rep = e(b)
matrix V_3rep = e(V)
scalar ll_3rep = e(ll)
scalar meta_3rep = ("`e(pweight1)'" == "" & "`e(pweight2)'" == "w2" & "`e(pweight3)'" == "" & "`e(marginswexp)'" == "= (w2)")

mixed y_rep x1 x2 || g3: x1 || g3: x2, nocons pweight(w3) || g2:, pweight(w2)
matrix B_4rep = e(b)
scalar ll_4rep = e(ll)
scalar meta_4rep = ("`e(pweight1)'" == "w3" & "`e(pweight2)'" == "w2" & "`e(pweight3)'" == "" & "`e(marginswexp)'" == "= (w3)*(w2)")

mixed y x1 [pw=w1] || g3:, pweight(w3) || g2:, pweight(w2) vce(oim)
predict double r3_1 r3_2, reffects reses(s3_1 s3_2)
scalar r3_1_1 = r3_1[1]
scalar r3_2_1 = r3_2[1]
scalar s3_1_1 = s3_1[1]
scalar s3_2_1 = s3_2[1]
scalar s3_2_6 = s3_2[6]

mixed y x1 [pw=w1_miss] || g2:
scalar N_m1 = e(N)
scalar ll_m1 = e(ll)

mixed y x1 || g2:, pweight(w2_miss)
scalar N_m2 = e(N)
scalar ll_m2 = e(ll)

mixed y x1 || g2:, pweight(2*w2)
scalar ll_expr = e(ll)

mixed y x1 i.f [pw=w1] || g2:, pwscale(size)
matrix B_fv = e(b)
scalar ll_fv = e(ll)
scalar rk_fv = e(rank)

* 6. Fixed-only with pweight (OIM and unit-weight robust)
mixed y x1 [pw=w_int], vce(oim)
matrix B_fix_oim = e(b)
matrix V_fix_oim = e(V)
scalar ll_fix_oim = e(ll)
scalar meta_fix_oim = ("`e(vce)'" == "" & "`e(wtype)'" == "pweight")

mixed y x1 [pw=w_one]
matrix B_fix_rob = e(b)
matrix V_fix_rob = e(V)
scalar ll_fix_rob = e(ll)
scalar meta_fix_rob = ("`e(vce)'" == "robust" & "`e(vcetype)'" == "Robust")

* 7. Error contracts
capture mixed y x1 [pw=w1] || g2:, reml
scalar rc_reml_pw1 = _rc
capture mixed y x1 || g2:, pweight(w2) reml
scalar rc_reml_pw2 = _rc
capture mixed y x1 [pw=w1], reml
scalar rc_reml_fix = _rc
capture mixed y x1 || g2:, pwscale(size)
scalar rc_pws_nopw = _rc
capture mixed y x1 [pw=w1], pwscale(size)
scalar rc_pws_fix = _rc
capture mixed y x1 [pw=w1] || g3: || g2:, pwscale(size)
scalar rc_pws_3lvl = _rc
capture mixed y x1 [pw=w1] || g2:, pwscale(bogus)
scalar rc_pws_bad = _rc
capture mixed y x1 [pw=w1] || g2:, pwscale(siz)
scalar rc_pws_siz = _rc
capture mixed y x1 [pw=w1] || g2:, pwscale(ef)
scalar rc_pws_ef = _rc
capture mixed y x1 [fw=fw] || g2:, pweight(w2)
scalar rc_fw_pw2 = _rc
capture mixed y x1 [pw=w1] || g2:, vce(unadjusted)
scalar rc_vce_unadj = _rc
capture mixed y x1 || g2:, pweight(w2_bad)
scalar rc_pw2_nonconst = _rc
capture mixed y x1 [pw=w1_neg] || g2:
scalar rc_pw1_neg = _rc
capture mixed y x1 || g2:, pweight(w2_zero)
scalar rc_pw2_zero = _rc
capture mixed y x1 || g2:, pweight(w2_neg)
scalar rc_pw2_neg = _rc
capture mixed y x1 [pw=w1] || g2:, residuals(ar 1, t(t))
scalar rc_pw1_ar1 = _rc
capture mixed y x1 [pw=w1] || _all: x1
scalar rc_pw1_all = _rc
capture mixed y x1 || _all: x1, pweight(w_const)
scalar rc_pw2_all = _rc
capture mixed y x1 x2 [pw=w1] || g2: x1, nocons pweight(w2) || g2: x2, pweight(w2)
scalar rc_dup_lvl = _rc
capture mixed y x1 [pw=w1_zg] || g2:, pwscale(size)
scalar rc_zg_size = _rc
capture mixed y x1 [pw=w1_zg] || g2:, pwscale(effective)
scalar rc_zg_eff = _rc
capture mixed y x1 if x2 > 0 || g2: if x1 > 0
scalar rc_dup_if = _rc
capture mixed y x1 in 1/80 || g2: in 1/60
scalar rc_dup_in = _rc
capture mixed y x1 [pw=w1] || g2: [pw=w1]
scalar rc_dup_pw_clause = _rc
mixed y x1 || g3: if x2 > 0 || g2:
scalar N_3lvl_mid_if = e(N)
scalar ll_3lvl_mid_if = e(ll)
capture mixed y x1 [pw=w1] || g2:, pwscale(SIZE)
scalar rc_pws_upper = _rc
capture mixed y x1 [pw=w1] || g2:, pwscale(size) pwscale(gk)
scalar rc_pws_dup = _rc
capture mixed y x1 || g2:, pweight(w2) pweight(w2)
scalar rc_pw_dup_same = _rc
capture mixed y x1 [pw=w1] || g2:, emonly
scalar rc_emonly_pw = _rc
capture mixed y x1 [fw=fw] || g2:, emonly
scalar rc_emonly_fw = _rc
capture mixed y x1 || g2:, pweight()
scalar rc_empty_pw = _rc
capture mixed y x1 || g2:, pweight() pweight(w2)
scalar rc_empty_then_pw = _rc
gen byte yb = (y > 2.0)
capture melogit yb x1 || g2: if x2 > 0
scalar rc_melogit_post_if = _rc
"#;

    let case = DiffCase::new("wave2h_mixed_pweight_3lvl_ar1_and_edges_parity", script)
        .require_scalars(scalars(&[
            "ll_3lvl",
            "Ncl_3lvl",
            "meta_3lvl",
            "ll_3rs",
            "ll_3w2",
            "meta_3w2",
            "ll_ar1",
            "N_z1",
            "ll_z1",
            "N_zg",
            "ll_zg",
            "ll_zg_gk",
            "Ncl_zg_gk",
            "ll_3rep",
            "meta_3rep",
            "ll_4rep",
            "meta_4rep",
            "r3_1_1",
            "r3_2_1",
            "s3_1_1",
            "s3_2_1",
            "s3_2_6",
            "N_m1",
            "ll_m1",
            "N_m2",
            "ll_m2",
            "ll_expr",
            "ll_fv",
            "rk_fv",
            "ll_fix_oim",
            "meta_fix_oim",
            "ll_fix_rob",
            "meta_fix_rob",
            "rc_reml_pw1",
            "rc_reml_pw2",
            "rc_reml_fix",
            "rc_pws_nopw",
            "rc_pws_fix",
            "rc_pws_3lvl",
            "rc_pws_bad",
            "rc_pws_siz",
            "rc_pws_ef",
            "rc_fw_pw2",
            "rc_vce_unadj",
            "rc_pw2_nonconst",
            "rc_pw1_neg",
            "rc_pw2_zero",
            "rc_pw2_neg",
            "rc_pw1_ar1",
            "rc_pw1_all",
            "rc_pw2_all",
            "rc_dup_lvl",
            "rc_zg_size",
            "rc_zg_eff",
            "rc_dup_if",
            "rc_dup_in",
            "rc_dup_pw_clause",
            "N_3lvl_mid_if",
            "ll_3lvl_mid_if",
            "rc_pws_upper",
            "rc_pws_dup",
            "rc_pw_dup_same",
            "rc_emonly_pw",
            "rc_emonly_fw",
            "rc_empty_pw",
            "rc_empty_then_pw",
            "rc_melogit_post_if",
        ]))
        .require_matrices(matrices(&[
            "B_3lvl",
            "V_3lvl",
            "B_3rs",
            "B_3w2",
            "B_ar1",
            "B_fv",
            "B_fix_oim",
            "V_fix_oim",
            "B_fix_rob",
            "V_fix_rob",
            "V_zg_gk",
            "B_3rep",
            "V_3rep",
            "B_4rep",
        ]))
        .tolerances(1e-4, 1e-4);
    run(&case);
}

#[test]
fn wave2h_sureg_syntax_and_replay_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set obs 80
gen int t = _n
tsset t
gen double x1 = sin(_n * 0.43) + 0.5 * cos(_n * 0.19)
gen double x2 = cos(_n * 0.61) - 0.4 * sin(_n * 0.23)
gen double x3 = sin(_n * 0.89) + 0.3 * cos(_n * 0.37)
gen int g = mod(_n, 3)
gen double u1 = 0.7 * sin(_n * 1.41) + 0.5 * cos(_n * 2.23)
gen double u2 = 0.6 * u1 + 0.8 * cos(_n * 1.79)
gen double y1 = 1.0 + 2.0 * x1 - 0.5 * x2 + u1
gen double y2 = -0.5 + 0.7 * x1 + 1.3 * x3 + u2
gen double y3 = 0.2 - 0.4 * x2 + 0.9 * x3 + 0.5 * u1 + 0.6 * sin(_n * 2.57)
gen byte sub = (_n <= 60)
gen double aw = 1.0 + 2.0 * abs(sin(_n * 0.31))
gen int fw = 1 + mod(_n, 3)

* 1. Unparenthesized multi-depvar shorthand vs parenthesized forms
sureg y1 y2 = x1 x2
matrix B_bare2 = e(b)
matrix V_bare2 = e(V)
matrix S_bare2 = e(Sigma)
scalar ll_bare2 = e(ll)
scalar r2_1_bare2 = e(r2_1)
scalar r2_2_bare2 = e(r2_2)
scalar chi2_1_bare2 = e(chi2_1)
scalar chi2_2_bare2 = e(chi2_2)
scalar meta_bare2 = ("`e(eqnames)'" == "y1 y2" & "`e(depvar)'" == "y1 y2" & e(N) == 80 & e(k_eq) == 2 & e(k_eform) == 2 & e(k_autoCns) == 0 & "`e(marginsdefault)'" == "predict(xb equation(y1)) predict(xb equation(y2))")

sureg (y1 y2 = x1 x2)
matrix B_p2 = e(b)
scalar eq_bare_vs_paren = (mreldif(B_bare2, B_p2) < 1e-12)

* 2. Unparenthesized single equation forms: no '=', with '=', no spaces around '=', eqname:, intercept-only
sureg y1 x1 x2
matrix B_b1 = e(b)
scalar ll_b1 = e(ll)

sureg y1=x1 x2
matrix B_b1_eq = e(b)
scalar eq_b1 = (mreldif(B_b1, B_b1_eq) < 1e-12)

sureg eq1: y1 = x1 x2
scalar meta_colon = ("`e(eqnames)'" == "eq1" & "`e(depvar)'" == "y1")

sureg y1
matrix B_intonly = e(b)
scalar ll_intonly = e(ll)

* 3. Bare varlist range & wildcard multi-depvar
sureg y1-y3 = x1 x2
matrix B_range = e(b)
matrix S_range = e(Sigma)
scalar ll_range = e(ll)
scalar meta_range = ("`e(eqnames)'" == "y1 y2 y3" & e(k_eq) == 3)

sureg y* = x1 x2
matrix B_wild = e(b)
scalar eq_range_wild = (mreldif(B_range, B_wild) < 1e-12)

sureg y1-y3 x1 x2
matrix B_range_noeq = e(b)
scalar eq_range_noeq = (mreldif(B_range, B_range_noeq) < 1e-12 & "`e(eqnames)'" == "y1 y2 y3")

* 4. Bare equations with parenthesized if, in, [aw], [fw], factor parens, and TS lags
sureg y1 y2 = x1 x2 if (sub == 1) [aw=aw], corr
matrix B_aw_if = e(b)
matrix V_aw_if = e(V)
scalar N_aw_if = e(N)
scalar ll_aw_if = e(ll)
scalar bp_aw_if = e(chi2_bp)

sureg y1 y2 = x1 x2 [aw=aw] if (sub == 1)
matrix B_aw_if2 = e(b)
scalar eq_aw_order = (mreldif(B_aw_if, B_aw_if2) < 1e-12)

sureg y1 y2 = x1 x2 [fw=fw] in 1/60
matrix B_fw = e(b)
scalar N_fw = e(N)
scalar ll_fw = e(ll)

sureg y1 y2 = c.(x1 x2)#i.g
matrix B_fv = e(b)
scalar ll_fv = e(ll)

sureg y1 y2 = L(1/2).x1 x2
matrix B_ts = e(b)
scalar N_ts = e(N)
scalar ll_ts = e(ll)

sureg D.y1 D.y2 = D.x1 D.x2
matrix B_ts_dep = e(b)
scalar ll_ts_dep = e(ll)
scalar meta_ts_dep = ("`e(eqnames)'" == "D_y1 D_y2" & "`e(depvar)'" == "D.y1 D.y2")

* 5. Mixed bare + parenthesized equations (leading bare, trailing bare, colon, noconstant)
sureg y1 x1 (y2 x2)
matrix B_mix1 = e(b)
matrix V_mix1 = e(V)
scalar ll_mix1 = e(ll)

sureg y1 y2 = x1 (y3 = x2)
matrix B_mix2 = e(b)
scalar ll_mix2 = e(ll)
scalar meta_mix2 = ("`e(eqnames)'" == "y1 y2 y3" & e(k_eq) == 3)

sureg e1: y1 = x1 (e2: y2 = x2)
scalar meta_mix_col = ("`e(eqnames)'" == "e1 e2")

sureg y1 c.(x1 x2)#i.g (y2 x2)
matrix B_mix_fv = e(b)
scalar ll_mix_fv = e(ll)

sureg (y1 x1) y2 x2 if (sub == 1)
matrix B_p_bare = e(b)
scalar N_p_bare = e(N)

sureg (y1 x1, noconstant) (y2 x2, nocons)
matrix B_nocons = e(b)
scalar ll_nocons = e(ll)

* 6. Duplicate implicit eqname disambiguation (`y1 2y1 3y1`)
sureg (y1 x1) (y1 x2) (y1 x3)
matrix B_dup3 = e(b)
scalar meta_dup3 = ("`e(eqnames)'" == "y1 2y1 3y1" & "`e(depvar)'" == "y1 y1 y1")

sureg (y1 x1) (2y1: y2 x2) (y1 x2)
scalar meta_dup_coll = ("`e(eqnames)'" == "y1 2y1 3y1")

sureg (y1 x1) (y2 x2) y1 x2
scalar meta_dup_tail = ("`e(eqnames)'" == "y1 y2 3y1")

* 7. Replay: bare `sureg`, `sureg, level(90)`, `sureg, corr` computing BP, single-eq corr, empty constraints()
sureg (y1 x1 x2) (y2 x1 x3)
matrix B_orig = e(b)
scalar bp_before_replay = missing(e(chi2_bp))
sureg
matrix B_rep = e(b)
scalar eq_rep = (mreldif(B_orig, B_rep) < 1e-12)
sureg, level(90) noheader notable
sureg, corr
scalar bp_after_replay = e(chi2_bp)
scalar df_after_replay = e(df_bp)

sureg y1 x1 x2, corr
scalar bp_1eq = e(chi2_bp)
scalar df_1eq = e(df_bp)

sureg (y1 x1) (y2 x2), constraints()
scalar ll_empty_cns = e(ll)

* 8. reg3 bare equations
reg3 y1 y2 = x1 x2 if sub [aw=aw], sure
matrix B_r3_sure = e(b)
scalar ll_r3_sure = e(ll)

reg3 y1 = y2 x1 (y2 = x1 x2), 2sls
matrix B_r3_2sls = e(b)
matrix V_r3_2sls = e(V)

* 8b. R3 P1 coverage: reg3 vs sureg attached-if handling WITH an `if*` variable (`ifrs`) in data
gen double ifrs = sin(_n * 0.77) + 0.3 * cos(_n * 0.51)

reg3 (y1 x1) (y2 x2) if(sub)
matrix B_r3_ifp = e(b)
scalar N_r3_ifp = e(N)
scalar meta_r3_ifp = ("`e(eqnames)'" == "y1 y2")

reg3 (y1 x1) (y2 x2)if(sub)
scalar N_r3_rp_ifp = e(N)

reg3 (y1 x1) (y2 x2) if!sub
scalar N_r3_ifnot = e(N)

reg3 (y1 x1) (y2 x2) if-x1 > 0
scalar N_r3_ifneg = e(N)

reg3 (y1 x1) (y2 x2) if"a"=="a"
scalar N_r3_ifstr = e(N)

reg3 (y1 x1) (y2 x2) if(g==1)|(g==2)
scalar N_r3_ifor = e(N)

sureg (y1 x1) (y2 x2) [aw=aw]if(sub)
scalar N_su_wt_ifp = e(N)

sureg (y1 x1) (y2 x2) ifrs
scalar N_su_ifrs = e(N)
scalar meta_su_ifrs = ("`e(eqnames)'" == "y1 y2 ifrs")

capture sureg (y1 x1) (y2 x2) if(sub)
scalar rc_su_ifp_with_ifrs = _rc
capture sureg (y1 x1) (y2 x2) if!sub
scalar rc_su_ifnot = _rc
capture sureg (y1 x1) (y2 x2) if-x1 > 0
scalar rc_su_ifneg = _rc
capture reg3 (y1 x1) (y2 x2) if+x1 > 0
scalar rc_r3_ifplus = _rc
drop ifrs

* 9. Error contracts
sureg (y1 x1) (y2 x2)
capture sureg, isure
scalar rc_rep_isure = _rc
capture sureg, small
scalar rc_rep_small = _rc
capture sureg, dfk
scalar rc_rep_dfk = _rc
capture sureg, nolog
scalar rc_rep_nolog = _rc
capture sureg, constraints()
scalar rc_rep_cns = _rc
capture sureg y1 y2 = x1 x2 if(sub)
scalar rc_if_nospace = _rc

regress y1 x1
capture sureg
scalar rc_rep_after_reg = _rc

capture sureg (e1: y1 x1) (e1: y2 x2)
scalar rc_dup_explicit = _rc
capture sureg eq1: y1 y2 = x1 x2
scalar rc_colon_2dep = _rc
capture sureg if sub
scalar rc_if_only = _rc
capture sureg [aw=aw]
scalar rc_w_only = _rc
capture sureg if sub (y1 x1) (y2 x2)
scalar rc_if_before = _rc
capture sureg [aw=aw] (y1 x1) (y2 x2)
scalar rc_w_before = _rc
capture sureg (y1 x1) [aw=aw] (y2 x2)
scalar rc_w_between = _rc
capture sureg (y1 x1) if sub (y2 x2)
scalar rc_if_between = _rc
capture sureg () (y1 x1)
scalar rc_empty_paren = _rc
capture sureg notavar x1
scalar rc_notavar = _rc
capture sureg (y1 x1) (y1 x1)
scalar rc_singular_sig = _rc
capture sureg y1 y2 = x1 x2, noconstant
scalar rc_bare_nocons = _rc
capture sureg (y1 x1
scalar rc_unmatched_paren = _rc
"#;

    let case = DiffCase::new("wave2h_sureg_syntax_and_replay_parity", script)
        .require_scalars(scalars(&[
            "ll_bare2",
            "r2_1_bare2",
            "r2_2_bare2",
            "chi2_1_bare2",
            "chi2_2_bare2",
            "meta_bare2",
            "eq_bare_vs_paren",
            "ll_b1",
            "eq_b1",
            "meta_colon",
            "ll_intonly",
            "ll_range",
            "meta_range",
            "eq_range_wild",
            "eq_range_noeq",
            "N_aw_if",
            "ll_aw_if",
            "bp_aw_if",
            "eq_aw_order",
            "N_fw",
            "ll_fw",
            "ll_fv",
            "N_ts",
            "ll_ts",
            "ll_ts_dep",
            "meta_ts_dep",
            "ll_mix1",
            "ll_mix2",
            "meta_mix2",
            "meta_mix_col",
            "ll_mix_fv",
            "N_p_bare",
            "ll_nocons",
            "meta_dup3",
            "meta_dup_coll",
            "meta_dup_tail",
            "bp_before_replay",
            "eq_rep",
            "bp_after_replay",
            "df_after_replay",
            "bp_1eq",
            "df_1eq",
            "ll_empty_cns",
            "ll_r3_sure",
            "N_r3_ifp",
            "meta_r3_ifp",
            "N_r3_rp_ifp",
            "N_r3_ifnot",
            "N_r3_ifneg",
            "N_r3_ifstr",
            "N_r3_ifor",
            "N_su_wt_ifp",
            "N_su_ifrs",
            "meta_su_ifrs",
            "rc_su_ifp_with_ifrs",
            "rc_su_ifnot",
            "rc_su_ifneg",
            "rc_r3_ifplus",
            "rc_rep_isure",
            "rc_rep_small",
            "rc_rep_dfk",
            "rc_rep_nolog",
            "rc_rep_cns",
            "rc_if_nospace",
            "rc_rep_after_reg",
            "rc_dup_explicit",
            "rc_colon_2dep",
            "rc_if_only",
            "rc_w_only",
            "rc_if_before",
            "rc_w_before",
            "rc_w_between",
            "rc_if_between",
            "rc_empty_paren",
            "rc_notavar",
            "rc_singular_sig",
            "rc_bare_nocons",
            "rc_unmatched_paren",
        ]))
        .require_matrices(matrices(&[
            "B_bare2",
            "V_bare2",
            "S_bare2",
            "B_b1",
            "B_intonly",
            "B_range",
            "S_range",
            "B_aw_if",
            "V_aw_if",
            "B_fw",
            "B_fv",
            "B_ts",
            "B_ts_dep",
            "B_mix1",
            "V_mix1",
            "B_mix2",
            "B_mix_fv",
            "B_p_bare",
            "B_nocons",
            "B_dup3",
            "B_r3_sure",
            "B_r3_2sls",
            "V_r3_2sls",
            "B_r3_ifp",
        ]))
        .tolerances(1e-7, 1e-7);
    run(&case);
}

#[test]
fn wave2h_mixed_pweight_fail_closed_guards() {
    let mut session = rustata_kernel::StataSession::new(std::env::temp_dir());
    let setup = r#"
clear all
set obs 60
gen int g2 = ceil(_n / 6)
gen int grp3 = mod(_n, 3)
gen double w1 = 0.7 + abs(sin(_n * 0.73))
gen double w2 = 1.0 + 0.3 * g2
gen double x1 = sin(_n * 0.41)
gen double y = 1.5 + 1.2 * x1 + 0.5 * grp3 + cos(g2) + 0.5 * sin(_n * 1.37)
mixed y x1 i.grp3 [pw=w1] || g2:, pweight(w2)
"#;
    session
        .run_script(setup)
        .expect("weighted mixed setup should succeed");

    // `predict, reses` under robust/cluster VCE must fail closed (never return silent zeros),
    // while `predict, reffects` succeeds.
    let err_reses = session
        .run_script("predict double se_rob, reses")
        .expect_err("predict, reses must fail closed after robust pweighted mixed");
    assert_ne!(err_reses.rc(), 0);
    let err_both = session
        .run_script("predict double re_both, reffects reses(se_both)")
        .expect_err("predict, reffects reses() must fail closed after robust pweighted mixed");
    assert_ne!(err_both.rc(), 0);
    session
        .run_script("predict double re_only, reffects")
        .expect("predict, reffects must still succeed after robust pweighted mixed");

    // `margins` after level-pweighted `mixed` must fail closed with r(199) rather than
    // silently ignoring level weights (while `predict, xb` still succeeds).
    let err_margins = session
        .run_script("margins grp3")
        .expect_err("margins must fail closed after level-pweighted mixed");
    assert_eq!(err_margins.rc(), 199);
    session
        .run_script("predict double xb_ok, xb")
        .expect("predict, xb must still succeed after level-pweighted mixed");
}
