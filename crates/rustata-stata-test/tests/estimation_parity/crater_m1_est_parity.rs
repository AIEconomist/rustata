//! Clean-room synthetic differential parity tests for Crater M1 estimation hardening:
//! combined `robust cluster()` VCE specifications, `regress ..., eform()`, `xtreg` (`re`, `be`,
//! `fe nonest`), legacy `ivreg`, `logistic`, and standalone `margins` after nonlinear & panel models.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, scalar_key};

fn m1_panel_preamble() -> &'static str {
    r#"
clear all
set obs 80
gen int id = ceil(_n / 4)
gen int t = mod(_n - 1, 4) + 1
gen int cl = ceil(_n / 8)
gen int nonest_cl = mod(_n - 1, 7) + 1
gen double x1 = mod(7 * _n, 13) * 0.25 - 1.5
gen double x2 = mod(5 * _n, 11) * 0.30 - 1.2
gen double z1 = mod(3 * _n, 17) * 0.20 - 1.3
gen double z2 = mod(11 * _n, 19) * 0.15 - 1.0
gen double u_i = 0.6 * sin(id)
gen double xe = 0.7 * z1 + 0.4 * z2 + 0.2 * x1 + 0.15 * mod(_n, 5)
gen double y = 1.2 + 1.5 * x1 - 0.8 * x2 + u_i + 0.3 * sin(_n * 1.3)
gen double y_iv = 0.9 + 1.8 * xe - 0.6 * x1 + 0.25 * cos(_n * 1.1)
gen byte y_bin = (0.3 + 0.9 * x1 - 0.7 * x2 + 0.4 * sin(_n)) > 0
gen int y_cnt = floor(exp(0.4 + 0.35 * x1 - 0.25 * x2 + 0.15 * sin(_n)))
* Drop a few rows so the panel is unbalanced (exercises Swamy-Arora harmonic T-bar).
drop if _n == 4 | _n == 12 | _n == 28
xtset id t
"#
}

#[test]
fn crater_m1_vce_robust_cluster_combinations() {
    let script = format!(
        r#"{}
* Both orders (`robust cluster()` and `cluster() robust`) succeed across estimators.
regress y x1 x2, robust cluster(cl)
matrix b_reg1 = e(b)
matrix V_reg1 = e(V)

regress y x1 x2, cluster(cl) robust eform(OR)
matrix b_reg2 = e(b)
matrix V_reg2 = e(V)

areg y x1 x2, absorb(id) robust cluster(cl)
matrix V_areg = e(V)

logit y_bin x1 x2, robust cluster(cl)
matrix V_logit = e(V)

probit y_bin x1 x2, cluster(cl) robust
matrix V_probit = e(V)

poisson y_cnt x1 x2, robust cluster(cl)
matrix V_pois = e(V)

ivregress 2sls y_iv x1 (xe = z1 z2), robust cluster(cl)
matrix V_iv = e(V)

xtreg y x1 x2, fe robust cluster(cl)
matrix V_xt = e(V)

* Invalid duplicate / conflicting VCE specifications still fail with r(198).
capture regress y x1 x2, robust robust
scalar rc_dup_rob = _rc
capture regress y x1 x2, cluster(cl) cluster(cl)
scalar rc_dup_cl = _rc
capture regress y x1 x2, vce(robust) robust
scalar rc_vce_rob = _rc
capture regress y x1 x2, vce(robust) cluster(cl)
scalar rc_vce_cl = _rc

* @OBSERVE
"#,
        m1_panel_preamble()
    );

    let case = DiffCase::new("crater_m1_vce_robust_cluster_combinations", script)
        .require_scalars([
            scalar_key::scalar("rc_dup_rob"),
            scalar_key::scalar("rc_dup_cl"),
            scalar_key::scalar("rc_vce_rob"),
            scalar_key::scalar("rc_vce_cl"),
        ])
        .require_matrices([
            "b_reg1", "V_reg1", "b_reg2", "V_reg2", "V_areg", "V_logit", "V_probit", "V_pois",
            "V_iv", "V_xt",
        ])
        .tolerances(1e-7, 1e-6);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M1 robust cluster() combinations must match Stata/SE 19.5");
}

#[test]
fn crater_m1_xtreg_re_be_and_fe_nonest() {
    let script = format!(
        r#"{}
* Default xtreg (RE Swamy-Arora) on unbalanced panel
xtreg y x1 x2
matrix b_re = e(b)
matrix V_re = e(V)
scalar re_N = e(N)
scalar re_Ng = e(N_g)
scalar re_su = e(sigma_u)
scalar re_se = e(sigma_e)
scalar re_rho = e(rho)
scalar re_r2w = e(r2_w)
scalar re_r2b = e(r2_b)
scalar re_r2o = e(r2_o)
scalar re_chi2 = e(chi2)
predict double re_xb, xb
predict double re_u, u
predict double re_ue, ue
predict double re_e, e

* Explicit RE with Swamy-Arora (`sa`) on unbalanced panel, theta, robust and cluster VCE
xtreg y x1 x2, re sa theta vce(robust)
matrix b_re_sa = e(b)
matrix V_re_rob = e(V)
scalar re_sa_su = e(sigma_u)
scalar re_sa_se = e(sigma_e)
scalar re_rob_chi2 = e(chi2)

xtreg y x1 x2, re vce(cluster cl)
matrix V_re_cl = e(V)

* RE with time-invariant non-binary-exact float regressor (no within-demeaning float noise)
gen double z_ti = mod(id * 3, 7) * 0.4
xtreg y x1 x2 z_ti, re
matrix b_re_ti = e(b)
matrix V_re_ti = e(V)
scalar re_ti_su = e(sigma_u)
scalar re_ti_se = e(sigma_e)

xtreg y x1 x2 z_ti, re sa
matrix b_re_ti_sa = e(b)
scalar re_ti_sa_su = e(sigma_u)

* Collinearity omission order in RE and BE
gen double d1 = (mod(id, 3) == 0)
gen double d2 = (mod(id, 3) == 1)
gen double d3 = (mod(id, 3) == 2)
gen double one = 1
xtreg y x1 d1 d2 d3, re
local cn_re_dum : colnames e(b)
gen str64 re_dum_cn = `"`cn_re_dum'"' in 1
xtreg y x1 one, re
local cn_re_one : colnames e(b)
gen str64 re_one_cn = `"`cn_re_one'"' in 1
xtreg y x1 d1 d2 d3, be
scalar be_dum_bx1 = _b[x1]
scalar be_dum_sex1 = _se[x1]
scalar be_dum_dfm = e(df_m)
scalar be_dum_F = e(F)
predict double be_dum_xb, xb
gen double x1_dup = 2 * x1 + 3
xtreg y x1 x1_dup, be
local cn_be_dup : colnames e(b)
gen str64 be_dup_cn = `"`cn_be_dup'"' in 1
xtreg y x1 one, be
local cn_be_one : colnames e(b)
gen str64 be_one_cn = `"`cn_be_one'"' in 1

* Between-effects (BE) default and WLS (including normalized rss/mss/rmse)
xtreg y x1 x2, be
matrix b_be = e(b)
matrix V_be = e(V)
scalar be_N = e(N)
scalar be_Ng = e(N_g)
scalar be_r2b = e(r2_b)
scalar be_F = e(F)
predict double be_xb, xb

xtreg y x1 x2, be wls
matrix b_be_wls = e(b)
matrix V_be_wls = e(V)
scalar be_wls_rss = e(rss)
scalar be_wls_mss = e(mss)
scalar be_wls_rmse = e(rmse)

* FE with non-nested clusters via nonest, and FE dfadj with robust & cluster VCE
xtreg y x1 x2, fe vce(cluster nonest_cl) nonest
matrix b_fe_ne = e(b)
matrix V_fe_ne = e(V)
scalar fe_ne_F = e(F)

xtreg y x1 x2, fe vce(robust) dfadj
matrix V_fe_rob_df = e(V)
scalar fe_rob_df_F = e(F)
scalar fe_rob_df_dfm = e(df_m)

xtreg y x1 x2, fe vce(cluster cl) dfadj
matrix V_fe_cl_df = e(V)
scalar fe_cl_df_F = e(F)
scalar fe_cl_df_dfm = e(df_m)

* Illegal xtreg option combinations must fail with r(198)
capture xtreg y x1 x2, fe theta
scalar rc_fe_theta = _rc
capture xtreg y x1 x2, be theta
scalar rc_be_theta = _rc
capture xtreg y x1 x2, re small
scalar rc_re_small = _rc
capture xtreg y x1 x2, re dfadj
scalar rc_re_dfadj = _rc
capture xtreg y x1 x2, be dfadj
scalar rc_be_dfadj = _rc
capture xtreg y x1 x2, be nonest
scalar rc_be_nonest = _rc
capture xtreg y x1 x2, fe fe
scalar rc_fe_dup = _rc
capture xtreg y x1 x2, re re
scalar rc_re_dup = _rc
capture xtreg y x1 x2, be be
scalar rc_be_dup = _rc

* Translation invariance of unbalanced `re sa` (`x1 + 1e4`, below Stata's collinearity cutoff)
gen double x1_sh = x1 + 10000
xtreg y x1_sh x2, re sa
matrix b_re_sa_sh = e(b)
scalar re_sa_sh_su = e(sigma_u)

* Degenerate within df (T_i == 1 everywhere -> r(2001)) and between df (N_g == 2 -> sigma_u == 0)
capture xtreg y x1 if t == 1, re
scalar rc_re_dfw0 = _rc
xtreg y x1 if id <= 2, re
scalar re_dfb0_su = e(sigma_u)
scalar re_dfb0_se = e(sigma_e)

* @OBSERVE
"#,
        m1_panel_preamble()
    );

    let case = DiffCase::new("crater_m1_xtreg_re_be_and_fe_nonest", script)
        .require_scalars([
            scalar_key::scalar("re_N"),
            scalar_key::scalar("re_Ng"),
            scalar_key::scalar("re_su"),
            scalar_key::scalar("re_se"),
            scalar_key::scalar("re_rho"),
            scalar_key::scalar("re_r2w"),
            scalar_key::scalar("re_r2b"),
            scalar_key::scalar("re_r2o"),
            scalar_key::scalar("re_chi2"),
            scalar_key::scalar("re_sa_su"),
            scalar_key::scalar("re_sa_se"),
            scalar_key::scalar("re_rob_chi2"),
            scalar_key::scalar("re_ti_su"),
            scalar_key::scalar("re_ti_se"),
            scalar_key::scalar("re_ti_sa_su"),
            scalar_key::scalar("be_dum_bx1"),
            scalar_key::scalar("be_dum_sex1"),
            scalar_key::scalar("be_dum_dfm"),
            scalar_key::scalar("be_dum_F"),
            scalar_key::scalar("be_N"),
            scalar_key::scalar("be_Ng"),
            scalar_key::scalar("be_r2b"),
            scalar_key::scalar("be_F"),
            scalar_key::scalar("be_wls_rss"),
            scalar_key::scalar("be_wls_mss"),
            scalar_key::scalar("be_wls_rmse"),
            scalar_key::scalar("fe_ne_F"),
            scalar_key::scalar("fe_rob_df_F"),
            scalar_key::scalar("fe_rob_df_dfm"),
            scalar_key::scalar("fe_cl_df_F"),
            scalar_key::scalar("fe_cl_df_dfm"),
            scalar_key::scalar("rc_fe_theta"),
            scalar_key::scalar("rc_be_theta"),
            scalar_key::scalar("rc_re_small"),
            scalar_key::scalar("rc_re_dfadj"),
            scalar_key::scalar("rc_be_dfadj"),
            scalar_key::scalar("rc_be_nonest"),
            scalar_key::scalar("rc_fe_dup"),
            scalar_key::scalar("rc_re_dup"),
            scalar_key::scalar("rc_be_dup"),
            scalar_key::scalar("re_sa_sh_su"),
            scalar_key::scalar("rc_re_dfw0"),
            scalar_key::scalar("re_dfb0_su"),
            scalar_key::scalar("re_dfb0_se"),
        ])
        .require_matrices([
            "b_re",
            "V_re",
            "b_re_sa",
            "V_re_rob",
            "V_re_cl",
            "b_re_ti",
            "V_re_ti",
            "b_re_ti_sa",
            "b_be",
            "V_be",
            "b_be_wls",
            "V_be_wls",
            "b_fe_ne",
            "V_fe_ne",
            "V_fe_rob_df",
            "V_fe_cl_df",
            "b_re_sa_sh",
        ])
        .compare_dataset(true)
        .tolerances(1e-8, 1e-7);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M1 xtreg RE/BE/FE nonest must match Stata/SE 19.5");
}

#[test]
fn crater_m1_ivreg_and_logistic() {
    let script = format!(
        r#"{}
* Legacy ivreg (2SLS small-sample) + robust cluster
ivreg y_iv x1 (xe = z1 z2)
matrix b_ivreg = e(b)
matrix V_ivreg = e(V)
scalar ivreg_N = e(N)
scalar ivreg_dfr = e(df_r)
scalar ivreg_F = e(F)
gen str16 ivreg_cmd = `"`e(cmd)'"' in 1
predict double iv_hat, xb

ivreg y_iv x1 (xe = z1 z2), robust cluster(cl)
matrix V_ivreg_cl = e(V)

* logistic (OR display, logit estimation) + coef option + predict
logistic y_bin x1 x2
matrix b_log = e(b)
matrix V_log = e(V)
scalar log_ll = e(ll)
scalar log_chi2 = e(chi2)
gen str16 log_cmd = `"`e(cmd)'"' in 1
predict double log_pr, pr

logistic y_bin x1 x2, coef robust cluster(cl)
matrix V_log_cl = e(V)

* @OBSERVE
"#,
        m1_panel_preamble()
    );

    let case = DiffCase::new("crater_m1_ivreg_and_logistic", script)
        .require_scalars([
            scalar_key::scalar("ivreg_N"),
            scalar_key::scalar("ivreg_dfr"),
            scalar_key::scalar("ivreg_F"),
            scalar_key::scalar("log_ll"),
            scalar_key::scalar("log_chi2"),
        ])
        .require_matrices([
            "b_ivreg",
            "V_ivreg",
            "V_ivreg_cl",
            "b_log",
            "V_log",
            "V_log_cl",
        ])
        .compare_dataset(true)
        .tolerances(1e-7, 1e-6);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M1 legacy ivreg and logistic must match Stata/SE 19.5");
}

#[test]
fn crater_m1_standalone_margins_nonlinear_and_panel() {
    let script = format!(
        r#"{}
* Standalone margins after logit, logistic, probit, poisson, glm (identity/logit/probit/log),
* offset/exposure, xtreg, ivregress, ivreg, plus r(table) t-vs-z parity & invalid predict() checks.
gen double expo = 1 + mod(_n, 5)
gen double off = 0.2 * sin(_n)

quietly regress y x1 x2
margins, dydx(*)
matrix m_reg_tbl = r(table)
capture margins, predict(pr)
scalar rc_reg_pr = _rc

quietly logit y_bin x1 x2
margins, dydx(*)
matrix m_logit_b = r(b)
matrix m_logit_V = r(V)
matrix m_logit_tbl = r(table)
margins, dydx(x1) predict(xb)
matrix m_logit_xb = r(b)
capture margins, predict(mu)
scalar rc_logit_mu = _rc

quietly logit y_bin x1 x2, offset(off)
margins
matrix m_logit_off_b = r(b)
margins, dydx(x1)
matrix m_logit_off_dydx = r(b)
matrix m_logit_off_V = r(V)
margins, atmeans
matrix m_logit_off_atm_b = r(b)
matrix m_logit_off_atm_V = r(V)
matrix m_logit_off_at = r(at)
local at_cn_lo : colnames m_logit_off_at
gen str64 at_cn_logit_off = `"`at_cn_lo'"' in 1
margins, dydx(x1) atmeans
matrix m_logit_off_dydx_atm = r(b)
margins, at(x1=0) atmeans
matrix m_logit_off_at0_atm = r(b)

quietly logistic y_bin x1 x2
margins, dydx(*)
matrix m_logistic_b = r(b)

quietly probit y_bin x1 x2
margins, dydx(*)
matrix m_probit_b = r(b)
matrix m_probit_V = r(V)

quietly probit y_bin x1 x2, offset(off)
margins, atmeans
matrix m_probit_off_atm_b = r(b)
matrix m_probit_off_atm_V = r(V)

quietly poisson y_cnt x1 x2
margins, dydx(*)
matrix m_pois_b = r(b)
matrix m_pois_V = r(V)
matrix m_pois_tbl = r(table)
capture margins, predict(pr)
scalar rc_pois_pr = _rc

quietly poisson y_cnt x1 x2, offset(off)
margins, atmeans
matrix m_pois_off_atm_b = r(b)
matrix m_pois_off_atm_V = r(V)

quietly poisson y_cnt x1 x2, exposure(expo)
margins
matrix m_pois_exp_m = r(b)
margins, atmeans
matrix m_pois_exp_atm = r(b)
margins, atmeans predict(xb)
matrix m_pois_exp_xb_atm = r(b)
margins, dydx(x1)
matrix m_pois_exp_dydx = r(b)
matrix m_pois_exp_V = r(V)
margins, dydx(x1) predict(ir)
matrix m_pois_exp_ir = r(b)
margins, predict(xb)
matrix m_pois_exp_xb = r(b)

quietly glm y_cnt x1 x2, family(poisson) link(log)
margins, dydx(*)
matrix m_glm_b = r(b)

quietly glm y_cnt x1 x2, family(poisson) link(log) offset(off)
margins, atmeans
matrix m_glm_off_atm_b = r(b)

quietly glm y x1 x2
margins, dydx(*)
matrix m_glm_id_b = r(b)
matrix m_glm_id_V = r(V)

quietly glm y_bin x1 x2, family(binomial) link(logit)
margins, dydx(*)
matrix m_glm_logit_b = r(b)
matrix m_glm_logit_V = r(V)

quietly glm y_bin x1 x2, family(binomial) link(probit)
margins, dydx(*)
matrix m_glm_probit_b = r(b)
matrix m_glm_probit_V = r(V)

quietly xtreg y x1 x2, fe
margins, dydx(*)
matrix m_xtfe_b = r(b)
matrix m_xtfe_V = r(V)
matrix m_xtfe_tbl = r(table)

quietly xtreg y x1 x2, re
margins, dydx(*)
matrix m_xtre_b = r(b)
matrix m_xtre_tbl = r(table)

quietly ivreg y_iv x1 (xe = z1 z2)
margins, dydx(*)
matrix m_iv_b = r(b)
matrix m_iv_V = r(V)
matrix m_iv_tbl = r(table)

quietly qreg y x1 x2
margins, dydx(x1)
matrix m_qreg_tbl = r(table)

* Offset variable also present as model covariate under `atmeans` (Fable M1-R3 forward fix)
quietly poisson y_cnt x1 off, offset(off)
margins, atmeans
matrix m_pois_covoff_b = r(b)
matrix m_pois_covoff_V = r(V)

* @OBSERVE
"#,
        m1_panel_preamble()
    );

    let case = DiffCase::new("crater_m1_standalone_margins_nonlinear_and_panel", script)
        .require_scalars([
            scalar_key::scalar("rc_reg_pr"),
            scalar_key::scalar("rc_logit_mu"),
            scalar_key::scalar("rc_pois_pr"),
        ])
        .require_matrices([
            "m_reg_tbl",
            "m_logit_b",
            "m_logit_V",
            "m_logit_tbl",
            "m_logit_xb",
            "m_logit_off_b",
            "m_logit_off_dydx",
            "m_logit_off_V",
            "m_logit_off_atm_b",
            "m_logit_off_atm_V",
            "m_logit_off_at",
            "m_logit_off_dydx_atm",
            "m_logit_off_at0_atm",
            "m_logistic_b",
            "m_probit_b",
            "m_probit_V",
            "m_probit_off_atm_b",
            "m_probit_off_atm_V",
            "m_pois_b",
            "m_pois_V",
            "m_pois_tbl",
            "m_pois_off_atm_b",
            "m_pois_off_atm_V",
            "m_pois_exp_m",
            "m_pois_exp_atm",
            "m_pois_exp_xb_atm",
            "m_pois_exp_dydx",
            "m_pois_exp_V",
            "m_pois_exp_ir",
            "m_pois_exp_xb",
            "m_glm_b",
            "m_glm_off_atm_b",
            "m_glm_id_b",
            "m_glm_id_V",
            "m_glm_logit_b",
            "m_glm_logit_V",
            "m_glm_probit_b",
            "m_glm_probit_V",
            "m_xtfe_b",
            "m_xtfe_V",
            "m_xtfe_tbl",
            "m_xtre_b",
            "m_xtre_tbl",
            "m_iv_b",
            "m_iv_V",
            "m_iv_tbl",
            "m_qreg_tbl",
            "m_pois_covoff_b",
            "m_pois_covoff_V",
        ])
        .compare_dataset(true)
        .tolerances(1e-7, 1e-6);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M1 standalone margins after nonlinear and panel models must match Stata/SE 19.5");
}
