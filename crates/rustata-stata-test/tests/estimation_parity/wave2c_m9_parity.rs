//! Clean-room synthetic differential parity tests:
//! - Satorra-Bentler scaled VCE & goodness-of-fit (`sem ..., vce(sbentler)`):
//!   `e(V)`, `e(sbc_ms)`, `e(chi2sb_ms)`, `e(psb_ms)`, `e(sbc_bs)`, `e(chi2sb_bs)`, `e(psb_bs)`,
//!   `e(vcetype)` (`Satorra–Bentler`), `e(sbentler)`, `nomeans`, `noconstant`/`nocon`, `[fw]`,
//!   `standardized` & replay, just-identified models, simultaneous cycles, location-shifted data,
//!   and fixed/equality/covariance/mean constraints.
//! - Joint observed-exogenous modeling (`noxconditional`, non-error `var(...)`, `cov(...)`,
//!   `mean(...)`/`means(...)`, `covstructure(_OEx|_Ex, diagonal|unstructured)`):
//!   OIM/robust/cluster/weights, `nocapslatent` uppercase exogenous variables, cross-block
//!   `@label` constraints, option-order precedence, standardized `e(b_std)`/`e(V_std)`/`r(table)`,
//!   conditional-Gaussian `predict` using model-implied `(mu_x, Phi)`, and `test`/`lincom`.
//! - Exact Stata error-code parity (`r(198)`, `r(498)`, `r(1400)`, `r(430)`, `r(111)`) and
//!   fail-closed `r(199)` boundaries.

use std::sync::{Mutex, MutexGuard};

use rustata_kernel::session::{MatrixCell, StataScalar, StataSession};
use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env, scalar_key};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m9 parity failed for {}: {e:?}", case.case_id));
}

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

#[test]
fn wave2c_m9_sem_sbentler_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 9901
set obs 300
gen int fw = 1 + mod(_n, 3)
gen double x1 = 1 + rnormal() + 0.4*(rnormal()^2 - 1)
gen double x2 = -0.5 + 0.4*x1 + rnormal() + 0.3*(rnormal()^2 - 1)
gen double x3 = rnormal() + 0.5*(rnormal()^2 - 1)
gen double m = 0.5 + 0.6*x1 - 0.3*x2 + rnormal() + 0.5*(rnormal()^2 - 1)
gen double q = 0.2 + 0.5*m + 0.3*x3 + rnormal() + 0.4*(rnormal()^2 - 1)
gen double y = 1.0 + 0.7*m + 0.4*q + 0.4*x1 + rnormal() + 0.6*(rnormal()^2 - 1)
gen double yr = 1990 + mod(_n, 20)
gen double wage = 20 + 0.3*(yr - 2000) + 2*m + rnormal() + 0.5*(rnormal()^2 - 1)

* 1. Overidentified mediated DAG with vce(sbentler)
sem (m <- x1 x2) (q <- m x3) (y <- m q x1), vce(sbentler)
scalar s1_N = e(N)
scalar s1_ll = e(ll)
scalar s1_dfm = e(df_m)
scalar s1_rank = e(rank)
scalar s1_sb = e(sbentler)
scalar s1_dfms = e(df_ms)
scalar s1_c2ms = e(chi2_ms)
scalar s1_pms = e(p_ms)
scalar s1_sbcms = e(sbc_ms)
scalar s1_c2sbms = e(chi2sb_ms)
scalar s1_psbms = e(psb_ms)
scalar s1_dfbs = e(df_bs)
scalar s1_c2bs = e(chi2_bs)
scalar s1_pbs = e(p_bs)
scalar s1_sbcbs = e(sbc_bs)
scalar s1_c2sbbs = e(chi2sb_bs)
scalar s1_psbbs = e(psb_bs)
scalar s1_no_xcond = (`"`e(xconditional)'"' == "")
scalar s1_vce_ok = (`"`e(vce)'"' == "sbentler")
scalar s1_vcet_ok = (`"`e(vcetype)'"' == "Satorra–Bentler")
capture confirm matrix e(V_modelbased)
scalar s1_no_vm = (_rc != 0)
matrix B1 = e(b)
matrix V1 = e(V)
matrix BS1 = e(b_std)
matrix VS1 = e(V_std)
scalar s1_k = colsof(B1)
scalar s1_b1 = B1[1,1]
scalar s1_v11 = V1[1,1]
scalar s1_v12 = V1[1,2]
scalar s1_v111 = V1[1,11]
scalar s1_v14 = V1[14,14]
scalar s1_v17 = V1[17,17]
scalar s1_v20 = V1[20,20]
scalar s1_bs_ym = BS1[1, colnumb(BS1, "y:m")]
scalar s1_vs_ym = VS1[rownumb(VS1, "y:m"), colnumb(VS1, "y:m")]
scalar s1_vs_ym_qm = VS1[rownumb(VS1, "y:m"), colnumb(VS1, "q:m")]
* Replay standardized with level(90)
sem, standardized level(90)
matrix T1s = r(table)
scalar s1_t_b1 = T1s[1,1]
scalar s1_t_se1 = T1s[2,1]
scalar s1_t_ll1 = T1s[5,1]
scalar s1_t_z_vx1 = missing(T1s[3,17])

* 2. nomeans + vce(sbentler)
sem (m <- x1 x2) (q <- m x3) (y <- m q x1), nomeans vce(sbentler)
scalar s2_dfm = e(df_m)
scalar s2_sbcms = e(sbc_ms)
scalar s2_c2sbms = e(chi2sb_ms)
scalar s2_sbcbs = e(sbc_bs)
scalar s2_v11 = el(e(V), 1, 1)

* 3. nocon (5-char abbrev) + vce(sbentler)
sem (m <- x1 x2) (q <- m x3) (y <- m q x1), nocon vce(sbentler)
scalar s3_ll = e(ll)
scalar s3_dfm = e(df_m)
scalar s3_dfms = e(df_ms)
scalar s3_sbcms = e(sbc_ms)
scalar s3_c2sbms = e(chi2sb_ms)
scalar s3_v11 = el(e(V), 1, 1)

* 4. Frequency weights [fw=fw] + vce(sbentler)
sem (m <- x1 x2) (q <- m x3) (y <- m q x1) [fw=fw], vce(sbentler)
scalar s4_N = e(N)
scalar s4_ll = e(ll)
scalar s4_sbcms = e(sbc_ms)
scalar s4_c2sbms = e(chi2sb_ms)
scalar s4_sbcbs = e(sbc_bs)
scalar s4_v11 = el(e(V), 1, 1)

* 5. Just-identified single equation (df_ms == 0) + vce(sbentler)
sem (y <- x1 x2), vce(sbentler)
scalar s5_dfms = e(df_ms)
scalar s5_sbcms = e(sbc_ms)
scalar s5_c2sbms = e(chi2sb_ms)
scalar s5_psbms_miss = missing(e(psb_ms))
scalar s5_sbcbs = e(sbc_bs)
scalar s5_c2sbbs = e(chi2sb_bs)
scalar s5_v11 = el(e(V), 1, 1)

* 6. Simultaneous cycle with exogenous instruments + vce(sbentler)
sem (m <- q x1) (q <- m x2) (y <- m q), vce(sbentler)
scalar s6_ll = e(ll)
scalar s6_dfms = e(df_ms)
scalar s6_sbcms = e(sbc_ms)
scalar s6_c2sbms = e(chi2sb_ms)
scalar s6_bmq = _b[m:q]
scalar s6_smq = _se[m:q]

* 7. Location-shifted yr/wage + vce(sbentler)
sem (m <- x1 yr) (wage <- m yr x2), vce(sbentler)
scalar s7_ll = e(ll)
scalar s7_sbcms = e(sbc_ms)
scalar s7_c2sbms = e(chi2sb_ms)
scalar s7_sbcbs = e(sbc_bs)
scalar s7_bwyr = _b[wage:yr]
scalar s7_swyr = _se[wage:yr]
scalar s7_bwc = _b[wage:_cons]
scalar s7_swc = _se[wage:_cons]

* 8. Constrained/cross-tied errors & exog + vce(sbentler)
sem (m <- x1@0.5 x2) (q <- m x3) (y <- m q x1), cov(e.m*e.y) vce(sbentler)
scalar s8_ll = e(ll)
scalar s8_sbcms = e(sbc_ms)
scalar s8_c2sbms = e(chi2sb_ms)
scalar s8_sym = _se[y:m]

sem (m <- x1 x2) (q <- m x3) (y <- m q x1), var(e.m@a x1@a) cov(e.m*e.y@b x1*x2@b) vce(sbentler)
scalar s9_ll = e(ll)
scalar s9_dfm = e(df_m)
scalar s9_sbcms = e(sbc_ms)
scalar s9_c2sbms = e(chi2sb_ms)
scalar s9_vx1 = _b[/var(x1)]
scalar s9_svx1 = _se[/var(x1)]

sem (m <- x1 x2 _cons@a) (y <- m x1), mean(x1@a) vce(sbentler)
scalar s10_ll = e(ll)
scalar s10_sbcms = e(sbc_ms)
scalar s10_c2sbms = e(chi2sb_ms)
scalar s10_mx1 = _b[/mean(x1)]
scalar s10_smx1 = _se[/mean(x1)]

sem (m <- x1 x2) (y <- m x1), noconstant mean(x1@0) vce(sbentler)
scalar s11_ll = e(ll)
scalar s11_sbcms = e(sbc_ms)
scalar s11_c2sbms = e(chi2sb_ms)
scalar s11_smx2 = _se[/mean(x2)]

sem (m <- x1 x2) (y <- m x1), mean(x1@a) var(x1@a) vce(sbentler)
scalar s12_ll = e(ll)
scalar s12_sbcms = e(sbc_ms)
scalar s12_vx1 = _b[/var(x1)]
scalar s12_svx1 = _se[/var(x1)]
"#;

    let case = DiffCase::new("wave2c_m9_sem_sbentler_parity", script)
        .require_scalars(scalars(&[
            "s1_N",
            "s1_ll",
            "s1_dfm",
            "s1_rank",
            "s1_sb",
            "s1_dfms",
            "s1_c2ms",
            "s1_pms",
            "s1_sbcms",
            "s1_c2sbms",
            "s1_psbms",
            "s1_dfbs",
            "s1_c2bs",
            "s1_pbs",
            "s1_sbcbs",
            "s1_c2sbbs",
            "s1_psbbs",
            "s1_no_xcond",
            "s1_vce_ok",
            "s1_vcet_ok",
            "s1_no_vm",
            "s1_k",
            "s1_b1",
            "s1_v11",
            "s1_v12",
            "s1_v111",
            "s1_v14",
            "s1_v17",
            "s1_v20",
            "s1_bs_ym",
            "s1_vs_ym",
            "s1_vs_ym_qm",
            "s1_t_b1",
            "s1_t_se1",
            "s1_t_ll1",
            "s1_t_z_vx1",
            "s2_dfm",
            "s2_sbcms",
            "s2_c2sbms",
            "s2_sbcbs",
            "s2_v11",
            "s3_ll",
            "s3_dfm",
            "s3_dfms",
            "s3_sbcms",
            "s3_c2sbms",
            "s3_v11",
            "s4_N",
            "s4_ll",
            "s4_sbcms",
            "s4_c2sbms",
            "s4_sbcbs",
            "s4_v11",
            "s5_dfms",
            "s5_sbcms",
            "s5_c2sbms",
            "s5_psbms_miss",
            "s5_sbcbs",
            "s5_c2sbbs",
            "s5_v11",
            "s6_ll",
            "s6_dfms",
            "s6_sbcms",
            "s6_c2sbms",
            "s6_bmq",
            "s6_smq",
            "s7_ll",
            "s7_sbcms",
            "s7_c2sbms",
            "s7_sbcbs",
            "s7_bwyr",
            "s7_swyr",
            "s7_bwc",
            "s7_swc",
            "s8_ll",
            "s8_sbcms",
            "s8_c2sbms",
            "s8_sym",
            "s9_ll",
            "s9_dfm",
            "s9_sbcms",
            "s9_c2sbms",
            "s9_vx1",
            "s9_svx1",
            "s10_ll",
            "s10_sbcms",
            "s10_c2sbms",
            "s10_mx1",
            "s10_smx1",
            "s11_ll",
            "s11_sbcms",
            "s11_c2sbms",
            "s11_smx2",
            "s12_ll",
            "s12_sbcms",
            "s12_vx1",
            "s12_svx1",
        ]))
        .tolerances(1e-5, 1e-5);
    run(&case);
}

#[test]
fn wave2c_m9_sem_noxcond_exog_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 9902
set obs 300
gen byte cl = 1 + mod(_n, 30)
gen int fw = 1 + mod(_n, 3)
gen double pw = 0.5 + mod(_n, 5) * 0.3
gen double x1 = 1 + rnormal() + 0.4*(rnormal()^2 - 1)
gen double x2 = -0.5 + 0.4*x1 + rnormal() + 0.3*(rnormal()^2 - 1)
gen double x3 = rnormal() + 0.5*(rnormal()^2 - 1)
gen double m = 0.5 + 0.6*x1 - 0.3*x2 + rnormal() + 0.5*(rnormal()^2 - 1)
gen double y = 1.0 + 0.7*m + 0.4*x1 + rnormal() + 0.6*(rnormal()^2 - 1)
gen double Xup = x1

* 1. Explicit noxconditional (OIM, robust, cluster, pweight, fweight, iweight)
sem (m <- x1 x2) (y <- m x1), noxconditional
scalar n1_ll = e(ll)
scalar n1_dfm = e(df_m)
scalar n1_dfms = e(df_ms)
scalar n1_c2ms = e(chi2_ms)
scalar n1_no_xcond = (`"`e(xconditional)'"' == "")
scalar n1_mx1 = _b[/mean(x1)]
scalar n1_smx1 = _se[/mean(x1)]
scalar n1_vx1 = _b[/var(x1)]
scalar n1_svx1 = _se[/var(x1)]
scalar n1_cx12 = _b[/cov(x1,x2)]
scalar n1_scx12 = _se[/cov(x1,x2)]
matrix BS1 = e(b_std)
matrix VS1 = e(V_std)
scalar n1_bs_mx1 = BS1[1, 7]
scalar n1_bs_vx1 = BS1[1, 11]
scalar n1_bs_c12 = BS1[1, 13]
scalar n1_vs_m1 = VS1[1, 1]
scalar n1_vs_c12 = VS1[13, 13]

sem (m <- x1 x2) (y <- m x1), noxconditional vce(robust)
capture confirm matrix e(V_modelbased)
scalar n2_has_vm = (_rc == 0)
scalar n2_smx1 = _se[/mean(x1)]
scalar n2_svx1 = _se[/var(x1)]
scalar n2_scx12 = _se[/cov(x1,x2)]

sem (m <- x1 x2) (y <- m x1), var(x1@1) vce(cluster cl)
scalar n3_ll = e(ll)
scalar n3_dfm = e(df_m)
scalar n3_ncl = e(N_clust)
scalar n3_smx1 = _se[/mean(x1)]
scalar n3_svx2 = _se[/var(x2)]
scalar n3_scx12 = _se[/cov(x1,x2)]

sem (m <- x1 x2) (y <- m x1) [pw=pw], var(x1@1)
scalar n4_ll = e(ll)
scalar n4_svx2 = _se[/var(x2)]

sem (m <- x1 x2) (y <- m x1) [fw=fw], var(x1@a x2@a)
scalar n5_N = e(N)
scalar n5_ll = e(ll)
scalar n5_vx1 = _b[/var(x1)]
scalar n5_svx1 = _se[/var(x1)]

sem (m <- x1 x2) (y <- m x1) [iw=pw], cov(x1*x2@0)
scalar n6_ll = e(ll)
scalar n6_dfm = e(df_m)
scalar n6_svx1 = _se[/var(x1)]

* 2. Non-error var(), cov(), mean(), means(), covstructure(_OEx|_Ex, ...), c.var, nocapslatent
sem (m <- Xup x2) (y <- m Xup), nocapslatent var(Xup@1)
scalar n7_ll = e(ll)
scalar n7_dfm = e(df_m)
scalar n7_vx2 = _b[/var(x2)]

sem (m <- x1 x2) (y <- m x1), var(c.x1)
scalar n8_no_xcond = (`"`e(xconditional)'"' == "")
scalar n8_dfm = e(df_m)

sem (m <- x1 x2) (y <- m x1), cov(x1*x2@0.2) standardized
matrix T9 = r(table)
scalar n9_ll = e(ll)
scalar n9_c_b = T9[1, 13]
scalar n9_c_se = T9[2, 13]
scalar n9_c_z = T9[3, 13]
scalar n9_c_ll = T9[5, 13]

sem (m <- x1 x2) (y <- m x1), means(x1@a x2@a)
scalar n10_ll = e(ll)
scalar n10_mx = _b[/mean(x1)]
scalar n10_smx = _se[/mean(x1)]
scalar n10_vx1 = _b[/var(x1)]
scalar n10_c12 = _b[/cov(x1,x2)]

sem (m <- x1 x2) (y <- m x1), nomeans var(x1@1)
scalar n11_ll = e(ll)
scalar n11_dfm = e(df_m)
scalar n11_dfms = e(df_ms)
scalar n11_vx2 = _b[/var(x2)]

* 3. Option-order & xconditional trigger precedence
sem (m <- x1 x2) (y <- m x1), var(x1@1) cov(x1*x1@2)
scalar n12_vx1 = _b[/var(x1)]
sem (m <- x1 x2) (y <- m x1), cov(x1*x1@2) var(x1@1)
scalar n13_vx1 = _b[/var(x1)]
sem (m <- x1 x2) (y <- m x1), var(x1@1) covstructure(_OEx, unstructured)
scalar n14_is_xcond = (`"`e(xconditional)'"' == "xconditional")
scalar n14_dfm = e(df_m)
sem (m <- x1 x2) (y <- m x1), mean(x1@0) covstructure(_OEx, unstructured)
scalar n15_no_xcond = (`"`e(xconditional)'"' == "")
scalar n15_dfm = e(df_m)
sem (m <- x1 x2 x3) (y <- m x1), covstructure(_Ex, diagonal) cov(x1*x2)
scalar n16_ll = e(ll)
scalar n16_dfm = e(df_m)
sem (m <- x1 x2) (y <- m x1), var(e.m@1) covstructure(e._OEn, diagonal)
scalar n17_vem = _b[/var(e.m)]
sem (m <- x1 x2) (y <- m x1), nomeans mean(x1@0)
scalar n18_is_xcond = (`"`e(xconditional)'"' == "xconditional")
scalar n18_dfm = e(df_m)
sem (m <- x1 x2) (y <- m x1), xconditional var(x1@1)
scalar n19_no_xcond = (`"`e(xconditional)'"' == "")
scalar n19_dfm = e(df_m)

* 4. Postestimation test/lincom on exogenous parameters & model-implied predict with missing
sem (m <- x1 x2) (y <- m x1), var(x1@1) mean(x1@0) cov(x1*x2@0)
test _b[/mean(x2)] = 0
scalar n20_test_c2 = r(chi2)
lincom _b[/var(x2)] - _b[/var(e.m)]
scalar n20_lin_est = r(estimate)
scalar n20_lin_se = r(se)

replace x1 = . in 1
replace x2 = . in 2
replace m = . in 3
replace x1 = .a in 4
predict double pm py, xb
scalar p_r1_m = pm[1]
scalar p_r1_y = py[1]
scalar p_r2_m = pm[2]
scalar p_r2_y = py[2]
scalar p_r3_m = pm[3]
scalar p_r3_y = py[3]
scalar p_r4_ext_miss = missing(pm[4]) & missing(py[4])
scalar p_r5_m = pm[5]
scalar p_r5_y = py[5]
"#;

    let case = DiffCase::new("wave2c_m9_sem_noxcond_exog_parity", script)
        .require_scalars(scalars(&[
            "n1_ll",
            "n1_dfm",
            "n1_dfms",
            "n1_c2ms",
            "n1_no_xcond",
            "n1_mx1",
            "n1_smx1",
            "n1_vx1",
            "n1_svx1",
            "n1_cx12",
            "n1_scx12",
            "n1_bs_mx1",
            "n1_bs_vx1",
            "n1_bs_c12",
            "n1_vs_m1",
            "n1_vs_c12",
            "n2_has_vm",
            "n2_smx1",
            "n2_svx1",
            "n2_scx12",
            "n3_ll",
            "n3_dfm",
            "n3_ncl",
            "n3_smx1",
            "n3_svx2",
            "n3_scx12",
            "n4_ll",
            "n4_svx2",
            "n5_N",
            "n5_ll",
            "n5_vx1",
            "n5_svx1",
            "n6_ll",
            "n6_dfm",
            "n6_svx1",
            "n7_ll",
            "n7_dfm",
            "n7_vx2",
            "n8_no_xcond",
            "n8_dfm",
            "n9_ll",
            "n9_c_b",
            "n9_c_se",
            "n9_c_z",
            "n9_c_ll",
            "n10_ll",
            "n10_mx",
            "n10_smx",
            "n10_vx1",
            "n10_c12",
            "n11_ll",
            "n11_dfm",
            "n11_dfms",
            "n11_vx2",
            "n12_vx1",
            "n13_vx1",
            "n14_is_xcond",
            "n14_dfm",
            "n15_no_xcond",
            "n15_dfm",
            "n16_ll",
            "n16_dfm",
            "n17_vem",
            "n18_is_xcond",
            "n18_dfm",
            "n19_no_xcond",
            "n19_dfm",
            "n20_test_c2",
            "n20_lin_est",
            "n20_lin_se",
            "p_r1_m",
            "p_r1_y",
            "p_r2_m",
            "p_r2_y",
            "p_r3_m",
            "p_r3_y",
            "p_r4_ext_miss",
            "p_r5_m",
            "p_r5_y",
        ]))
        .tolerances(1e-5, 1e-5);
    run(&case);
}

#[test]
fn wave2c_m9_sem_r2_small_scale_and_feas_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 12345
set obs 500
gen double x1 = rnormal()
gen double e0 = rnormal()
gen double x2 = 0.7*x1 + sqrt(1 - 0.49)*e0
gen double x3 = 0.7*x1 + sqrt(1 - 0.49)*rnormal()
gen double m  = 0.2 + 0.4*x1 + 0.3*x2 + rnormal()
gen double y  = 1 + 0.5*x1 + 0.3*(e0 + 0.4*x1) + (rnormal()^2 - 1)
gen double z5  = 1e-5*(e0 + 0.4*x1)
gen double z7  = 1e-7*(e0 + 0.4*x1)
gen double z8  = 1e-8*(e0 + 0.4*x1)
gen double z10 = 1e-10*(e0 + 0.4*x1)
gen double y8  = 1e-8*y

* 1. Exact Fable R1 reproducer: sd = 1e-8, vce(sbentler) & noxconditional standardized
sem (y <- x1 z8), vce(sbentler)
scalar r1_ll = e(ll)
scalar r1_vz = _b[/var(z8)] * 1e16
scalar r1_svz = _se[/var(z8)] * 1e16
scalar r1_bz = _b[y:z8] * 1e-8
scalar r1_sez = _se[y:z8] * 1e-8
scalar r1_sex1 = _se[y:x1]
scalar r1_sbcbs = e(sbc_bs)

sem (y <- x1 z8), noxconditional standardized
matrix B1s = e(b_std)
matrix V1s = e(V_std)
scalar r2_bs_x1 = B1s[1, colnumb(B1s, "y:x1")]
scalar r2_bs_z = B1s[1, colnumb(B1s, "y:z8")]
scalar r2_bs_ey = B1s[1, 6]
scalar r2_vs_x1 = V1s[1, 1]
scalar r2_vs_z = V1s[2, 2]

* 2. sd = 1e-5, 1e-7, 1e-10, and both endog + exog at 1e-8
sem (y <- x1 z5), vce(sbentler)
scalar r3_ll = e(ll)
scalar r3_vz = _b[/var(z5)] * 1e10
scalar r3_sez = _se[y:z5] * 1e-5
scalar r3_sbcbs = e(sbc_bs)

sem (y <- x1 z7), noxconditional
scalar r4_ll = e(ll)
scalar r4_vz = _b[/var(z7)] * 1e14
scalar r4_sez = _se[y:z7] * 1e-7

sem (y <- x1 z10), vce(sbentler)
scalar r5_ll = e(ll)
scalar r5_vz = _b[/var(z10)] * 1e20

sem (y8 <- x1 z8), vce(sbentler)
scalar r6_ll = e(ll)
scalar r6_bz = _b[y8:z8]
scalar r6_sez = _se[y8:z8]
scalar r6_vey = _b[/var(e.y8)] * 1e16
scalar r6_sbcbs = e(sbc_bs)

* 3. Additional small-scale model shapes: single exog, cov@0, var(x1@1), 2-eq mediated DAG
sem (y <- z8), vce(sbentler)
scalar r7_ll = e(ll)
scalar r7_vz = _b[/var(z8)] * 1e16
scalar r7_sbcbs = e(sbc_bs)

sem (y <- x1 z8), cov(x1*z8@0)
scalar r8_ll = e(ll)
scalar r8_vz = _b[/var(z8)] * 1e16
scalar r8_bz = _b[y:z8] * 1e-8
scalar r8_sez = _se[y:z8] * 1e-8

sem (y <- x1 z8), var(x1@1)
scalar r9_ll = e(ll)
scalar r9_vz = _b[/var(z8)] * 1e16

sem (m <- x1 z8) (y <- m z8), mean(x1@0) vce(sbentler)
scalar r10_ll = e(ll)
scalar r10_vz = _b[/var(z8)] * 1e16
scalar r10_bmz = _b[m:z8] * 1e-8
scalar r10_smz = _se[m:z8] * 1e-8

* 4. Feasible boundary controls for P2 start-feasibility check
sem (m <- x1 x2) (y <- m x1), var(x1@0.05) cov(x1*x2@0)
scalar r11_ll = e(ll)
scalar r11_vx1 = _b[/var(x1)]

sem (m <- x1 x2 x3) (y <- m x1), cov(x1*x2@0.5 x1*x3@0.5 x2*x3@-0.5)
scalar r12_ll = e(ll)
scalar r12_vx1 = _b[/var(x1)]
"#;

    let case = DiffCase::new("wave2c_m9_sem_r2_small_scale_and_feas_parity", script)
        .require_scalars(scalars(&[
            "r1_ll", "r1_vz", "r1_svz", "r1_bz", "r1_sez", "r1_sex1", "r1_sbcbs", "r2_bs_x1",
            "r2_bs_z", "r2_bs_ey", "r2_vs_x1", "r2_vs_z", "r3_ll", "r3_vz", "r3_sez", "r3_sbcbs",
            "r4_ll", "r4_vz", "r4_sez", "r5_ll", "r5_vz", "r6_ll", "r6_bz", "r6_sez", "r6_vey",
            "r6_sbcbs", "r7_ll", "r7_vz", "r7_sbcbs", "r8_ll", "r8_vz", "r8_bz", "r8_sez", "r9_ll",
            "r9_vz", "r10_ll", "r10_vz", "r10_bmz", "r10_smz", "r11_ll", "r11_vx1", "r12_ll",
            "r12_vx1",
        ]))
        .tolerances(1e-5, 1e-5);
    run(&case);
}

#[test]
fn wave2c_m9_sem_error_and_fail_closed_unit() {
    let mut session = StataSession::new(std::env::temp_dir());
    let setup = r#"
clear all
set seed 9903
set obs 200
gen double x1 = rnormal()
gen double x2 = 0.7*x1 + sqrt(1 - 0.49)*rnormal()
gen double x2hi = 0.9*x1 + sqrt(1 - 0.81)*rnormal()
gen double x3 = 0.7*x1 + sqrt(1 - 0.49)*rnormal()
gen double x4 = rnormal()
gen double m = 0.5*x1 + rnormal()
gen double m_tight = 0.5*x1 + 0.01*rnormal()
gen double y = 0.6*m + 0.3*x1 + rnormal()
gen double pw = 1 + runiform()
gen double Xup = x1
"#;
    session.run_script(setup).expect("setup failed");

    let expected_rcs: &[(&str, i32)] = &[
        ("sem (m <- x1 x2) (y <- m x1) [pw=pw], vce(sbentler)", 198),
        ("sem (m <- x1 x2) (y <- m x1) [iw=pw], vce(sbentler)", 198),
        ("sem (m <- x1 x2) (y <- m x1), vce(sbentl)", 198),
        ("sem (m <- x1 x2) (y <- m x1), vce(sbentler extra)", 198),
        ("sem (m <- x1 x2) (y <- m x1), vce(SBENTLER)", 198),
        ("sem (m <- x1 x2) (y <- m x1), vce(Sbentler)", 198),
        (
            "sem (m <- x1 x2) (y <- m x1), xconditional noxconditional",
            198,
        ),
        (
            "sem (m <- x1 x2) (y <- m x1), noxconditional noxconditional",
            198,
        ),
        (
            "sem (m <- x1 x2) (y <- m x1), xconditional xconditional",
            198,
        ),
        ("sem (m <- x1 x2) (y <- m x1), nomeans nomeans", 198),
        ("sem (m <- x1 x2) (y <- m x1), noconstant noconstant", 198),
        (
            "sem (m <- x1 x2) (y <- m x1), standardized standardized",
            198,
        ),
        ("sem (m <- x1 x2) (y <- m x1), NOXCONDITIONAL", 198),
        (
            "sem (m <- x1 x2) (y <- m x1), covstructure(_OEx, Diagonal)",
            198,
        ),
        ("sem (m <- x1 x2) (y <- m x1), noxcon", 198),
        ("sem (m <- x1 x2) (y <- m x1), xcon", 198),
        ("sem (m <- x1 x2) (y <- m x1), mea(x1@0)", 198),
        ("sem (m <- x1 x2) (y <- m x1), var(x4)", 198),
        ("sem (m <- x1 x2) (y <- m x1), var(e.x1)", 198),
        ("sem (m <- x1 x2) (y <- m x1), var(y)", 498),
        ("sem (m <- x1 x2) (y <- m x1), var(m)", 498),
        ("sem (m <- x1 x2) (y <- m x1), cov(x1*e.y)", 498),
        ("sem (m <- x1 x2) (y <- m x1), cov(x1*y)", 498),
        ("sem (m <- x1 x2) (y <- m x1), mean(y)", 498),
        ("sem (m <- x1 x2) (y <- m x1), mean(e.y)", 498),
        ("sem (m <- x1 x2) (y <- m x1), nomeans mean(y)", 498),
        ("sem (m <- x1 x2) (y <- m x1), var(x1@-1)", 1400),
        ("sem (m <- x1 x2) (y <- m x1), var(e.m@0)", 1400),
        // P2 start-feasibility r(1400): non-PD initial exogenous covariance matrix
        ("sem (m <- x1 x2) (y <- m x1), var(x1@0.05)", 1400),
        ("sem (m <- x1 x2) (y <- m x1), cov(x1*x2@2)", 1400),
        (
            "sem (m <- x1 x2 x3) (y <- m x1), cov(x1*x2@0.6 x1*x3@0.6 x2*x3@-0.6)",
            1400,
        ),
        (
            "sem (m_tight <- x1 x2hi) (y <- m_tight x1), var(e.m_tight@a x1@a)",
            1400,
        ),
        (
            "sem (y <- x1@0.5 x2@0.2 _cons@0), var(e.y@1 x1@0.1 x2@0.1) cov(x1*x2@0.5) mean(x1@0 x2@0)",
            1400,
        ),
        ("sem (m <- x1 x2) (y <- m x1), var(x1@0)", 430),
        ("sem (m <- x1 x2) (y <- m x1), var(x*)", 111),
        ("sem (m <- x1 x2) (y <- m x1), nomeans mean(notavar)", 111),
        (
            "sem (m <- x1 x2) (y <- m x1), covstructure(_OEX, diagonal)",
            111,
        ),
        (
            "sem (m <- x1 x2) (y <- m x1), covstructure(_EX, diagonal)",
            111,
        ),
        (
            "sem (m <- x1 x2) (y <- m x1), covstructure(e._OEN, diagonal)",
            111,
        ),
        // Still-unimplemented fail-closed boundaries (r(199)):
        (
            "sem (m <- x1 x2) (y <- m x1), covstructure(_OEx, identity)",
            199,
        ),
        (
            "sem (m <- x1 x2) (y <- m x1), covstructure(_OEx, exchangeable)",
            199,
        ),
        (
            "sem (m <- x1 x2) (y <- m x1), covstructure(_OEx, zero)",
            199,
        ),
        ("sem (m <- x1 x2) (y <- m x1), vce(eim)", 199),
    ];
    for &(cmd, want_rc) in expected_rcs {
        let err = session
            .run_script(cmd)
            .expect_err(&format!("expected r({want_rc}) for `{cmd}`"));
        assert_eq!(
            err.rc(),
            want_rc,
            "expected r({want_rc}) for `{cmd}`, got r({}): {err}",
            err.rc()
        );
    }

    // Underidentified 2-variable cycle with vce(sbentler) must produce a PSD e(V) (no negative
    // diagonal variances when Delta' W Delta is rank-deficient).
    session
        .run_script("sem (m <- y) (y <- m), vce(sbentler)")
        .expect("underidentified cycle should converge cleanly");
    let v_mat = session
        .e_returns()
        .get_matrix("V")
        .expect("e(V) present")
        .clone();
    for i in 0..v_mat.rows {
        let diag = match v_mat.values[i * v_mat.cols + i] {
            MatrixCell::Finite(v) => v,
            other => panic!("expected finite e(V)[{i},{i}], got {other:?}"),
        };
        assert!(
            diag >= -1e-12,
            "expected PSD e(V)[{i},{i}] >= 0 on underidentified cycle, got {diag}"
        );
    }

    // Exact scale-invariance check down to sd = 1e-10 (past where Stata's unscaled Hessian loses
    // rank): z0 (unit), z5 (1e-5), z8 (1e-8), and z10 (1e-10) must yield identical rescaled
    // coefficients, SEs, standardized b_std/V_std, and Satorra-Bentler / LR GOF statistics.
    session
        .run_script(
            r#"
gen double z0 = x2
gen double z5 = 1e-5 * x2
gen double z8 = 1e-8 * x2
gen double z10 = 1e-10 * x2

sem (m <- x1 z0) (y <- m z0), mean(x1@0) vce(sbentler)
scalar inv0_bm = _b[m:z0]
scalar inv0_sm = _se[m:z0]
scalar inv0_vz = _b[/var(z0)]
scalar inv0_sbcms = e(sbc_ms)
scalar inv0_sbcbs = e(sbc_bs)
scalar inv0_c2ms = e(chi2_ms)
matrix BS0 = e(b_std)
matrix VS0 = e(V_std)
scalar inv0_bs = BS0[1, 2]
scalar inv0_vs = VS0[2, 2]

sem (m <- x1 z10) (y <- m z10), mean(x1@0) vce(sbentler)
scalar inv10_bm = _b[m:z10] * 1e-10
scalar inv10_sm = _se[m:z10] * 1e-10
scalar inv10_vz = _b[/var(z10)] * 1e20
scalar inv10_sbcms = e(sbc_ms)
scalar inv10_sbcbs = e(sbc_bs)
scalar inv10_c2ms = e(chi2_ms)
matrix BS10 = e(b_std)
matrix VS10 = e(V_std)
scalar inv10_bs = BS10[1, 2]
scalar inv10_vs = VS10[2, 2]
"#,
        )
        .expect("scale-invariance check should converge cleanly");
    for (a, b) in [
        ("inv0_bm", "inv10_bm"),
        ("inv0_sm", "inv10_sm"),
        ("inv0_vz", "inv10_vz"),
        ("inv0_sbcms", "inv10_sbcms"),
        ("inv0_sbcbs", "inv10_sbcbs"),
        ("inv0_c2ms", "inv10_c2ms"),
        ("inv0_bs", "inv10_bs"),
        ("inv0_vs", "inv10_vs"),
    ] {
        let va = match session.scalars().get(a) {
            Some(StataScalar::Float(v)) => *v,
            other => panic!("expected finite scalar {a}, got {other:?}"),
        };
        let vb = match session.scalars().get(b) {
            Some(StataScalar::Float(v)) => *v,
            other => panic!("expected finite scalar {b}, got {other:?}"),
        };
        let rel = (va - vb).abs() / va.abs().max(1.0);
        assert!(
            rel < 1e-8,
            "scale invariance mismatch {a}={va} vs {b}={vb} (rel={rel})"
        );
    }
}
