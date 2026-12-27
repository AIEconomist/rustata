//! Clean-room synthetic differential parity tests:
//! 1. `estimates replay` (`namelist` / `.` / `_all` / wildcards / `noheader` / forwarded display
//!    options / active-estimation, `e(sample)`, `test, accumulate` & `c(changed)` preservation /
//!    stored-slot replay updates / error contracts).
//! 2. Standalone `margins` after `xtgls` (`panels(iid|hetero|correlated)`, `corr(ind|ar1|psar1)`,
//!    `igls`, `nmk`, `[aw]`, `noweights`, `L.`, `noconstant`, `dydx`/`eyex`/`eydx`/`dyex`,
//!    `predict(xb|stdp|pr)`, `vce(unconditional)`, `pwcompare`, `contrast`, `post`).
//! 3. `mixed`/`xtmixed`/`melogit`/`mepoisson`/`xtmelogit` global option placement (`level()`,
//!    `or`, `irr`, `vce()`, `intpoints()`) on fixed and intermediate `||` segments + replay
//!    contracts, plus `sureg`/`reg3` colon-named equations, parenthesized RHS, `nodfk`/`nosmall`/
//!    `nocorr`, and `r(table)`/`r(level)` replay parity.

use std::sync::{Mutex, MutexGuard};

use rustata_stata_test::{DiffCase, GoldenStore, live_engine_lock, run_case_from_env, scalar_key};

static ENGINE_LOCK: Mutex<()> = Mutex::new(());

fn engine_lock() -> Option<MutexGuard<'static, ()>> {
    live_engine_lock(&ENGINE_LOCK)
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("wave2c_m6 parity failed for {}: {e:?}", case.case_id));
}

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

fn matrices(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| (*n).to_string()).collect()
}

#[test]
fn wave2c_m6_estimates_replay_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 4201
set obs 100
gen int id = ceil(_n / 10)
bysort id: gen int t = _n
xtset id t
gen double x1 = rnormal()
gen double x2 = rnormal()
gen double z1 = rnormal()
gen byte g = mod(_n, 3)
gen double w = 1 + abs(x1)
gen double y1 = 1.5 + 0.6*x1 - 0.4*x2 + 0.3*(g==2) + 0.9*sin(id) + rnormal()
gen double y2 = 2.0 - 0.3*x1 + 0.5*x2 + rnormal()
gen byte yb = (0.5*x1 + 1.1*sin(id) + rnormal() > 0)
gen int yc = floor(exp(0.3 + 0.25*x1) + runiform()*2)

* 1. Empty store & no active estimation error contracts + r() clearing on empty _all
quietly summarize x1
capture estimates replay
scalar rc_empty_noarg = _rc
capture estimates replay .
scalar rc_empty_dot = _rc
capture estimates replay *
scalar rc_empty_star = _rc
capture estimates replay m1
scalar rc_empty_m1 = _rc
capture estimates r
scalar rc_empty_abbr_r = _rc
capture estimates re
scalar rc_empty_abbr_re = _rc
capture estimates replay _all
scalar rc_empty_all = _rc
scalar rmean_after_empty_all = missing(r(mean))

* 2. Store diverse estimators
quietly regress y1 x1 i.g
estimates store m_ols, title("OLS with factor")
quietly logit yb x1 x2
estimates store m_log
quietly poisson yc x1
estimates store m_pois
quietly anova y1 g
estimates store m_an
quietly sureg (eq1: y1 x1) (eq2: y2 x2)
estimates store m_sur
quietly xtgls y1 x1 x2, panels(hetero)
estimates store m_gls
quietly mixed y1 x1 || id:
estimates store m_mx
quietly melogit yb x1 || id:
estimates store m_mel
quietly ivregress 2sls y1 x1 (x2 = z1)
estimates store m_iv
quietly svyset [pw=w]
quietly svy: regress y1 x1
estimates store m_svy

* Active estimation (not stored) + active test accumulate state
quietly regress y1 x1 x2
matrix B_active0 = e(b)
scalar N_active0 = e(N)
quietly test x1 = 0

* 3. Replay stored models while preserving active e(), test accumulate, and r() from replayed model
estimates replay m_ols
matrix T_ols = r(table)
scalar lvl_ols = r(level)
scalar pres_ols = (e(N) == N_active0 & "`e(cmd)'" == "regress" & "`e(_estimates_name)'" == "" & mreldif(e(b), B_active0) == 0)

estimates replay m_ols, level(90)
matrix T_ols90 = r(table)
scalar lvl_ols90 = r(level)

estimates replay m_ols, eform(exp)
matrix T_ols_ef = r(table)

estimates replay m_log, or
matrix T_log_or = r(table)
scalar lvl_log_or = r(level)

estimates replay m_pois, irr level(90)
matrix T_pois_irr = r(table)
scalar lvl_pois_irr = r(level)

estimates replay m_mel, or level(90)
matrix T_mel_or = r(table)
scalar lvl_mel_or = r(level)

estimates replay m_mx, level(90)
scalar lvl_mx90 = r(level)

capture estimates replay m_gls, level(90)
scalar rc_gls90 = _rc

estimates replay m_iv, level(90)
matrix T_iv90 = r(table)
scalar lvl_iv90 = r(level)

estimates replay m_svy, level(90)
matrix T_svy90 = r(table)
scalar lvl_svy90 = r(level)

* `noheader` consumed by estimates replay so `anova` succeeds even though `anova, noheader` is r(198)
capture estimates replay m_an, noheader
scalar rc_an_noh = _rc
capture estimates replay m_an, noh
scalar rc_an_noh_abbr = _rc
capture estimates replay m_an, level(90)
scalar rc_an_lvl = _rc

* `sureg, corr` replay updates stored slot m_sur while keeping active untouched
estimates replay m_sur, corr level(90)
scalar active_bp_after_sur = missing(e(chi2_bp))
scalar lvl_sur90 = r(level)

* Abbreviations, wildcards, multiple names, active `.` & noarg
capture est r m_ols
scalar rc_abbr_r = _rc
est rep m_ols m_log
matrix T_pair_last = r(table)
estimates replay m_o*
scalar cols_wild = colsof(r(table))
estimates replay _all
scalar cols_all = colsof(r(table))
estimates replay .
matrix T_dot = r(table)
estimates replay
matrix T_noarg = r(table)

* `notable`, `coeflegend`, `cformat()`
estimates replay m_ols, notable
capture confirm matrix r(table)
scalar rc_notable_tbl = _rc
estimates replay m_ols, coeflegend
scalar cols_coefl = colsof(r(table))
estimates replay m_ols, cformat(%9.3f)
scalar cols_cfmt = colsof(r(table))

* Verify `test ..., accumulate` survived every stored replay above
test x2 = 0, accumulate
scalar df_accum = r(df)
scalar F_accum = r(F)

* Verify error cases leave active estimation intact
capture estimates replay m_ols, or
scalar rc_ols_or = _rc
capture estimates replay m_ols, eform
scalar rc_ols_bare_ef = _rc
capture estimates replay m_ols, level(5)
scalar rc_bad_lvl = _rc
capture estimates replay m_ols, bogusopt
scalar rc_bogus = _rc
capture estimates replay m_ols nope
scalar rc_partial_nope = _rc
capture estimates replay z*
scalar rc_nomatch = _rc
scalar pres_after_errs = ("`e(cmd)'" == "regress" & mreldif(e(b), B_active0) == 0)

* Verify stored m_sur retained `e(chi2_bp)` from `estimates replay m_sur, corr`
estimates restore m_sur
scalar sur_bp_persisted = e(chi2_bp)

* Replay stored m_ols after dropping `_est_m_ols` and after `ereturn clear`
drop _est_m_ols
ereturn clear
capture estimates replay m_ols
scalar rc_after_clear = _rc
scalar empty_after_clear = ("`e(cmd)'" == "")
scalar cols_after_clear = colsof(r(table))
capture estimates replay
scalar rc_noarg_after_clear = _rc

* Unknown custom e(cmd) fails with r(199)
program define my_m6_unknown_est, eclass
    matrix b = (1, 2)
    matrix colnames b = x1 _cons
    matrix V = (0.1, 0 \ 0, 0.2)
    matrix colnames V = x1 _cons
    matrix rownames V = x1 _cons
    ereturn post b V
    ereturn local cmd "my_nonexistent_m6_cmd"
end
my_m6_unknown_est
estimates store m_unk
quietly regress y1 x1
capture estimates replay m_unk
scalar rc_unk_cmd = _rc
scalar pres_after_unk = ("`e(cmd)'" == "regress")

* Self-audit edge cases: stcox/nohr, glm/logit/poisson eform, mlogit/ologit/xtreg r(table), pca/factor
gen double st_t = exp(0.5 + 0.2*x1 + 0.3*x2 + 0.8*rnormal())
gen byte st_d = (mod(_n, 5) != 0)
quietly stset st_t, failure(st_d)
quietly stcox x1 x2
estimates store m_st
estimates replay m_st
matrix T_st_hr = r(table)
estimates replay m_st, nohr
matrix T_st_nohr = r(table)

quietly glm yb x1 x2, family(binomial) link(logit)
estimates store m_glm
estimates replay m_glm, eform
matrix T_glm_ef = r(table)
capture estimates replay m_glm, eform(OR)
scalar rc_glm_ef_arg = _rc

capture estimates replay m_log, eform
scalar rc_log_ef = _rc
capture estimates replay m_log, eform(OR)
scalar rc_log_ef_arg = _rc

gen byte yo = 1 + mod(_n + (x1 > 0), 3)
quietly mlogit yo x1 x2
estimates store m_mlog
estimates replay m_mlog, rrr
matrix T_mlog_rrr = r(table)
scalar ke_mlog = r(k_eform)

quietly ologit yo x1 x2
estimates store m_olog
estimates replay m_olog, or
matrix T_olog_or = r(table)

quietly xtreg y1 x1 x2, fe
estimates store m_xtfe
estimates replay m_xtfe, level(90)
matrix T_xtfe90 = r(table)

quietly pca x1 x2 y1
estimates store m_pca
capture estimates replay m_pca, level(90)
scalar rc_pca90 = _rc

quietly factor x1 x2 y1
estimates store m_fac
capture estimates replay m_fac
scalar rc_fac = _rc
capture estimates replay m_fac, level(90)
scalar rc_fac90 = _rc

* Fable R1 P1 closure: proportion / svy: proportion logit & wald/percent CIs, tobit /var log-CI, xtreg mle sigma + _diparm2:rho
proportion g
matrix F_prop = r(table)
estimates store m_prop
quietly regress y1 x1
estimates replay m_prop
matrix T_prop = r(table)
scalar diff_prop_fit_rep = mreldif(F_prop, T_prop)
estimates replay m_prop, citype(wald)
matrix T_prop_wald = r(table)
estimates replay m_prop, percent
matrix T_prop_pct = r(table)
estimates replay m_prop, level(90)
matrix T_prop90 = r(table)

svy: proportion g
matrix F_sprop = r(table)
estimates store m_sprop
quietly regress y1 x1
estimates replay m_sprop
matrix T_sprop = r(table)
scalar diff_sprop_fit_rep = mreldif(F_sprop, T_sprop)

gen double ycen = max(y1, 0.5)
tobit ycen x1, ll(0.5)
estimates store m_tb
quietly regress y1 x1
estimates replay m_tb
matrix T_tb = r(table)
estimates replay m_tb, level(90)
matrix T_tb90 = r(table)

gen double y_re = 1 + 0.6*x1 + 0.9*sin(id) + 0.5*rnormal()
xtreg y_re x1, mle
estimates store m_xm
quietly regress y1 x1
estimates replay m_xm
matrix T_xm = r(table)
scalar ke_xm = r(k_eform)
estimates replay m_xm, level(90)
matrix T_xm90 = r(table)

* R1 P2 quick wins in estimates replay
capture estimates replay "m_ols"
scalar rc_quoted_name = _rc
capture estimates replay m_log, coef
scalar rc_logit_coef = _rc
capture estimates replay m_ols, level(90) level(95)
scalar rc_dup_lvl = _rc
capture estimates replay m_log m_ols, or
scalar rc_mid_fail = _rc
capture confirm matrix r(table)
scalar rc_mid_fail_tbl = _rc
"#;

    let case = DiffCase::new("wave2c_m6_estimates_replay_parity", script)
        .require_scalars(scalars(&[
            "rc_empty_noarg",
            "rc_empty_dot",
            "rc_empty_star",
            "rc_empty_m1",
            "rc_empty_abbr_r",
            "rc_empty_abbr_re",
            "rc_empty_all",
            "rmean_after_empty_all",
            "lvl_ols",
            "pres_ols",
            "lvl_ols90",
            "lvl_log_or",
            "lvl_pois_irr",
            "lvl_mel_or",
            "lvl_mx90",
            "rc_gls90",
            "lvl_iv90",
            "lvl_svy90",
            "rc_an_noh",
            "rc_an_noh_abbr",
            "rc_an_lvl",
            "active_bp_after_sur",
            "lvl_sur90",
            "rc_abbr_r",
            "cols_wild",
            "cols_all",
            "rc_notable_tbl",
            "cols_coefl",
            "cols_cfmt",
            "df_accum",
            "F_accum",
            "rc_ols_or",
            "rc_ols_bare_ef",
            "rc_bad_lvl",
            "rc_bogus",
            "rc_partial_nope",
            "rc_nomatch",
            "pres_after_errs",
            "sur_bp_persisted",
            "rc_after_clear",
            "empty_after_clear",
            "cols_after_clear",
            "rc_noarg_after_clear",
            "rc_unk_cmd",
            "pres_after_unk",
            "rc_glm_ef_arg",
            "rc_log_ef",
            "rc_log_ef_arg",
            "ke_mlog",
            "rc_pca90",
            "rc_fac",
            "rc_fac90",
            "diff_prop_fit_rep",
            "diff_sprop_fit_rep",
            "ke_xm",
            "rc_quoted_name",
            "rc_logit_coef",
            "rc_dup_lvl",
            "rc_mid_fail",
            "rc_mid_fail_tbl",
        ]))
        .require_matrices(matrices(&[
            "T_ols",
            "T_ols90",
            "T_ols_ef",
            "T_log_or",
            "T_pois_irr",
            "T_mel_or",
            "T_iv90",
            "T_svy90",
            "T_pair_last",
            "T_dot",
            "T_noarg",
            "T_st_hr",
            "T_st_nohr",
            "T_glm_ef",
            "T_mlog_rrr",
            "T_olog_or",
            "T_xtfe90",
            "T_prop",
            "T_prop_wald",
            "T_prop_pct",
            "T_prop90",
            "T_sprop",
            "T_tb",
            "T_tb90",
            "T_xm",
            "T_xm90",
        ]))
        .tolerances(5e-4, 5e-4);
    run(&case);
}

#[test]
fn wave2c_m6_margins_xtgls_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 7711
set obs 120
gen int id = ceil(_n / 12)
bysort id: gen int t = _n
xtset id t
gen double x1 = rnormal()
gen double x2 = rnormal()
gen byte g = mod(_n, 3)
gen double w = 1 + abs(x1)
gen double y_pos = 12.0 + 0.8*x1 - 0.4*x2 + 0.6*(g==1) - 0.3*(g==2) + 0.35*x1*(g==2) + rnormal()
gen double y_mix = -0.3 + 2.0*x1 + 0.4*(g==2) + rnormal()

* 1. Basic xtgls + core margins forms
xtgls y_pos c.x1##i.g x2
margins
matrix B_m0 = r(b)
matrix V_m0 = r(V)
scalar meta_m0 = ("`r(predict_label)'" == "Fitted values" & missing(r(df_r)) & r(N) == 120)

margins g
matrix B_mg = r(b)
matrix V_mg = r(V)

margins, dydx(*)
matrix B_dy = r(b)
matrix V_dy = r(V)

margins, dydx(x1) at(g=(0 1 2))
matrix B_at = r(b)
matrix V_at = r(V)

margins, atmeans
matrix B_am = r(b)
matrix V_am = r(V)

margins, over(g)
matrix B_ov = r(b)
matrix V_ov = r(V)

margins g, pwcompare
matrix B_pw = r(b_vs)
matrix V_pw = r(V_vs)

margins r.g
matrix B_ct = r(b)
matrix V_ct = r(V)

margins, predict(xb)
matrix B_xb = r(b)
matrix V_xb = r(V)
scalar meta_xb = ("`r(predict_label)'" == "Fitted values")

* 2. Elasticities on positive predictions
margins, eyex(x1)
matrix B_eyex = r(b)
matrix V_eyex = r(V)

margins, eydx(x1)
matrix B_eydx = r(b)
matrix V_eydx = r(V)

margins, dyex(x1)
matrix B_dyex = r(b)
matrix V_dyex = r(V)

margins, eyex(x1) predict(xb)
matrix B_eyex_xb = r(b)
matrix V_eyex_xb = r(V)

* 3. Error contracts after xtgls
capture margins, predict(stdp)
scalar rc_stdp = _rc
capture margins, predict(pr)
scalar rc_pr = _rc
capture margins, vce(unconditional)
scalar rc_uncond = _rc

* 4. Panel specifications: hetero+ar1, [aw] & noweights, corr+psar1+igls+nmk, L.x1, noconstant
xtgls y_pos c.x1##i.g x2, panels(hetero) corr(ar1)
margins g, dydx(x1)
matrix B_har1 = r(b)
matrix V_har1 = r(V)

xtgls y_pos c.x1##i.g x2 [aw=w], panels(hetero)
margins g
matrix B_aw = r(b)
matrix V_aw = r(V)
margins g, noweights
matrix B_awnw = r(b)
matrix V_awnw = r(V)

xtgls y_pos c.x1##i.g x2, panels(correlated) corr(psar1) igls nmk
margins g
matrix B_cps = r(b)
matrix V_cps = r(V)

xtgls y_pos x1 L.x1 i.g, panels(hetero)
margins g
matrix B_ts = r(b)
matrix V_ts = r(V)
scalar N_ts = r(N)

xtgls y_pos x1 i.g, noconstant
margins g
matrix B_nc = r(b)
matrix V_nc = r(V)

* 5. Mixed-sign elasticities: default eyex/eydx -> r(459), explicit predict(xb) -> rc 0, dyex -> rc 0
xtgls y_mix x1 i.g
capture margins, eyex(x1)
scalar rc_mix_eyex = _rc
capture margins, eydx(x1)
scalar rc_mix_eydx = _rc
capture margins, eydx(g)
scalar rc_mix_eydx_g = _rc
margins, dyex(x1)
matrix B_mix_dyex = r(b)
margins, eyex(x1) predict(xb)
matrix B_mix_eyex_xb = r(b)
matrix V_mix_eyex_xb = r(V)
margins, eydx(x1) predict(xb)
matrix B_mix_eydx_xb = r(b)

* 6. margins, post after xtgls
xtgls y_pos c.x1##i.g x2
margins g, post
matrix B_post = e(b)
matrix V_post = e(V)
scalar meta_post = ("`e(cmd)'" == "margins" & "`e(est_cmd)'" == "xtgls")
"#;

    let case = DiffCase::new("wave2c_m6_margins_xtgls_parity", script)
        .require_scalars(scalars(&[
            "meta_m0",
            "meta_xb",
            "rc_stdp",
            "rc_pr",
            "rc_uncond",
            "N_ts",
            "rc_mix_eyex",
            "rc_mix_eydx",
            "rc_mix_eydx_g",
            "meta_post",
        ]))
        .require_matrices(matrices(&[
            "B_m0",
            "V_m0",
            "B_mg",
            "V_mg",
            "B_dy",
            "V_dy",
            "B_at",
            "V_at",
            "B_am",
            "V_am",
            "B_ov",
            "V_ov",
            "B_pw",
            "V_pw",
            "B_ct",
            "V_ct",
            "B_xb",
            "V_xb",
            "B_eyex",
            "V_eyex",
            "B_eydx",
            "V_eydx",
            "B_dyex",
            "V_dyex",
            "B_eyex_xb",
            "V_eyex_xb",
            "B_har1",
            "V_har1",
            "B_aw",
            "V_aw",
            "B_awnw",
            "V_awnw",
            "B_cps",
            "V_cps",
            "B_ts",
            "V_ts",
            "B_nc",
            "V_nc",
            "B_mix_dyex",
            "B_mix_eyex_xb",
            "V_mix_eyex_xb",
            "B_mix_eydx_xb",
            "B_post",
            "V_post",
        ]))
        .tolerances(5e-4, 5e-4);
    run(&case);
}

#[test]
fn wave2c_m6_mixed_me_options_and_sureg_parity() {
    let _guard = engine_lock();
    let script = r#"
clear all
set seed 8821
set obs 120
gen int id = ceil(_n / 12)
gen int sub = ceil(_n / 4)
gen double x1 = rnormal()
gen double x2 = rnormal()
gen double z1 = rnormal()
gen double y2 = 2.0 - 0.3*x1 + 0.4*x2 + 0.5*z1 + rnormal()
gen double y1 = 1.0 + 0.5*x1 + 0.3*y2 + rnormal()
gen byte yb = (x1 + 1.1*sin(id) + rnormal() > 0)
gen int yc = floor(exp(0.2 + 0.3*x1 + 0.2*cos(id)) + runiform()*2)

* 1. melogit / mepoisson / xtmelogit global options on fixed & intermediate segments + trailing ||,
melogit yb x1, level(90) || id:
matrix B_ml_fix_l = e(b)
scalar ll_ml_fix_l = e(ll)

melogit yb x1, or || id:
matrix B_ml_fix_or = e(b)
scalar ll_ml_fix_or = e(ll)

melogit yb x1, vce(robust) || id:
matrix V_ml_fix_rob = e(V)

melogit yb x1 || id:, level(90) intpoints(7) || sub:
matrix B_ml_mid = e(b)
scalar ll_ml_mid = e(ll)

melogit yb x1 || id: ||, level(90)
scalar ll_ml_trail = e(ll)

mepoisson yc x1, irr level(90) || id:
matrix B_mp_fix = e(b)
scalar ll_mp_fix = e(ll)

xtmelogit yb x1, level(90) or || id:
matrix B_xtm_fix = e(b)
scalar ll_xtm_fix = e(ll)

* Error contract: cov() on fixed segment still rejected; if in RE equation still rejected on melogit
capture melogit yb x1, cov(un) || id:
scalar rc_ml_fix_cov = (_rc != 0)
capture melogit yb x1 || id: if x2 > 0
scalar rc_ml_re_if = _rc

* 2. mixed / xtmixed / melogit / xtmelogit replay & cross-replay contracts
xtmixed y1 x1 || id:
xtmixed, level(90)
scalar lvl_xtm_rep = r(level)
capture mixed
scalar rc_mix_after_xtm = _rc

mixed y1 x1 || id:
mixed, level(90)
scalar lvl_mix_rep = r(level)
capture xtmixed
scalar rc_xtm_after_mix = _rc

melogit yb x1 || id:
melogit, or level(90)
scalar lvl_mel_rep = r(level)
matrix T_mel_rep = r(table)
capture mepoisson
scalar rc_mp_after_mel = _rc

xtmelogit yb x1 || id:
xtmelogit, level(90)
scalar lvl_xtmel_rep = r(level)
capture melogit
scalar rc_mel_after_xtmel = _rc

* 3. sureg / reg3 colon-named equations, parenthesized RHS, nodfk/nosmall/nocorr, and replay r(table)/r(level)
sureg (eq1: y1 x1) (eq2: y2 x2)
matrix B_sur_c = e(b)
matrix T_sur_fit = r(table)
scalar lvl_sur_fit = r(level)
scalar meta_sur_c = ("`e(eqnames)'" == "eq1 eq2" & "`e(depvar)'" == "y1 y2")

sureg (eq1 : y1 = x1) (eq2 : y2 = x2)
matrix B_sur_cs = e(b)
scalar eq_sur_cs = (mreldif(B_sur_c, B_sur_cs) < 1e-12)

sureg (1: y1 x1) (2: y2 x2)
scalar meta_sur_num = ("`e(eqnames)'" == "1 2")

sureg (eq1: y1 = (x1 x2))
matrix B_sur_prhs = e(b)
scalar meta_sur_prhs = ("`e(eqnames)'" == "eq1")

sureg (eq1: y1 x1) (eq2: y2 x2), nodfk
scalar rc_sur_nodfk = 0
sureg (eq1: y1 x1) (eq2: y2 x2), nosmall
scalar rc_sur_nosmall = 0
sureg (eq1: y1 x1) (eq2: y2 x2), nocorr
scalar rc_sur_nocorr = 0
sureg (eq1: y1 x1) (eq2: y2 x2), dfk nodfk
scalar meta_sur_dfk_both = ("`e(dfk)'" == "dfk")
capture sureg (eq1: y1 x1) (eq2: y2 x2), small nosmall
scalar rc_sur_sm_both = _rc

sureg (eq1: y1 x1) (eq2: y2 x2)
sureg, level(90)
matrix T_sur_rep90 = r(table)
scalar lvl_sur_rep90 = r(level)

* reg3 2sls with nodfk / nosmall
reg3 (y1 = y2 x1) (y2 = x1 x2 z1), 2sls nodfk
matrix B_r3_nodfk = e(b)
matrix V_r3_nodfk = e(V)
scalar meta_r3_nodfk = ("`e(small)'" == "small" & "`e(dfk)'" == "")

reg3 (y1 = y2 x1) (y2 = x1 x2 z1), 2sls nosmall
matrix V_r3_nosm = e(V)
scalar meta_r3_nosm = ("`e(small)'" == "" & "`e(dfk)'" == "dfk" & missing(e(df_r)))

reg3 (y1 = y2 x1) (y2 = x1 x2 z1), 2sls nodfk nosmall
matrix V_r3_both = e(V)
scalar meta_r3_both = ("`e(small)'" == "" & "`e(dfk)'" == "" & missing(e(df_r)))

* Post-sureg test/lincom/nlcom on colon-named equations
sureg (eq1: y1 = x1 x2) (eq2: y2 = x1 x2)
scalar ke_sur_fit = r(k_eform)
sureg, notable
capture confirm matrix r(table)
scalar rc_sur_rep_notable_tbl = _rc
sureg (eq1: y1 = x1 x2) (eq2: y2 = x1 x2), notable
capture confirm matrix r(table)
scalar rc_sur_fit_notable_tbl = _rc
test [eq1=eq2]: x1
scalar chi2_sur_test = r(chi2)
lincom [eq1]x1 - [eq2]x1
scalar est_sur_lin = r(estimate)
nlcom _b[eq1:x1] - _b[eq2:x1]
matrix B_sur_nl = r(b)

* Fixed-only melogit posts fresh r(table) and accepts noconstant
melogit yb x1 x2
matrix T_mel_fix = r(table)
melogit yb x1 x2, noconstant
scalar b1_mel_nc = _b[x1]
scalar b2_mel_nc = _b[x2]
scalar ll_mel_nc = e(ll)
scalar lvl_mel_fix_nc = r(level)

* R1 P2 quick wins in mixed/me* and sureg/reg3
capture melogit yb x1, level(90) || id:, level(80)
scalar rc_mel_dup_lvl = _rc
gen byte yo_m = 1 + mod(_n + (x1 > 0), 3)
capture meologit yo_m x1 x2, noconstant
scalar rc_meol_nc = _rc
capture sureg (eq1: y1 = x1) (eq2: y2 = x2), corr nocorr
scalar rc_sur_corr_both = _rc
quietly sureg (eq1: y1 = x1) (eq2: y2 = x2)
capture sureg, nocorr
scalar rc_sur_rep_nocorr = _rc
capture reg3 (y1 = x1) (y2 = x2), nocorr
scalar rc_r3_nocorr = _rc
capture sureg (y1 = ()) (y2 = x2)
scalar rc_sur_empty_paren = (_rc != 0)
"#;

    let case = DiffCase::new("wave2c_m6_mixed_me_options_and_sureg_parity", script)
        .require_scalars(scalars(&[
            "ll_ml_fix_l",
            "ll_ml_fix_or",
            "ll_ml_mid",
            "ll_ml_trail",
            "ll_mp_fix",
            "ll_xtm_fix",
            "rc_ml_fix_cov",
            "rc_ml_re_if",
            "lvl_xtm_rep",
            "rc_mix_after_xtm",
            "lvl_mix_rep",
            "rc_xtm_after_mix",
            "lvl_mel_rep",
            "rc_mp_after_mel",
            "lvl_xtmel_rep",
            "rc_mel_after_xtmel",
            "lvl_sur_fit",
            "meta_sur_c",
            "eq_sur_cs",
            "meta_sur_num",
            "meta_sur_prhs",
            "rc_sur_nodfk",
            "rc_sur_nosmall",
            "rc_sur_nocorr",
            "meta_sur_dfk_both",
            "rc_sur_sm_both",
            "lvl_sur_rep90",
            "meta_r3_nodfk",
            "meta_r3_nosm",
            "meta_r3_both",
            "ke_sur_fit",
            "rc_sur_rep_notable_tbl",
            "rc_sur_fit_notable_tbl",
            "chi2_sur_test",
            "est_sur_lin",
            "b1_mel_nc",
            "b2_mel_nc",
            "ll_mel_nc",
            "lvl_mel_fix_nc",
            "rc_mel_dup_lvl",
            "rc_meol_nc",
            "rc_sur_corr_both",
            "rc_sur_rep_nocorr",
            "rc_r3_nocorr",
            "rc_sur_empty_paren",
        ]))
        .require_matrices(matrices(&[
            "B_ml_fix_l",
            "B_ml_fix_or",
            "V_ml_fix_rob",
            "B_ml_mid",
            "B_mp_fix",
            "B_xtm_fix",
            "T_mel_rep",
            "B_sur_c",
            "T_sur_fit",
            "B_sur_prhs",
            "T_sur_rep90",
            "B_r3_nodfk",
            "V_r3_nodfk",
            "V_r3_nosm",
            "V_r3_both",
            "B_sur_nl",
            "T_mel_fix",
        ]))
        .tolerances(5e-4, 5e-4);
    run(&case);
}
