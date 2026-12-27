//! Clean-room synthetic differential parity tests for Crater M2 estimation hardening:
//! `proportion`, `estat vif` / `vif`, `estat hettest` / `hettest`, `estat imtest`, `estat phtest`,
//! `estimates stats`, `lrtest`, `svyset` / `svy:` (`mean`, `total`, `proportion`, `regress`,
//! `logit`, `probit`, `poisson`, `subpop()`, `fpc()`), and weighted `margins`.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

use crate::common::{counted, script_scalars};

#[test]
fn crater_m2_proportion_estat_stats_and_lrtest() {
    let script = r#"
clear all
set obs 60
gen int grp = mod(_n - 1, 3) + 1
gen int ov = cond(_n <= 30, 1, 2)
gen int cl = ceil(_n / 6)
gen long fw = mod(_n, 3) + 1
gen double x1 = mod(7 * _n, 13) * 0.25 - 1.5
gen double x2 = 0.4 * x1 + mod(5 * _n, 11) * 0.30 - 1.0
gen double x3 = mod(3 * _n, 17) * 0.20 - 1.2
gen double y = 1.5 + 1.2 * x1 - 0.7 * x2 + 0.5 * x3 + (1.0 + 0.4 * abs(x1)) * sin(_n * 1.1)
gen byte ybin = (0.2 + 0.6 * x1 - 0.5 * x2 + 1.1 * sin(_n * 1.7)) > 0

* proportion (basic, over, cluster, fweight, level, and reject `missing`)
proportion grp
matrix pr_b = e(b)
matrix pr_V = e(V)
proportion grp, over(ov)
matrix pr_ov_b = e(b)
matrix pr_ov_V = e(V)
proportion grp, vce(cluster cl) level(90)
matrix pr_cl_b = e(b)
matrix pr_cl_V = e(V)
proportion grp [fw=fw]
matrix pr_fw_b = e(b)
matrix pr_fw_V = e(V)
capture proportion grp, missing
scalar rc_prop_mis = _rc

* OLS post-estimation: estat vif / vif, estat hettest / hettest, estat imtest
quietly regress y x1 x2 x3
estat vif
scalar vif1 = r(vif_1)
scalar vif2 = r(vif_2)
scalar vif3 = r(vif_3)
vif
scalar vif_a1 = r(vif_1)

estat hettest
scalar ht_c2 = r(chi2)
scalar ht_df = r(df)
scalar ht_p = r(p)
hettest
scalar ht2_c2 = r(chi2)

estat imtest
scalar im_ch = r(chi2_h)
scalar im_cs = r(chi2_s)
scalar im_ck = r(chi2_k)
scalar im_ct = r(chi2_t)
scalar im_pt = r(p_t)

estat ovtest
scalar ov_F = r(F)
scalar ov_df = r(df)
scalar ov_dfr = r(df_r)
scalar ov_p = r(p)
ovtest
scalar ov2_F = r(F)

* vsquish display option
quietly regress y x1 x2, vsquish
scalar vsq_N = e(N)

* estimates stats and lrtest on nested logit models
quietly logit ybin x1
estimates store m_small
quietly logit ybin x1 x2 x3
estimates store m_full
estimates stats m_small m_full
matrix est_S = r(S)
lrtest m_small m_full
scalar lr_c2 = r(chi2)
scalar lr_df = r(df)
scalar lr_p = r(p)

* stcox + estat phtest (global & detail)
gen double survt = 2.0 + _n * 0.4 + 0.3 * abs(x1)
gen byte died = mod(_n, 5) != 0
stset survt, failure(died)
quietly stcox x1 x2
estat phtest, detail
scalar ph_c2 = r(chi2)
scalar ph_df = r(df)
scalar ph_p = r(p)
matrix ph_mat = r(phtest)

* @OBSERVE
"#;

    let case = DiffCase::new("crater_m2_proportion_estat_stats_and_lrtest", script)
        .require_scalars(counted(26, script_scalars(script)))
        .require_matrices([
            "pr_b", "pr_V", "pr_ov_b", "pr_ov_V", "pr_cl_b", "pr_cl_V", "pr_fw_b", "pr_fw_V",
            "est_S", "ph_mat",
        ])
        .tolerances(1e-6, 1e-5);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M2 proportion, estat, estimates stats, and lrtest must match Stata/SE 19.5");
}

#[test]
fn crater_m2_svyset_svy_and_weighted_margins() {
    let script = r#"
clear all
set obs 40
gen int psu = ceil(_n / 2)
gen int strt = cond(_n <= 20, 1, 2)
gen double pw = 1.0 + mod(_n, 4) * 0.5
gen long fw = mod(_n, 3) + 1
gen double fpcv = 100
gen byte sub = _n > 6
gen double x1 = mod(5 * _n, 11) * 0.3 + 0.1 * _n
gen double x2 = mod(3 * _n, 7) * 0.25 - 0.5
gen double y = 1.5 + 0.8 * x1 - 0.4 * x2 + sin(_n * 0.9)
gen byte ybin = (0.3 * x1 - 0.5 * x2 + sin(_n)) > 0.6
gen int ycnt = round(exp(0.3 + 0.12 * x1 - 0.1 * x2))

* svyset & query
svyset psu [pw=pw], strata(strt)
scalar sv_stages = r(stages)
gen str16 sv_wtype = `"`r(wtype)'"' in 1
gen str16 sv_su1 = `"`r(su1)'"' in 1
gen str16 sv_st1 = `"`r(strata1)'"' in 1

* svy: mean, total, proportion, regress, logit, probit, poisson
svy: mean y x1
matrix svm_b = e(b)
matrix svm_V = e(V)
scalar svm_N = e(N)
scalar svm_dfr = e(df_r)
scalar svm_pop = e(N_pop)

svy: total y x1
matrix svt_b = e(b)
matrix svt_V = e(V)

svy: proportion ybin
matrix svp_b = e(b)
matrix svp_V = e(V)

* svy: tabulate (1-way and 2-way with Rao-Scott F)
gen int tab_a = mod(_n, 2) + 1
gen int tab_b = mod(_n, 3) + 1
svy: tab tab_a
matrix svtab1_b = e(b)
matrix svtab1_V = e(V)
matrix svtab1_obs = e(Obs)
svy: tab tab_a tab_b
matrix svtab2_b = e(b)
matrix svtab2_V = e(V)
scalar svtab2_F = e(F_Pear)
scalar svtab2_p = e(p_Pear)
scalar svtab2_df1 = e(df1_Pear)
scalar svtab2_df2 = e(df2_Pear)

svy: regress y x1 x2
matrix svr_b = e(b)
matrix svr_V = e(V)
scalar svr_F = e(F)
scalar svr_dfr = e(df_r)

* margins after svy: regress
margins
matrix svrm_b = r(b)
matrix svrm_V = r(V)

svy: logit ybin x1 x2
matrix svl_b = e(b)
matrix svl_V = e(V)

svy: probit ybin x1 x2
matrix svpr_b = e(b)
matrix svpr_V = e(V)

svy: poisson ycnt x1 x2
matrix svpo_b = e(b)
matrix svpo_V = e(V)

* svy with subpop() and fpc()
svy, subpop(sub): mean y
matrix svsub_b = e(b)
matrix svsub_V = e(V)
scalar svsub_N = e(N)
scalar svsub_Nsub = e(N_sub)
scalar svsub_Nsp = e(N_subpop)

svyset psu [pw=pw], strata(strt) fpc(fpcv)
svy: mean y
matrix svfpc_b = e(b)
matrix svfpc_V = e(V)

* Weighted margins (pweight, aweight, fweight, dydx, atmeans)
quietly regress y x1 x2 [pw=pw]
margins
matrix wmr_b = r(b)
matrix wmr_V = r(V)
scalar wmr_N = r(N)
margins, dydx(x1)
matrix wmrd_b = r(b)
matrix wmrd_V = r(V)

quietly regress y x1 x2 [aw=pw]
margins
matrix wma_b = r(b)
matrix wma_V = r(V)
scalar wma_N = r(N)

quietly regress y x1 x2 [fw=fw]
margins
matrix wmf_b = r(b)
matrix wmf_V = r(V)
scalar wmf_N = r(N)

quietly logit ybin x1 x2 [pw=pw]
margins
matrix wml_b = r(b)
matrix wml_V = r(V)
margins, dydx(x1)
matrix wmld_b = r(b)
matrix wmld_V = r(V)
margins, atmeans
matrix wmla_b = r(b)
matrix wmla_V = r(V)

* @OBSERVE
"#;

    let case = DiffCase::new("crater_m2_svyset_svy_and_weighted_margins", script)
        .require_scalars(counted(16, script_scalars(script)))
        .require_matrices([
            "svm_b",
            "svm_V",
            "svt_b",
            "svt_V",
            "svp_b",
            "svp_V",
            "svtab1_b",
            "svtab1_V",
            "svtab1_obs",
            "svtab2_b",
            "svtab2_V",
            "svr_b",
            "svr_V",
            "svrm_b",
            "svrm_V",
            "svl_b",
            "svl_V",
            "svpr_b",
            "svpr_V",
            "svpo_b",
            "svpo_V",
            "svsub_b",
            "svsub_V",
            "svfpc_b",
            "svfpc_V",
            "wmr_b",
            "wmr_V",
            "wmrd_b",
            "wmrd_V",
            "wma_b",
            "wma_V",
            "wmf_b",
            "wmf_V",
            "wml_b",
            "wml_V",
            "wmld_b",
            "wmld_V",
            "wmla_b",
            "wmla_V",
        ])
        .compare_dataset(true)
        .tolerances(1e-6, 1e-5);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M2 svyset, svy:, and weighted margins must match Stata/SE 19.5");
}

#[test]
fn crater_m2_r2_svy_estat_proportion_lrtest_margins_regressions() {
    let script = r#"
clear all
set obs 120
gen int strt = ceil(_n / 30)
gen int psu = ceil(_n / 5)
gen double pw = 1.0 + mod(_n, 4) * 0.5 + mod(_n, 7) * 0.1
gen double x1 = mod(5 * _n, 11) * 0.3 + 0.05 * _n
gen double x1b = 2 * x1 + 1
gen double x2 = mod(3 * _n, 7) * 0.25 - 0.5
gen double y = 1.5 + 0.8 * x1 - 0.4 * x2 + sin(_n * 0.9)
gen double aw = 0.5 + mod(_n * 13, 17) * 0.25
gen int g3 = mod(_n * 7, 3) + 1
gen byte d2 = (g3 == 2)
gen byte d3 = (g3 == 3)
gen byte grp2 = mod(_n, 2)
gen byte ybin = (y > 4.5)
gen byte ysep = (x1 > 3.5)

* 1. svy: regress collinearity (right-to-left omission matching Stata o.x1)
svyset psu [pw=pw], strata(strt)
svy: regress y x1 x1b x2
matrix svcol_b = e(b)
matrix svcol_V = e(V)
scalar svcol_F = e(F)
scalar svcol_r2 = e(r2)
scalar svcol_rank = e(rank)

* 2. test after svy: Korn-Graubard adjustment vs nosvyadjust
svy: regress y x1 x2
test x1 x2
scalar svt_F = r(F)
scalar svt_dfr = r(df_r)
scalar svt_p = r(p)
test x1 x2, nosvyadjust
scalar svtn_F = r(F)
scalar svtn_dfr = r(df_r)
scalar svtn_p = r(p)

* 3. svy: subpop() omitting empty strata + dof(#) + zero/neg weights + FPC bounds + separation
gen byte sub1 = (strt <= 2)
svy, subpop(sub1): mean y
matrix svsub0_b = e(b)
matrix svsub0_V = e(V)
scalar svsub0_N = e(N)
scalar svsub0_str = e(N_strata)
scalar svsub0_omit = e(N_strata_omit)
scalar svsub0_psu = e(N_psu)
scalar svsub0_dfr = e(df_r)
scalar svsub0_pop = e(N_pop)

svy, dof(11): mean y
scalar svdof_dfr = e(df_r)

svyset psu [pw=pw], strata(strt) dof(13)
svy: mean y
scalar svsetdof_dfr = e(df_r)

svyset psu [pw=pw], strata(strt)
capture svy: logit ysep x1
scalar svsep_rc = _rc

gen int a_miss = g3
replace a_miss = . in 1/5
svy: tabulate a_miss grp2, missing
matrix svtm_b = e(b)
matrix svtm_V = e(V)
scalar svtm_r = e(r)
scalar svtm_c = e(c)
scalar svtm_N = e(N)

svy: mean y, over(grp2)
matrix svov_b = e(b)
matrix svov_V = e(V)

gen double frac = x1 / 10.0
capture svy: proportion frac
scalar svprop_frac_rc = _rc
svy: proportion g3, percent
matrix svpp_b = e(b)
matrix svpp_tbl = r(table)

* Zero weight retention & negative weight rejection & FPC validation & singleunit(missing)
preserve
clear
set obs 20
gen int id = _n
gen int st = cond(_n <= 10, 1, 2)
gen int p = ceil(_n / 2)
gen double x = _n
gen double w0 = (id > 1)
svyset id [pw=w0]
svy: mean x
matrix svw0_b = e(b)
matrix svw0_V = e(V)
scalar svw0_N = e(N)
scalar svw0_dfr = e(df_r)

gen double wneg = cond(id == 1, -1, 1)
svyset id [pw=wneg]
capture svy: mean x
scalar svwneg_rc = _rc

gen double fpc_lt = 2
svyset p, strata(st) fpc(fpc_lt)
capture svy: mean x
scalar svfpc_lt_rc = _rc

gen double fpc_vary = cond(_n == 1, 100, 200)
svyset p, strata(st) fpc(fpc_vary)
capture svy: mean x
scalar svfpc_vary_rc = _rc

gen int st_sing = cond(_n == 1, 1, 2)
svyset id, strata(st_sing) singleunit(missing)
svy: mean x
matrix svsm_V = e(V)
restore

* 4. proportion: fractional cluster IDs, aweight rejection, noninteger rejection, percent r(table)
gen double fcl = floor((_n - 1) / 10) / 10.0
proportion g3, vce(cluster fcl) percent
matrix prf_b = e(b)
matrix prf_V = e(V)
matrix prf_tbl = r(table)
scalar prf_ncl = e(N_clust)
capture proportion g3 [aw=aw]
scalar pr_aw_rc = _rc
capture proportion frac
scalar pr_frac_rc = _rc
proportion g3, citype(wald)
matrix prw_tbl = r(table)

* 5. lrtest sample/robust guards and force override
quietly logit ybin x1 if _n <= 80
estimates store lr_a
quietly logit ybin x1 x2 if _n <= 100
estimates store lr_b
capture lrtest lr_a lr_b
scalar lr_diffn_rc = _rc
lrtest lr_a lr_b, force
scalar lr_force_c2 = r(chi2)
quietly logit ybin x1, vce(robust)
estimates store lr_r1
quietly logit ybin x1 x2, vce(robust)
estimates store lr_r2
capture lrtest lr_r1 lr_r2
scalar lr_rob_rc = _rc

* 6. Weighted estat vif / hettest / ovtest, uncentered vif, imtest on dummies, robust guard
quietly regress y x1 x2 [aw=aw]
estat hettest
scalar eh_aw_c2 = r(chi2)
scalar eh_aw_p = r(p)
estat ovtest
scalar eo_aw_F = r(F)
scalar eo_aw_p = r(p)
estat vif
scalar ev_aw_1 = r(vif_1)
scalar ev_aw_2 = r(vif_2)

quietly regress y x1 x2 i.g3
estat vif, uncentered
scalar evu_1 = r(vif_1)
scalar evu_2 = r(vif_2)
scalar evu_3 = r(vif_3)

quietly regress y x1 d2 d3
estat imtest
scalar im_c2t = r(chi2_t)
scalar im_dft = r(df_t)
scalar im_pt = r(p_t)

quietly regress y x1, vce(robust)
capture estat hettest
scalar eh_rob_rc = _rc
capture estat ovtest
scalar eo_rob_rc = _rc

* 7. margins after svy (t-dist with e(df_r)) and margins, noweights
svyset psu [pw=pw], strata(strt)
quietly svy: regress y x1 x2
margins, dydx(x1)
matrix msvy_b = r(b)
matrix msvy_V = r(V)
matrix msvy_tbl = r(table)

quietly regress y x1 x2 [pw=pw]
margins, noweights
matrix mnw_b = r(b)
matrix mnw_V = r(V)

* 8. estat phtest, km and rank with tied failure times
preserve
clear
set obs 40
gen double t = 1 + mod(_n * 7, 15) + 0.5 * mod(_n, 3)
gen byte d = mod(_n, 3) != 0
gen double x = mod(_n * 5, 11) * 0.2
stset t, failure(d)
quietly stcox x
estat phtest, km
scalar ph_km_c2 = r(chi2)
scalar ph_km_p = r(p)
estat phtest, rank
scalar ph_rk_c2 = r(chi2)
scalar ph_rk_p = r(p)
restore

* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m2_r2_svy_estat_proportion_lrtest_margins_regressions",
        script,
    )
    .require_scalars(counted(51, script_scalars(script)))
    .require_matrices([
        "svcol_b", "svcol_V", "svsub0_b", "svsub0_V", "svtm_b", "svtm_V", "svov_b", "svov_V",
        "svpp_b", "svpp_tbl", "svw0_b", "svw0_V", "svsm_V", "prf_b", "prf_V", "prf_tbl", "prw_tbl",
        "msvy_b", "msvy_V", "msvy_tbl", "mnw_b", "mnw_V",
    ])
    .tolerances(1e-6, 1e-5);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M2 R2 svy, estat, proportion, lrtest, and margins regressions must match Stata/SE 19.5",
    );
}

#[test]
fn crater_m2_r2_estimation_fail_closed_guards() {
    use rustata_kernel::session::StataSession;

    let tmp = tempfile::tempdir().expect("tempdir");
    let mut s = StataSession::new(tmp.path());
    s.run_script(
        r#"
clear
set obs 20
gen int strt = ceil(_n / 10)
gen int psu = ceil(_n / 2)
gen int ssu = _n
gen double pw = 1 + mod(_n, 3)
gen double fpc1 = 40
gen double fpc2 = 10
gen int post = mod(_n, 2) + 1
gen double postw = 50
gen double x = _n
gen double y = 1 + 0.5 * x + mod(_n, 3)
gen int g = mod(_n, 2)
"#,
    )
    .expect("setup");

    // Multi-stage svyset and poststrata/postweight fail closed with r(199).
    let err = s
        .eval("svyset psu [pw=pw], strata(strt) fpc(fpc1) || ssu, fpc(fpc2)")
        .expect_err("multi-stage svyset must fail closed");
    assert_eq!(err.rc(), 199);

    let err = s
        .eval("svyset psu [pw=pw], strata(strt) poststrata(post) postweight(postw)")
        .expect_err("svyset poststrata must fail closed");
    assert_eq!(err.rc(), 199);

    // svy: tabulate unsupported lr/wald/llwald fail closed with r(199).
    s.eval("svyset psu [pw=pw], strata(strt)")
        .expect("valid svyset");
    for opt in ["lr", "wald", "llwald"] {
        let err = s
            .eval(&format!("svy: tabulate g post, {opt}"))
            .expect_err("unsupported svy: tab test must fail closed");
        assert_eq!(err.rc(), 199, "svy: tabulate, {opt}");
    }

    // estimates stats, all fails closed with r(199).
    s.eval("quietly regress y x").expect("reg");
    s.eval("estimates store m1").expect("store");
    let err = s
        .eval("estimates stats, all")
        .expect_err("estimates stats, all must fail closed");
    assert_eq!(err.rc(), 199);

    // estat hettest, mtest fails closed with r(199).
    let err = s
        .eval("estat hettest, mtest")
        .expect_err("estat hettest, mtest must fail closed");
    assert_eq!(err.rc(), 199);

    // estat ovtest, rhs with interaction term fails closed with r(199).
    s.eval("quietly regress y x c.x#c.g").expect("reg int");
    let err = s
        .eval("estat ovtest, rhs")
        .expect_err("estat ovtest, rhs with interactions must fail closed");
    assert_eq!(err.rc(), 199);
}

#[test]
fn crater_m2_r3_svy_estat_phtest_proportion_margins_regressions() {
    let script = r#"
clear all
set obs 90
gen int strt = ceil(_n / 30)
gen int psu = ceil(_n / 5)
gen double pw = 1.0 + mod(_n, 4) * 0.5 + mod(_n, 5) * 0.15
gen int g = 1 + (_n > 15) + (_n > 45)
gen byte d1 = (g == 1)
gen byte d2 = (g == 2)
gen byte d3 = (g == 3)
gen double x1 = mod(7 * _n, 13) * 0.3 + 0.04 * _n
gen double x2 = mod(5 * _n, 11) * 0.2 - 0.6
gen double x1_dup = x1
gen double x_lc = 2 * x1 - 3 * x2
gen double bigx = x1 + 100000000
gen double xs = x1 / 10000
gen double y = 1.2 + 0.7 * x1 - 0.35 * x2 + sin(_n * 0.8) + 0.25 * g
gen byte ybin = (0.35 * x1 - 0.45 * x2 + cos(_n)) > 1.1
gen str3 sval = cond(d1, "aa", "bb")
gen int gneg = g - 2

* 1. svy collinearity omission matches plain regress/GLM (dummy trap, ibn, duplicate, rescaled, shifted)
svyset psu [pw=pw], strata(strt)
svy: regress y d1 d2 d3
matrix svy_reg_trap_b = e(b)
svy: regress y ibn.g
matrix svy_reg_ibn_b = e(b)
svy: regress y x1 x1_dup x2
matrix svy_reg_dup_b = e(b)
svy: regress y x1 x2 x_lc
matrix svy_reg_lc_b = e(b)
svy: regress y bigx x2
scalar svy_bigx_b = _b[bigx]
scalar svy_bigx_cons = _b[_cons]
svy: logit ybin d1 d2 d3
matrix svy_log_trap_b = e(b)
svy: logit ybin x1 x1_dup x2
matrix svy_log_dup_b = e(b)
svy: logit ybin xs
scalar svy_log_xs_b = _b[xs]
scalar svy_log_xs_se = _se[xs]
svy: probit ybin xs
scalar svy_prb_xs_b = _b[xs]
scalar svy_prb_xs_se = _se[xs]
svy: poisson g x1 x1_dup
matrix svy_poi_dup_b = e(b)

* 2. svy: tabulate with empty cell + svy dof(1) + test, df()
gen byte a_emp = (g == 1)
gen byte b_emp = (g == 3)
replace a_emp = 1 if b_emp == 1
svy: tabulate a_emp b_emp
scalar svytab_emp_F = e(F_Pear)
scalar svytab_emp_p = e(p_Pear)
scalar svytab_emp_df1 = e(df1_Pear)
scalar svytab_emp_df2 = e(df2_Pear)

svy, dof(1): regress y x1 x2
scalar svy_dof1_F = e(F)
scalar svy_dof1_p = e(p)
test x1 x2
scalar svy_dof1_t_dfr = r(df_r)
scalar svy_dof1_t_F = r(F)
svy: regress y x1 x2
test x1 x2, df(10)
scalar svy_df10_dfr = r(df_r)
scalar svy_df10_F = r(F)
scalar svy_df10_p = r(p)

* 3. svyset validation preserves prior design + FPC certainty singleton + string/negative guards
capture svyset psu [pw=nonexistent_w]
scalar rc_svy_badw = _rc
svy: mean x1
scalar svy_kept_psu = e(N_psu)
scalar svy_kept_str = e(N_strata)
capture svy: proportion sval
scalar rc_svy_prop_str = _rc
capture svy: mean x1, over(sval)
scalar rc_svy_over_str = _rc
capture svy: mean x1, over(gneg)
scalar rc_svy_over_neg = _rc

preserve
clear
set obs 30
gen double x = _n
gen double w = mod(_n, 3) + 1
gen int st = (_n > 1)
gen double pop = cond(st, 60, 1)
svyset _n [pw=w], strata(st) fpc(pop)
svy: mean x
scalar fpc_cnt_N = e(N)
scalar fpc_cnt_dfr = e(df_r)
scalar fpc_cnt_se = _se[x]
replace pop = cond(st, 0.4, 1)
svy: mean x
scalar fpc_rate_se = _se[x]
restore

* 4. estat imtest after vce(robust) (allowed), after weights (r(101)), vif/ovtest noconstant (r(301)),
*    ovtest after [pw], hettest missing aux var & iid+fstat, fractional [iw]
quietly regress y x1 x2, vce(robust)
estat imtest
scalar im_rob_h = r(chi2_h)
scalar im_rob_dfh = r(df_h)
scalar im_rob_t = r(chi2_t)
estat imtest, white
scalar imw_rob_h = r(chi2_h)
scalar imw_rob_c2 = r(chi2)
scalar imw_rob_df = r(df)
scalar imw_rob_p = r(p)

quietly regress y x1 x2 [aw=pw]
capture estat imtest
scalar rc_im_aw = _rc
quietly regress y x1 x2, noconstant
capture estat vif
scalar rc_vif_nc = _rc
capture estat ovtest
scalar rc_ov_nc = _rc

quietly regress y x1 x2 [pw=pw]
estat ovtest
scalar ov_pw_F = r(F)
scalar ov_pw_p = r(p)

quietly regress y x1 x2 [iw=pw]
estat hettest
scalar ht_iw_c2 = r(chi2)
estat hettest, iid
scalar htiid_iw_c2 = r(chi2)
estat hettest, fstat
scalar htf_iw_F = r(F)
scalar htf_iw_p = r(p)
scalar htf_iw_dfm = r(df_m)
scalar htf_iw_dfr = r(df_r)
estat ovtest
scalar ov_iw_F = r(F)
scalar ov_iw_dfr = r(df_r)

* Fractional iweight summing to exact integer in IEEE-754 (0.4 + mod(_n,5)*0.37)
gen double wf_exact = 0.4 + mod(_n, 5) * 0.37
quietly regress y x1 x2 [iw=wf_exact]
scalar reg_wfe_N = e(N)
estat hettest, fstat
scalar htf_wfe_F = r(F)
scalar htf_wfe_dfr = r(df_r)

gen double aux_m = cos(x1)
replace aux_m = . in 3/5
quietly regress y x1 x2
estat hettest aux_m
scalar ht_miss_c2 = r(chi2)
scalar ht_miss_df = r(df)
estat hettest aux_m, rhs
scalar ht_vrhs_c2 = r(chi2)
scalar ht_vrhs_df = r(df)
estat hettest, iid fstat
scalar ht_both_c2 = r(chi2)
scalar ht_both_F = r(F)

* 5. stcox strata & efron estat phtest
preserve
clear
set obs 60
gen double x = sin(_n) + (_n > 30)
gen double z = cos(_n * 1.2)
gen int grp = (_n > 30)
gen t = mod(7 * _n, 11) + 1
gen d = (mod(_n, 5) != 0)
stset t, failure(d)
stcox x z, strata(grp)
estat phtest
scalar ph_str_c2 = r(chi2)
scalar ph_str_p = r(p)
stcox x z, efron
estat phtest
scalar ph_efr_c2 = r(chi2)
scalar ph_efr_p = r(p)
restore

* 6. lrtest across different depvars -> r(498)
quietly regress y x1
estimates store lr_a
quietly regress x2 x1
estimates store lr_b
capture lrtest lr_a lr_b
scalar rc_lr_depvar = _rc

* 7. proportion [iw], constant SE=0, string/negative guards
gen byte con1 = 1
gen int w_int = mod(_n, 3) + 1
proportion con1
matrix pt_con = r(table)
scalar prop_con_se = pt_con[2, 1]
scalar prop_con_ll = pt_con[5, 1]
proportion d1 [fw=w_int]
scalar prop_fw_N = e(N)
matrix prop_fw_nmat = e(_N)
scalar prop_fw_obs1 = prop_fw_nmat[1, 1]
proportion d1 [iw=w_int]
scalar prop_iw_N = e(N)
scalar prop_iw_dfr = e(df_r)
matrix prop_iw_nmat = e(_N)
scalar prop_iw_obs1 = prop_iw_nmat[1, 1]
proportion d1 [iw=pw]
scalar prop_iwf_N = e(N)
scalar prop_iwf_dfr = e(df_r)
matrix prop_iwf_nmat = e(_N)
scalar prop_iwf_obs1 = prop_iwf_nmat[1, 1]
capture proportion sval
scalar rc_prop_str = _rc
capture proportion d1, over(sval)
scalar rc_prop_ostr = _rc
capture proportion d1, over(gneg)
scalar rc_prop_oneg = _rc

* 8. margins with zero weights & noesample
gen double wz = w_int
quietly regress y x1 [fw=wz]
replace wz = 0 if d1
margins
scalar mg_fw0_N = r(N)
matrix mg_fw0_b = r(b)
replace wz = w_int
quietly regress y x1 [aw=wz]
replace wz = 0 if d1
margins
scalar mg_aw0_N = r(N)
matrix mg_aw0_b = r(b)
quietly regress y x1 [aw=wz]
margins, noesample
scalar mg_noes_N = r(N)
matrix mg_noes_b = r(b)
quietly regress y x1 [pw=wz]
margins, noesample
scalar mg_pwnoes_N = r(N)
matrix mg_pwnoes_b = r(b)

* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m2_r3_svy_estat_phtest_proportion_margins_regressions",
        script,
    )
    .require_scalars(counted(78, script_scalars(script)))
    .require_matrices([
        "svy_reg_trap_b",
        "svy_reg_ibn_b",
        "svy_reg_dup_b",
        "svy_reg_lc_b",
        "svy_log_trap_b",
        "svy_log_dup_b",
        "svy_poi_dup_b",
        "mg_fw0_b",
        "mg_aw0_b",
        "mg_noes_b",
        "mg_pwnoes_b",
    ])
    .tolerances(2e-5, 2e-5);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M2 R3 svy/estat/phtest/proportion/margins regressions must match Stata/SE 19.5");
}
