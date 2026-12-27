//! Clean-room synthetic differential parity tests:
//! Observed-variable linear path structural equation modeling (`sem`, `method(ml)`):
//! - Recursive mediation, overidentified models, simultaneous (non-recursive) cycles,
//!   correlated errors (`cov(e.*)` / `covstructure(e._OEn, unstructured|diagonal)`),
//!   `@` fixed & equality constraints, path & global `noconstant`, `nomeans`, `nocapslatent`,
//!   varlists, `if (expr)` clauses, `[pw]`/`[fw]`/`[iw]`, `vce(oim|robust|cluster)`,
//!   `standardized` & replay, `r(table)`, `predict ..., xb[(eq)]`, `test`/`lincom`/`nlcom`.
//! - Fail-closed `r(199)` guards for unsupported `sem` features (latent variables,
//!   `method(mlmv|adf)`, `group()`, `noxconditional`, `vce(sbentler)`, exogenous `cov()`, etc.).

use std::sync::{Mutex, MutexGuard};

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env, scalar_key};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m8 parity failed for {}: {e:?}", case.case_id));
}

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

#[test]
fn wave2c_m8_sem_core_and_vce_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 8801
set obs 300
gen double x1 = 1.5 + rnormal()
gen double x2 = -0.5 + rnormal()
gen double u1 = rnormal()
gen double u2 = 0.45*u1 + 0.9*rnormal()
gen double m = 0.5 + 0.6*x1 - 0.3*x2 + u1
gen double y = 1.0 + 0.7*m + 0.4*x1 - 0.2*x2 + u2
gen double e1 = rnormal()
gen double e2 = rnormal()
* Simultaneous cycle: s1 = 0.5 + 0.3*s2 + 0.8*x1 + e1, s2 = -0.2 - 0.25*s1 + 0.9*x2 + e2
gen double s1 = (0.5 + 0.8*x1 + e1 + 0.3*(-0.2 + 0.9*x2 + e2)) / (1 + 0.075)
gen double s2 = -0.2 - 0.25*s1 + 0.9*x2 + e2
gen int cl = ceil(_n/15)

* 1. Recursive mediation (OIM): full e() scalars, b/V, b_std/V_std, S/means, r(table)
sem (m <- x1 x2) (y <- m x1 x2)
scalar c1_N = e(N)
scalar c1_ll = e(ll)
scalar c1_cs = e(critvalue_s)
scalar c1_cb = e(critvalue_b)
scalar c1_dfm = e(df_m)
scalar c1_dfs = e(df_s)
scalar c1_dfb = e(df_b)
scalar c1_dfms = e(df_ms)
scalar c1_dfbs = e(df_bs)
scalar c1_chi2ms = e(chi2_ms)
scalar c1_chi2bs = e(chi2_bs)
scalar c1_pbs = e(p_bs)
scalar c1_pms_miss = missing(e(p_ms))
scalar c1_bm1 = _b[m:x1]
scalar c1_sm1 = _se[m:x1]
scalar c1_bym = _b[y:m]
scalar c1_sym = _se[y:m]
scalar c1_vem = _b[/var(e.m)]
scalar c1_svem = _se[/var(e.m)]
matrix B1s = e(b_std)
matrix V1s = e(V_std)
matrix S1 = e(S)
matrix M1 = e(means)
matrix T1 = r(table)
scalar c1_bstd_ym = B1s[1, colnumb(B1s, "y:m")]
scalar c1_sstd_ym = sqrt(V1s[colnumb(V1s, "y:m"), colnumb(V1s, "y:m")])
scalar c1_bstd_vem = B1s[1, colnumb(B1s, "/:var(e.m)")]
scalar c1_sstd_vem = sqrt(V1s[colnumb(V1s, "/:var(e.m)"), colnumb(V1s, "/:var(e.m)")])
scalar c1_S11 = S1[1,1]
scalar c1_S23 = S1[2,3]
scalar c1_M1 = M1[1,1]
local cv1 = colnumb(T1, "/:var(e.m)")
scalar c1_t_z_is_b = (T1[3, `cv1'] == .b)
scalar c1_t_p_is_b = (T1[4, `cv1'] == .b)
scalar c1_t_ll_v = T1[5, `cv1']
scalar c1_t_ul_v = T1[6, `cv1']

* 2. Overidentified model + robust + cluster + nlcom + test + lincom + predict
sem (m <- x1 x2) (y <- m x1)
scalar c2_ll = e(ll)
scalar c2_dfms = e(df_ms)
scalar c2_chi2ms = e(chi2_ms)
scalar c2_pms = e(p_ms)
nlcom _b[m:x2]*_b[y:m]
matrix Bnl = r(b)
matrix Vnl = r(V)
scalar c2_ind_b = Bnl[1,1]
scalar c2_ind_se = sqrt(Vnl[1,1])
test [m]x1 = [y]x1
scalar c2_test_chi2 = r(chi2)
scalar c2_test_p = r(p)
lincom [m]x1 + [y]m
scalar c2_lc_est = r(estimate)
scalar c2_lc_se = r(se)
predict double pm py, xb
predict double py2, xb(y)
predict pstub*, xb
summ pm
scalar c2_pm_mean = r(mean)
summ py
scalar c2_py_mean = r(mean)
gen double pydiff = abs(py - py2) + abs(py - pstub2)
summ pydiff
scalar c2_py_diff = r(max)

sem (m <- x1 x2) (y <- m x1), vce(robust)
scalar c2r_ll = e(ll)
scalar c2r_sym = _se[y:m]
scalar c2r_svy = _se[/var(e.y)]
scalar c2r_has_chi2ms = (e(chi2_ms) < .)
matrix Vmb = e(V_modelbased)
scalar c2r_vmb_ym = Vmb[colnumb(Vmb, "y:m"), colnumb(Vmb, "y:m")]

sem (m <- x1 x2) (y <- m x1), vce(cluster cl)
scalar c2c_ncl = e(N_clust)
scalar c2c_sym = _se[y:m]
scalar c2c_svy = _se[/var(e.y)]

* 3. Correlated errors, covstructure, SUR, fixed cov, reversed cov
sem (m <- x1 x2) (y <- m x1), cov(e.m*e.y)
scalar c3_ll = e(ll)
scalar c3_dfms = e(df_ms)
scalar c3_bym = _b[y:m]
scalar c3_sym = _se[y:m]
scalar c3_cov = _b[/cov(e.m,e.y)]
scalar c3_scov = _se[/cov(e.m,e.y)]
matrix B3s = e(b_std)
matrix V3s = e(V_std)
scalar c3_cov_std = B3s[1, colnumb(B3s, "/:cov(e.m,e.y)")]
scalar c3_scov_std = sqrt(V3s[colnumb(V3s, "/:cov(e.m,e.y)"), colnumb(V3s, "/:cov(e.m,e.y)")])

sem (m <- x1 x2) (y <- x1 x2), covstr(e._OEn, unstructured)
scalar c3u_ll = e(ll)
scalar c3u_cov = _b[/cov(e.m,e.y)]
scalar c3u_scov = _se[/cov(e.m,e.y)]

sem (m <- x1 x2) (y <- m x1), covariance(e.y*e.m)
scalar c3rev_cov = _b[/cov(e.m,e.y)]

sem (m <- x1 x2) (y <- m x1), cov(e.m*e.y@0.2)
scalar c3f_ll = e(ll)
scalar c3f_bym = _b[y:m]
scalar c3f_cov = _b[/cov(e.m,e.y)]

* 4. Simultaneous non-recursive cycle (OIM and robust)
sem (s1 <- s2 x1) (s2 <- s1 x2)
scalar c4_ll = e(ll)
scalar c4_b12 = _b[s1:s2]
scalar c4_s12 = _se[s1:s2]
scalar c4_b21 = _b[s2:s1]
scalar c4_s21 = _se[s2:s1]
scalar c4_v1 = _b[/var(e.s1)]
matrix B4s = e(b_std)
scalar c4_b12_std = B4s[1, colnumb(B4s, "s1:s2")]

sem (s1 <- s2 x1) (s2 <- s1 x2), vce(robust)
scalar c4r_s12 = _se[s1:s2]
scalar c4r_s21 = _se[s2:s1]
"#;

    let case = DiffCase::new("wave2c_m8_sem_core_and_vce_parity", script)
        .require_scalars(scalars(&[
            "c1_N",
            "c1_ll",
            "c1_cs",
            "c1_cb",
            "c1_dfm",
            "c1_dfs",
            "c1_dfb",
            "c1_dfms",
            "c1_dfbs",
            "c1_chi2ms",
            "c1_chi2bs",
            "c1_pbs",
            "c1_pms_miss",
            "c1_bm1",
            "c1_sm1",
            "c1_bym",
            "c1_sym",
            "c1_vem",
            "c1_svem",
            "c1_bstd_ym",
            "c1_sstd_ym",
            "c1_bstd_vem",
            "c1_sstd_vem",
            "c1_S11",
            "c1_S23",
            "c1_M1",
            "c1_t_z_is_b",
            "c1_t_p_is_b",
            "c1_t_ll_v",
            "c1_t_ul_v",
            "c2_ll",
            "c2_dfms",
            "c2_chi2ms",
            "c2_pms",
            "c2_ind_b",
            "c2_ind_se",
            "c2_test_chi2",
            "c2_test_p",
            "c2_lc_est",
            "c2_lc_se",
            "c2_pm_mean",
            "c2_py_mean",
            "c2_py_diff",
            "c2r_ll",
            "c2r_sym",
            "c2r_svy",
            "c2r_has_chi2ms",
            "c2r_vmb_ym",
            "c2c_ncl",
            "c2c_sym",
            "c2c_svy",
            "c3_ll",
            "c3_dfms",
            "c3_bym",
            "c3_sym",
            "c3_cov",
            "c3_scov",
            "c3_cov_std",
            "c3_scov_std",
            "c3u_ll",
            "c3u_cov",
            "c3u_scov",
            "c3rev_cov",
            "c3f_ll",
            "c3f_bym",
            "c3f_cov",
            "c4_ll",
            "c4_b12",
            "c4_s12",
            "c4_b21",
            "c4_s21",
            "c4_v1",
            "c4_b12_std",
            "c4r_s12",
            "c4r_s21",
        ]))
        .tolerances(1e-6, 1e-6);
    run(&case);
}

#[test]
fn wave2c_m8_sem_constraints_weights_syntax_replay_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 8802
set obs 300
gen double x1 = 2 + rnormal()
gen double x2 = -1 + rnormal()
gen double x3 = 2*x1
gen double m = 1.5 + 0.6*x1 - 0.3*x2 + rnormal()
gen double y = 2.0 + 0.7*m + 0.4*x1 - 0.2*x2 + rnormal()
gen double w = 1 + runiform()*3
gen int fw = 1 + floor(runiform()*4)
gen byte g = mod(_n, 3) + 1
gen double UpX = x1
gen double UpY = y

* 1. Fixed slope, equality constraint, fixed error var, path noconstant, standardized replay
sem (m <- x1@0.5 x2, noconstant) (y <- m x1@a x2@a), variance(e.y@1)
scalar c1_ll = e(ll)
scalar c1_dfm = e(df_m)
scalar c1_dfms = e(df_ms)
scalar c1_bm1 = _b[m:x1]
scalar c1_byx1 = _b[y:x1]
scalar c1_byx2 = _b[y:x2]
scalar c1_sbyx1 = _se[y:x1]
scalar c1_mcons = _b[m:_cons]
matrix T1 = r(table)
local cv1 = colnumb(T1, "/:var(e.y)")
scalar c1_vy_z_b = (T1[3, `cv1'] == .b)
scalar c1_vy_p_b = (T1[4, `cv1'] == .b)
scalar c1_vy_se_m = missing(T1[2, `cv1'])

sem, standardized level(90)
matrix T1s = r(table)
local cv1s = colnumb(T1s, "/:var(e.y)")
scalar c1s_vy_b = T1s[1, `cv1s']
scalar c1s_vy_se = T1s[2, `cv1s']
scalar c1s_vy_ll = T1s[5, `cv1s']
scalar c1s_vy_ul = T1s[6, `cv1s']
scalar c1s_lvl = r(level)

* Bare replay reverts to unstandardized
sem
matrix T1u = r(table)
scalar c1u_bym = T1u[1, colnumb(T1u, "y:m")]

* notable clears r(table), coeflegend keeps r(table)
sem, notable
capture confirm matrix r(table)
scalar c1_notable_rc = _rc
sem, coeflegend
capture confirm matrix r(table)
scalar c1_cl_rc = _rc

* estimates store / restore + replay
estimates store m_sem1
sem (y <- x1)
estimates restore m_sem1
sem, standardized
matrix T1r = r(table)
scalar c1r_vy_b = T1r[1, colnumb(T1r, "/:var(e.y)")]

* 2. Global noconstant (OIM, robust, standardized) & nomeans (OIM, standardized, predict)
sem (m <- x1 x2) (y <- m x1), noconstant standardized
scalar c2nc_ll = e(ll)
scalar c2nc_dfm = e(df_m)
scalar c2nc_dfms = e(df_ms)
scalar c2nc_bym = _b[y:m]
matrix T2nc = r(table)
scalar c2nc_std_ym = T2nc[1, colnumb(T2nc, "y:m")]
scalar c2nc_std_sym = T2nc[2, colnumb(T2nc, "y:m")]
scalar c2nc_std_vy = T2nc[1, colnumb(T2nc, "/:var(e.y)")]

sem (m <- x1 x2) (y <- m x1), noconstant vce(robust)
scalar c2ncr_sym = _se[y:m]
scalar c2ncr_svy = _se[/var(e.y)]

sem (m <- x1 x2) (y <- m x1), nomeans standardized
scalar c2nm_ll = e(ll)
scalar c2nm_dfm = e(df_m)
scalar c2nm_dfs = e(df_s)
scalar c2nm_dfms = e(df_ms)
scalar c2nm_dfbs = e(df_bs)
scalar c2nm_bym = _b[y:m]
matrix T2nm = r(table)
scalar c2nm_std_ym = T2nm[1, colnumb(T2nm, "y:m")]
scalar c2nm_std_sym = T2nm[2, colnumb(T2nm, "y:m")]
predict double pm_nm py_nm, xb
summ py_nm
scalar c2nm_py_mean = r(mean)

* 3. 0-free-parameter model (all constrained)
sem (y <- x1@0.5 _cons@0), var(e.y@1)
scalar c3_0f_ll = e(ll)
scalar c3_0f_dfm = e(df_m)
scalar c3_0f_dfms = e(df_ms)
scalar c3_0f_chi2ms = e(chi2_ms)

* 4. Weights: pw, fw, fw+robust, iw
sem (m <- x1 x2) (y <- m x1) [pw=w]
scalar c4_pw_N = e(N)
scalar c4_pw_ll = e(ll)
scalar c4_pw_bym = _b[y:m]
scalar c4_pw_sym = _se[y:m]

sem (m <- x1 x2) (y <- m x1) [fw=fw]
scalar c4_fw_N = e(N)
scalar c4_fw_ll = e(ll)
scalar c4_fw_bym = _b[y:m]
scalar c4_fw_sym = _se[y:m]

sem (m <- x1 x2) (y <- m x1) [fw=fw], vce(robust)
scalar c4_fwr_sym = _se[y:m]

sem (m <- x1 x2) (y <- m x1) [iw=w]
scalar c4_iw_N = e(N)
scalar c4_iw_ll = e(ll)
scalar c4_iw_sym = _se[y:m]

* 5. Syntax variants: right-arrow, multi-LHS, split paths, unparenthesized, empty RHS, varlist, if(), nocapslatent
sem (x1 x2 -> m) (m x1 -> y) if (x1 > 0) & inrange(x2, -3, 2)
scalar c5_arr_N = e(N)
scalar c5_arr_ll = e(ll)
scalar c5_arr_bym = _b[y:m]

sem (m y <- x1-x2)
scalar c5_mlhs_ll = e(ll)
scalar c5_mlhs_bm1 = _b[m:x1]
scalar c5_mlhs_by2 = _b[y:x2]

sem (x1 -> m) (x2 -> m) (m -> y) (x1 -> y)
scalar c5_split_ll = e(ll)
scalar c5_split_bym = _b[y:m]

sem y <- x1 x2
scalar c5_nopar_ll = e(ll)
scalar c5_nopar_b1 = _b[y:x1]

sem (y <- )
scalar c5_q0_ll = e(ll)
scalar c5_q0_dfm = e(df_m)
scalar c5_q0_b = _b[y:_cons]

sem (UpY <- UpX), nocapslatent
scalar c5_caps_ll = e(ll)
scalar c5_caps_b = _b[UpY:UpX]

* 6. Exact Stata error contracts
capture sem (y <- x1) [aw=w]
scalar e_aw_rc = _rc
capture sem (y <- i.g x1)
scalar e_fv_rc = _rc
capture sem (x1 -> m -> y)
scalar e_chain_rc = _rc
capture sem (m <- x1 x2) (y <- m x1), nomeans vce(robust)
scalar e_nmrob_rc = _rc
capture sem (y <- x1 x2 x3)
scalar e_collin_rc = _rc
sem (m <- x1 x2) (y <- m x1)
capture predict err_res, residuals
scalar e_pred_res_rc = _rc
capture predict p_one_only, xb
scalar e_pred_1v_rc = _rc
"#;

    let case = DiffCase::new(
        "wave2c_m8_sem_constraints_weights_syntax_replay_parity",
        script,
    )
    .require_scalars(scalars(&[
        "c1_ll",
        "c1_dfm",
        "c1_dfms",
        "c1_bm1",
        "c1_byx1",
        "c1_byx2",
        "c1_sbyx1",
        "c1_mcons",
        "c1_vy_z_b",
        "c1_vy_p_b",
        "c1_vy_se_m",
        "c1s_vy_b",
        "c1s_vy_se",
        "c1s_vy_ll",
        "c1s_vy_ul",
        "c1s_lvl",
        "c1u_bym",
        "c1_notable_rc",
        "c1_cl_rc",
        "c1r_vy_b",
        "c2nc_ll",
        "c2nc_dfm",
        "c2nc_dfms",
        "c2nc_bym",
        "c2nc_std_ym",
        "c2nc_std_sym",
        "c2nc_std_vy",
        "c2ncr_sym",
        "c2ncr_svy",
        "c2nm_ll",
        "c2nm_dfm",
        "c2nm_dfs",
        "c2nm_dfms",
        "c2nm_dfbs",
        "c2nm_bym",
        "c2nm_std_ym",
        "c2nm_std_sym",
        "c2nm_py_mean",
        "c3_0f_ll",
        "c3_0f_dfm",
        "c3_0f_dfms",
        "c3_0f_chi2ms",
        "c4_pw_N",
        "c4_pw_ll",
        "c4_pw_bym",
        "c4_pw_sym",
        "c4_fw_N",
        "c4_fw_ll",
        "c4_fw_bym",
        "c4_fw_sym",
        "c4_fwr_sym",
        "c4_iw_N",
        "c4_iw_ll",
        "c4_iw_sym",
        "c5_arr_N",
        "c5_arr_ll",
        "c5_arr_bym",
        "c5_mlhs_ll",
        "c5_mlhs_bm1",
        "c5_mlhs_by2",
        "c5_split_ll",
        "c5_split_bym",
        "c5_nopar_ll",
        "c5_nopar_b1",
        "c5_q0_ll",
        "c5_q0_dfm",
        "c5_q0_b",
        "c5_caps_ll",
        "c5_caps_b",
        "e_aw_rc",
        "e_fv_rc",
        "e_chain_rc",
        "e_nmrob_rc",
        "e_collin_rc",
        "e_pred_res_rc",
        "e_pred_1v_rc",
    ]))
    .tolerances(1e-6, 1e-6);
    run(&case);
}

#[test]
fn wave2c_m8_sem_scale_and_missing_predict_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 8803
set obs 250
gen double x1 = 1.5 + rnormal()
gen double x2 = -0.5 + rnormal()
gen double x_big = 60000 + 8000*rnormal()
gen double x_tiny = 1e-5 * (1 + rnormal())
gen double m1 = 0.5 + 0.6*x1 - 0.3*x2 + rnormal()
gen double m2 = -0.2 + 0.5*m1 + 0.4*x1 + rnormal()
gen double y  = 1.0 + 0.7*m2 + 0.3*m1 + 0.2*x1 - 0.2*x2 + rnormal()
gen double y_big = 1e6 + 50000*x1 + 2*x_big + 1e4*rnormal()
gen double y_scale = 2.0 + 1e-5*x_big + 1e4*x_tiny + rnormal()
gen str8 cl_str = "C" + string(ceil(_n/15))
gen double w_pos = 1 + runiform()*3
gen double w_zero = cond(_n <= 10, 0, w_pos)
gen double w_neg = cond(_n <= 5, -1, w_pos)

* 1. Extreme covariate and outcome scales (OIM, robust, standardized)
sem (y_scale <- x_big x_tiny)
scalar s1_ll = e(ll)
scalar s1_b1 = _b[y_scale:x_big]
scalar s1_se1 = _se[y_scale:x_big]
scalar s1_b2 = _b[y_scale:x_tiny]
scalar s1_se2 = _se[y_scale:x_tiny]

sem (y_big <- x1 x_big)
scalar s2_ll = e(ll)
scalar s2_b1 = _b[y_big:x1]
scalar s2_se1 = _se[y_big:x1]
scalar s2_b2 = _b[y_big:x_big]
scalar s2_se2 = _se[y_big:x_big]

sem (y_scale <- x_big x_tiny), vce(robust) standardized
matrix Ts3 = r(table)
scalar s3_b1 = Ts3[1,1]
scalar s3_se1 = Ts3[2,1]
scalar s3_b2 = Ts3[1,2]
scalar s3_se2 = Ts3[2,2]

* 2. Underidentified negative df_ms + 3-eq equal error vars/covs + string cluster + weight edge cases
sem (m1 <- x1) (y <- m1 x1), cov(e.m1*e.y)
scalar u1_ll = e(ll)
scalar u1_dfms = e(df_ms)

sem (m1 <- x1 x2) (m2 <- m1 x1) (y <- m2 x2), var(e.m1@v e.m2@v) cov(e.m1*e.y@c e.m2*e.y@c)
scalar u2_ll = e(ll)
scalar u2_dfm = e(df_m)
scalar u2_v = _b[/var(e.m1)]
scalar u2_sv = _se[/var(e.m1)]
scalar u2_c = _b[/cov(e.m1,e.y)]
scalar u2_sc = _se[/cov(e.m1,e.y)]

sem (m1 <- x1 x2) (y <- m1 x1), vce(cluster cl_str)
scalar u3_ncl = e(N_clust)
scalar u3_se = _se[y:m1]

sem (y <- x1 x2) [pw=w_zero]
scalar u4_N = e(N)
scalar u4_b1 = _b[y:x1]
scalar u4_se1 = _se[y:x1]
capture sem (y <- x1 x2) [pw=w_neg]
scalar u4_neg_rc = _rc
capture sem (y <- x1 x2) [fw=w_pos]
scalar u4_fw_rc = _rc

* 3. Conditional-Gaussian predict, xb on missing endogenous, missing exogenous, all-missing, and nomeans
gen double m_m = m1
gen double x1_m = x1
gen double y_m = y
replace m_m = . in 1/12
replace x1_m = . in 1
replace y_m = . in 1
replace x1_m = . in 15/18

sem (m_m <- x1_m x2) (y_m <- m_m x1_m)
predict double pm_def py_def, xb
scalar p1_r1_m = pm_def[1]
scalar p1_r1_y = py_def[1]
scalar p1_r2_y = py_def[2]
scalar p1_r15_m = pm_def[15]
scalar p1_r15_y = py_def[15]
summ py_def
scalar p1_N = r(N)
scalar p1_mean = r(mean)

sem (m_m <- x1_m x2) (y_m <- m_m x1_m), nomeans
predict double pm_nm py_nm, xb
scalar p2_r1_m = pm_nm[1]
scalar p2_r1_y = py_nm[1]
scalar p2_r2_y = py_nm[2]
summ py_nm
scalar p2_N = r(N)
scalar p2_mean = r(mean)
"#;

    let case = DiffCase::new("wave2c_m8_sem_scale_and_missing_predict_parity", script)
        .require_scalars(scalars(&[
            "s1_ll",
            "s1_b1",
            "s1_se1",
            "s1_b2",
            "s1_se2",
            "s2_ll",
            "s2_b1",
            "s2_se1",
            "s2_b2",
            "s2_se2",
            "s3_b1",
            "s3_se1",
            "s3_b2",
            "s3_se2",
            "u1_ll",
            "u1_dfms",
            "u2_ll",
            "u2_dfm",
            "u2_v",
            "u2_sv",
            "u2_c",
            "u2_sc",
            "u3_ncl",
            "u3_se",
            "u4_N",
            "u4_b1",
            "u4_se1",
            "u4_neg_rc",
            "u4_fw_rc",
            "p1_r1_m",
            "p1_r1_y",
            "p1_r2_y",
            "p1_r15_m",
            "p1_r15_y",
            "p1_N",
            "p1_mean",
            "p2_r1_m",
            "p2_r1_y",
            "p2_r2_y",
            "p2_N",
            "p2_mean",
        ]))
        .tolerances(1e-5, 1e-5);
    run(&case);
}

#[test]
fn wave2c_m8_sem_r2_fable_fixes_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 4808
set obs 300
gen double x1 = 1 + rnormal()
gen double x2 = -0.5 + 0.4*x1 + rnormal()
gen double x3 = rnormal()
gen double m = 0.5 + 0.6*x1 - 0.3*x2 + rnormal()
gen double q = 0.2 + 0.5*m + 0.3*x3 + rnormal()
gen double y = 1.0 + 0.7*m + 0.4*q + 0.4*x1 + rnormal()
gen double m100 = 100 + m
gen int yr = 1990 + mod(_n, 20)
gen double wage = 20 + 0.3*(yr - 2000) + 2*m + rnormal()
gen double s1 = (0.5 + 0.8*x1 + rnormal() + 0.3*(-0.2 + 0.9*x2 + rnormal())) / 1.075
gen double s2 = -0.2 - 0.25*s1 + 0.9*x2 + rnormal()
gen int cl7 = mod(_n, 7) + 1

* P1-1: Canonical first-textual-appearance ordering (oyvars, oxvars, endog-then-exog within eq)
sem (m -> y) (x1 -> m)
matrix B_p1a = e(b)
scalar p1a_b1 = B_p1a[1,1]
scalar p1a_b3 = B_p1a[1,3]
predict double pa pb, xb
summ pa
scalar p1a_pa = r(mean)
summ pb
scalar p1a_pb = r(mean)

sem (y <- x3 q x1 m) (q <- x3 m) (m <- x2 x1)
matrix B_p1b = e(b)
scalar p1b_b1 = B_p1b[1,1]
scalar p1b_b2 = B_p1b[1,2]
scalar p1b_b3 = B_p1b[1,3]
scalar p1b_b4 = B_p1b[1,4]
scalar p1b_b6 = B_p1b[1,6]
scalar p1b_b9 = B_p1b[1,9]

* P1-2: Mediated and cyclic standardized VCE (T = (I - B)^{-1} - I scale-ratio term)
sem (m <- x1) (q <- m) (y <- q m)
matrix Vs_p2 = e(V_std)
scalar p2_v_ym = Vs_p2[rownumb(Vs_p2, "y:m"), colnumb(Vs_p2, "y:m")]
scalar p2_c_ym_qm = Vs_p2[rownumb(Vs_p2, "y:m"), colnumb(Vs_p2, "q:m")]
scalar p2_v_yq = Vs_p2[rownumb(Vs_p2, "y:q"), colnumb(Vs_p2, "y:q")]

sem (m <- x1) (q <- m) (y <- q m), vce(robust)
matrix Vsr_p2 = e(V_std)
scalar p2r_v_ym = Vsr_p2[rownumb(Vsr_p2, "y:m"), colnumb(Vsr_p2, "y:m")]

sem (s1 <- s2 x1) (s2 <- s1 x2)
matrix Vsc_p2 = e(V_std)
scalar p2c_v_12 = Vsc_p2[rownumb(Vsc_p2, "s1:s2"), colnumb(Vsc_p2, "s1:s2")]
scalar p2c_v_21 = Vsc_p2[rownumb(Vsc_p2, "s2:s1"), colnumb(Vsc_p2, "s2:s1")]

* P1-3: Explicit _cons overrides noconstant / nocons
sem (m <- x1 _cons), noconstant
scalar p3a_ll = e(ll)
scalar p3a_c = _b[m:_cons]

sem (m <- x1) (y <- m x1 _cons@2), noconstant
scalar p3b_ll = e(ll)
scalar p3b_mc = _b[m:_cons]
scalar p3b_yc = _b[y:_cons]

sem (m <- x1 _cons@1, nocons)
scalar p3c_ll = e(ll)
scalar p3c_c = _b[m:_cons]

sem (m <- x1 _cons@2) (m <- x2, nocons)
scalar p3d_c = _b[m:_cons]

sem (m <- x1, nocons) (m <- x2 _cons@2)
scalar p3e_c = _b[m:_cons]

* P1-5: Location-shifted variables (m100 = 100 + m, yr = 1990..2009) OIM & robust + constrained cycle
sem (m100 <- x1 x2) (y <- m100 x1)
scalar p5a_ll = e(ll)
scalar p5a_b = _b[y:m100]
scalar p5a_se = _se[y:m100]
scalar p5a_c = _b[y:_cons]
scalar p5a_sec = _se[y:_cons]

sem (m100 <- x1 x2) (y <- m100 x1), vce(robust)
scalar p5ar_se = _se[y:m100]
scalar p5ar_sec = _se[y:_cons]

sem (m <- x1 yr) (wage <- m yr x2)
scalar p5b_ll = e(ll)
scalar p5b_bm = _b[wage:m]
scalar p5b_byr = _b[wage:yr]
scalar p5b_seyr = _se[wage:yr]
scalar p5b_c = _b[wage:_cons]

sem (s1 <- s2@0.2 x1) (s2 <- s1 x2)
scalar p5c_ll = e(ll)
scalar p5c_b21 = _b[s2:s1]

* P1-6: Duplicate path overrides earlier constraint (even back to free)
sem (y <- m@1) (y <- m x1)
scalar p6_ll = e(ll)
scalar p6_bm = _b[y:m]

* P1-7: Ordered cov() and covstructure() (last wins)
sem (m <- x1 x2) (q <- x1 x3), cov(e.m*e.q) covstructure(e._OEn, diagonal)
scalar p7a_ll = e(ll)
scalar p7a_cols = colsof(e(b))

sem (m <- x1 x2) (q <- x1 x3), cov(e.m*e.q@0.05) covstructure(e._OEn, unstructured)
scalar p7b_ll = e(ll)
scalar p7b_cov = _b[/cov(e.m,e.q)]

* P2/P3 quick wins: @0 slope drops column, few clusters cap rank/df_m, c.var, @inf/@nan labels, error codes
sem (m <- x1 x2@0) (y <- m x1)
scalar p2_at0_cols = colsof(e(b))
capture display _b[m:x2]
scalar p2_at0_rc = _rc

sem (m <- x1 x2) (y <- m x1), vce(cluster cl7)
scalar p2_cl7_rank = e(rank)
scalar p2_cl7_dfm = e(df_m)

sem (y <- c.x1 x2)
scalar p2_cx1_b = _b[y:x1]

sem (m <- x1@inf x2@nan) (y <- m x1@inf x2@nan)
scalar p2_inf_b = _b[m:x1]
scalar p2_nan_b = _b[m:x2]

capture sem (y <- m x1), var(e.y@0)
scalar p3_var0_rc = _rc
capture sem (y <- m x1), standardized coeflegend
scalar p3_stdcl_rc = _rc
capture sem (y <- m @ 0.5 x1)
scalar p3_atsp_rc = _rc
capture sem (y <- m x1), vce(oim) vce(robust)
scalar p3_dupvce_rc = _rc
sem (m <- x1) (y <- m x1)
capture predict bad_p, xb(x1)
scalar p3_badxb_rc = _rc

* P1-4: Extended missings (.a-.z) must NOT be imputed by predict, xb (run last since it edits data)
replace x1 = .a in 1
replace m = .b in 2
replace x2 = . in 3
sem (m <- x1 x2) (y <- m x1)
scalar p4_N = e(N)
predict double pm4 py4, xb
count if pm4 < .
scalar p4_cnt_m = r(N)
count if py4 < .
scalar p4_cnt_y = r(N)
scalar p4_r1_miss = missing(pm4[1])
scalar p4_r2_miss = missing(py4[2])
scalar p4_r3_pm = pm4[3]
"#;

    let case = DiffCase::new("wave2c_m8_sem_r2_fable_fixes_parity", script)
        .require_scalars(scalars(&[
            "p1a_b1",
            "p1a_b3",
            "p1a_pa",
            "p1a_pb",
            "p1b_b1",
            "p1b_b2",
            "p1b_b3",
            "p1b_b4",
            "p1b_b6",
            "p1b_b9",
            "p2_v_ym",
            "p2_c_ym_qm",
            "p2_v_yq",
            "p2r_v_ym",
            "p2c_v_12",
            "p2c_v_21",
            "p3a_ll",
            "p3a_c",
            "p3b_ll",
            "p3b_mc",
            "p3b_yc",
            "p3c_ll",
            "p3c_c",
            "p3d_c",
            "p3e_c",
            "p5a_ll",
            "p5a_b",
            "p5a_se",
            "p5a_c",
            "p5a_sec",
            "p5ar_se",
            "p5ar_sec",
            "p5b_ll",
            "p5b_bm",
            "p5b_byr",
            "p5b_seyr",
            "p5b_c",
            "p5c_ll",
            "p5c_b21",
            "p6_ll",
            "p6_bm",
            "p7a_ll",
            "p7a_cols",
            "p7b_ll",
            "p7b_cov",
            "p2_at0_cols",
            "p2_at0_rc",
            "p2_cl7_rank",
            "p2_cl7_dfm",
            "p2_cx1_b",
            "p2_inf_b",
            "p2_nan_b",
            "p3_var0_rc",
            "p3_stdcl_rc",
            "p3_atsp_rc",
            "p3_dupvce_rc",
            "p3_badxb_rc",
            "p4_N",
            "p4_cnt_m",
            "p4_cnt_y",
            "p4_r1_miss",
            "p4_r2_miss",
            "p4_r3_pm",
        ]))
        .tolerances(1e-5, 1e-5);
    run(&case);
}

#[test]
fn wave2c_m8_sem_fail_closed_unit() {
    let mut session = StataSession::new(std::env::temp_dir());
    let setup = r#"
clear all
set obs 80
gen double x1 = rnormal()
gen double x2 = rnormal()
gen double m = 0.5*x1 + rnormal()
gen double y = 0.6*m + 0.3*x1 + rnormal()
gen double UpY = y
gen byte grp = mod(_n, 2) + 1
"#;
    session.run_script(setup).expect("setup failed");

    let fail_closed_cmds = [
        "sem (y <- x1), method(adf)",
        "sem (y <- x1), group(grp)",
        "sem (y <- x1), vce(eim)",
        "sem (y <- x1), constraints(1)",
        "sem (y <- x1 x2), covstructure(_OEx, exchangeable)",
        "sem (m <- x1) y <- m",
        "sem (y <- (x1 x2)@a)",
        "sem (y <- x1) [w=grp]",
        "sem (y <- x1), tolerance(1e-8)",
        "sem (y <- x1), nocnsreport",
        "sem (y <- x1), cformat(%9.3f)",
    ];
    for cmd in fail_closed_cmds {
        let err = session
            .run_script(cmd)
            .expect_err(&format!("expected fail-closed r(199) for `{cmd}`"));
        assert_eq!(
            err.rc(),
            199,
            "expected r(199) for `{cmd}`, got r({}): {err}",
            err.rc(),
        );
    }

    session
        .run_script("sem (m <- x1) (y <- m x1)")
        .expect("baseline sem should succeed");
    let err = session
        .run_script("predict sc*, scores")
        .expect_err("predict scores should fail closed");
    assert_eq!(err.rc(), 199);
}
