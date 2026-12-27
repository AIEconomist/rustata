//! Clean-room synthetic differential parity tests for Crater M3a estimation hardening:
//! - Time-series: `corrgram`, `varsoc`, `var` (including TS-operated variables, `small`, `dfk`),
//!   `vargranger`, `vecrank`, and `estat bgodfrey` (`lags()`, `small`, `nomiss0`)
//! - Discrete/ordered `margins` & `estpost margins`: `ologit`, `oprobit`, `mlogit` (`predict(outcome())`,
//!   `dydx(*)`, `at()`, `atmeans`, marginlists)
//! - `stepwise` (`pr()`, `pe()`), `qreg, vce(robust)`, `proportion, stdize() stdweight()`,
//!   `dfbeta`, `sts generate`, `estpost prtest`, `ttesti`, `esizei`
//! - `regress` factor/interaction sequential collinearity order vs plain continuous max-norm order,
//!   `regress ... if e(sample)`, `estimates store` without `e(sample)`, `lincom`/`test` with
//!   `scalar()`/`r()`/`e()`, and `esttab` / `outreg2` parity (`onecell`, `beta`, `cells("b ci")`,
//!   `se wide plain unstack`, `tex label r2 ar2 wide`, `outreg2 keep(i.g)` / `sortvar()`).

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

use crate::common::{counted, script_scalars};

#[test]
fn crater_m3a_timeseries_var_varsoc_vecrank_bgodfrey_corrgram() {
    let script = r#"
clear all
set obs 80
gen int t = _n
tsset t
gen double u1 = sin(_n * 0.41) + 0.35 * cos(_n * 0.73)
gen double u2 = cos(_n * 0.29) - 0.40 * sin(_n * 0.67)
gen double y1 = u1 in 1
gen double y2 = u2 in 1
forvalues i = 2/80 {
    quietly replace y1 = 0.55 * y1[`i'-1] + 0.18 * y2[`i'-1] + u1[`i'] in `i'
    quietly replace y2 = 0.12 * y1[`i'-1] + 0.60 * y2[`i'-1] + u2[`i'] in `i'
}
gen double rw1 = sum(u1)
gen double rw2 = 1.5 * rw1 + u2

* corrgram
corrgram y1, lags(4)
scalar cg_ac1 = r(ac1)
scalar cg_ac2 = r(ac2)
scalar cg_pac1 = r(pac1)
scalar cg_q1 = r(q1)
scalar cg_q4 = r(q4)

* varsoc
varsoc y1 y2, maxlag(3)
scalar vs_N = r(N)
scalar vs_mlag = r(mlag)
matrix vs_stats = r(stats)

* var (standard & dfk/small & TS-operated endogenous var)
var y1 y2, lags(1/2)
scalar v1_N = e(N)
scalar v1_ll = e(ll)
scalar v1_aic = e(aic)
scalar v1_sbic = e(sbic)
scalar v1_hqic = e(hqic)
scalar v1_fpe = e(fpe)
matrix v1_b = e(b)
matrix v1_V = e(V)
matrix v1_Sig = e(Sigma)

* vargranger
vargranger
matrix vg_stats = r(gstats)

* var with small/dfk and D.rw1 TS operator
var y1 d.rw1, lags(1) small
scalar v2_N = e(N)
scalar v2_dfr = e(df_r)
matrix v2_b = e(b)
matrix v2_V = e(V)

* vecrank (Johansen cointegration trace/max/eigenvalues)
vecrank rw1 rw2, lags(2) max
scalar vr_N = e(N)
scalar vr_kce95 = e(k_ce95)
scalar vr_kcesbic = e(k_cesbic)
matrix vr_trace = e(trace)
matrix vr_max = e(max)
matrix vr_lam = e(lambda)
matrix vr_ll = e(ll)
matrix vr_krank = e(k_rank)

* estat bgodfrey (default, lags(1 2), small, nomiss0)
quietly regress y1 y2 L.y2
estat bgodfrey, lags(1 2)
matrix bg_chi2 = r(chi2)
matrix bg_df = r(df)
matrix bg_p = r(p)
estat bgodfrey, lags(2) small
matrix bg_F = r(F)
matrix bg_ps = r(p)
estat bgodfrey, lags(1) nomiss0
matrix bg_nm_c2 = r(chi2)

* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3a_timeseries_var_varsoc_vecrank_bgodfrey_corrgram",
        script,
    )
    .require_scalars(counted(18, script_scalars(script)))
    .require_matrices([
        "vs_stats", "v1_b", "v1_V", "v1_Sig", "vg_stats", "v2_b", "v2_V", "vr_trace", "vr_max",
        "vr_lam", "vr_ll", "vr_krank", "bg_chi2", "bg_df", "bg_p", "bg_F", "bg_ps", "bg_nm_c2",
    ])
    .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3a time-series suite must match StataNow/SE 19.5");
}

#[test]
fn crater_m3a_margins_ordered_mlogit_stepwise_qreg_stdize_and_dfbeta() {
    let script = r#"
clear all
set obs 90
gen double x1 = mod(7 * _n, 17) * 0.25 - 2.0
gen double x2 = mod(5 * _n, 13) * 0.30 - 1.5
gen double x3 = sin(_n * 1.1)
gen double x4 = cos(_n * 2.3)
gen int g = mod(_n, 2)
gen int strat = mod(_n, 3) + 1
gen double sw = cond(strat == 1, 0.2, cond(strat == 2, 0.5, 0.3))
gen double lat = 0.7 * x1 - 0.5 * x2 + 0.6 * g + 0.8 * sin(_n * 0.9)
gen int yord = cond(lat > 0.6, 2, cond(lat > -0.6, 1, 0))
gen double y = 2.0 + 1.4 * x1 - 0.9 * x2 + 0.01 * x3 + 0.8 * sin(_n * 0.7)
gen byte ybin = (0.8 * x1 - 0.6 * x2 + sin(_n * 1.3)) > 0

* ologit + margins + estpost margins
quietly ologit yord x1 i.g
margins, predict(outcome(1))
matrix om1_b = r(b)
matrix om1_V = r(V)
margins, dydx(*) predict(outcome(2))
matrix om2_b = r(b)
matrix om2_V = r(V)
estpost margins, dydx(*) predict(outcome(1))
matrix om_ep_b = e(b)
matrix om_ep_V = e(V)

* oprobit + margins atmeans and at()
quietly oprobit yord x1 i.g
margins, atmeans predict(outcome(0))
matrix op1_b = r(b)
matrix op1_V = r(V)
margins, at(x1=(-1 0 1)) predict(outcome(2))
matrix op2_b = r(b)
matrix op2_V = r(V)

* mlogit + margins (default, outcome, dydx(*), marginlist, estpost margins)
quietly mlogit yord x1 i.g
margins
matrix ml0_b = r(b)
matrix ml0_V = r(V)
margins, predict(outcome(1))
matrix ml1_b = r(b)
matrix ml1_V = r(V)
margins, dydx(*) predict(outcome(2))
matrix ml2_b = r(b)
matrix ml2_V = r(V)
margins g, predict(outcome(0))
matrix ml3_b = r(b)
matrix ml3_V = r(V)
estpost margins, dydx(*) predict(outcome(1))
matrix ml_ep_b = e(b)
matrix ml_ep_V = e(V)

* stepwise backward & forward
stepwise, pr(.2): regress y x1 x2 x3 x4
matrix sw_reg_b = e(b)
scalar sw_reg_N = e(N)
stepwise, pe(.1): logit ybin x1 x2 x3 x4
matrix sw_log_b = e(b)
scalar sw_log_N = e(N)

* qreg vce(robust)
qreg y x1 x2, vce(robust)
matrix qr_b = e(b)
matrix qr_V = e(V)

* proportion stdize() requires stdweight() (r(198)), and stdize() + stdweight() succeeds
capture proportion yord, stdize(strat)
scalar rc_stdize_nowt = _rc
proportion yord, stdize(strat) stdweight(sw)
matrix ps2_b = e(b)
matrix ps2_V = e(V)

* dfbeta
quietly regress y x1 x2
dfbeta
summarize _dfbeta_1
scalar dfb1_mean = r(mean)
scalar dfb1_sd = r(sd)
summarize _dfbeta_2
scalar dfb2_mean = r(mean)
scalar dfb2_sd = r(sd)

* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3a_margins_ordered_mlogit_stepwise_qreg_stdize_and_dfbeta",
        script,
    )
    .require_addons(["estout"])
    .require_scalars(counted(7, script_scalars(script)))
    .require_matrices([
        "om1_b", "om1_V", "om2_b", "om2_V", "om_ep_b", "om_ep_V", "op1_b", "op1_V", "op2_b",
        "op2_V", "ml0_b", "ml0_V", "ml1_b", "ml1_V", "ml2_b", "ml2_V", "ml3_b", "ml3_V", "ml_ep_b",
        "ml_ep_V", "sw_reg_b", "sw_log_b", "qr_b", "qr_V", "ps2_b", "ps2_V",
    ])
    .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3a margins/stepwise/qreg/stdize/dfbeta must match StataNow/SE 19.5");
}

#[test]
fn crater_m3a_collinearity_esample_postest_and_table_parity() {
    let script = r#"
clear all
set obs 48
gen int g = mod(_n, 3)
gen int yr = 1990 + mod(_n, 2)
gen double x1 = mod(7 * _n, 13) * 0.25 - 1.2
gen double x2 = 100 * x1
gen double x3 = mod(5 * _n, 11) * 0.20 - 0.8
gen byte d1 = (g == 0)
gen byte d2 = (g == 1)
gen double y = 1.5 + 1.1 * x1 + 0.6 * x3 + 0.9 * d1 - 0.4 * d2 + sin(_n * 0.8)
gen byte ybin = (y > 2.0)

* regress collinearity order: plain continuous vs factor vs interaction
quietly regress y x1 x2
matrix col_plain_b = e(b)
quietly regress y x1 x2 i.g
matrix col_fac_b = e(b)
quietly regress y d1 i.g
matrix col_d1_b = e(b)
quietly regress y i.g d2
matrix col_d2_b = e(b)
quietly regress y x1 x2 c.x1#c.x1
matrix col_int_b = e(b)

* regress if e(sample) preserves previous sample
quietly regress y x1 if _n <= 30
quietly regress y x1 x3 if e(sample)
scalar esmp_N = e(N)

* estimates store without e(sample) creates no _est_<name> variable
estpost summarize y x1
estimates store m_nosmp
capture confirm variable _est_m_nosmp
scalar rc_no_estvar = _rc
estpost summarize y x1, esample
estimates store m_withsmp
capture confirm variable _est_m_withsmp
scalar rc_has_estvar = _rc

* lincom / test with scalar() / r() / e()
quietly regress y x1 x3
scalar k_scale = 2.5
lincom x1 + scalar(k_scale) * x3
scalar lc_est = r(estimate)
scalar lc_se = r(se)
test x1 = scalar(k_scale) * x3
scalar tst_F = r(F)
scalar tst_p = r(p)

* estpost prtest
estpost prtest ybin, by(yr)
matrix epr_b = e(b)
matrix epr_se = e(se)
matrix epr_z = e(z)

* ttesti and esizei
ttesti 25 10.5 2.1 30 9.2 1.9
scalar tti_t = r(t)
scalar tti_p = r(p)
esizei 25 10.5 2.1 30 9.2 1.9
scalar esz_d = r(d)
scalar esz_g = r(g)

* sts generate
gen double stt = 1 + _n * 0.5
gen byte fail = mod(_n, 4) != 0
stset stt, failure(fail)
sts generate S_km = s
summarize S_km
scalar skm_mean = r(mean)
scalar skm_min = r(min)

* esttab output parity: proportion + ci95, plain unstack after logit, tex label r2 ar2 wide, onecell, beta
quietly proportion g, over(yr)
eststo p_ov
esttab p_ov using "m3a_prop.csv", cells("b ci") csv replace

eststo clear
quietly logit ybin x1 x3
esttab using "m3a_logit_pu.csv", se wide plain unstack replace

label var y "Outcome"
label var x1 "First X"
label var x3 "Third X"
quietly regress y x1 x3
eststo r1
esttab r1 using "m3a_tex_wide.tex", tex label r2 ar2 wide se replace
esttab r1 using "m3a_onecell.csv", onecell se csv replace
esttab r1 using "m3a_beta.csv", beta se csv replace

* @OBSERVE
"#;

    let mut keys = script_scalars(script);
    // Only feeds lincom and test.
    keys.retain(|k| k != "scalar(k_scale)");
    let case = DiffCase::new(
        "crater_m3a_collinearity_esample_postest_and_table_parity",
        script,
    )
    .require_addons(["estout"])
    .require_scalars(counted(13, keys))
    .require_matrices([
        "col_plain_b",
        "col_fac_b",
        "col_d1_b",
        "col_d2_b",
        "col_int_b",
        "epr_b",
        "epr_se",
        "epr_z",
    ])
    .capture_output_files([
        "m3a_prop.csv",
        "m3a_logit_pu.csv",
        "m3a_tex_wide.tex",
        "m3a_onecell.csv",
        "m3a_beta.csv",
    ])
    .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3a collinearity/esample/postest/table parity must match StataNow/SE 19.5");
}

#[test]
fn crater_m3a_outreg2_keep_factor_and_sortvar() {
    use rustata_kernel::session::StataSession;
    let dir = tempfile::tempdir().expect("tempdir");
    let mut s = StataSession::new(dir.path());
    s.run_script(
        r#"
clear all
set obs 40
gen int g = mod(_n, 3)
gen double x1 = mod(7 * _n, 13) * 0.25 - 1.2
gen double x3 = mod(5 * _n, 11) * 0.20 - 0.8
gen double y = 1.5 + 1.1 * x1 + 0.6 * x3 + 0.9 * (g == 1) - 0.4 * (g == 2) + sin(_n * 0.8)
quietly regress y x1 x3 i.g
outreg2 using "m3a_or2_one.xls", replace keep(x1 i.g) sortvar(2.g 1.g x1)
outreg2 using "m3a_or2.xls", replace keep(x1 i.g)
outreg2 using "m3a_or2.xls", append keep(x1 i.g) sortvar(2.g 1.g x1)
"#,
    )
    .expect("outreg2 keep(i.g) sortvar()");
    // Verified against StataNow/SE 19.5 + SSC outreg2: single-column `replace`
    // keeps e(b) order even when `sortvar()` is passed; `sortvar()` reorders once
    // multiple columns exist (`append`).
    let one =
        std::fs::read_to_string(dir.path().join("m3a_or2_one.txt")).expect("read m3a_or2_one.txt");
    let one_x1 = one.find("x1").expect("x1 kept in single-col");
    let one_1g = one.find("1.g").expect("1.g kept in single-col");
    let one_2g = one.find("2.g").expect("2.g kept in single-col");
    assert!(
        one_x1 < one_1g && one_1g < one_2g,
        "1-col replace sortvar() preserves e(b) order x1 < 1.g < 2.g:\n{one}"
    );
    assert!(
        !one.contains("\nx3\t"),
        "x3 must be excluded by keep(x1 i.g):\n{one}"
    );
    let text = std::fs::read_to_string(dir.path().join("m3a_or2.txt")).expect("read m3a_or2.txt");
    let pos_2g = text.find("2.g").expect("2.g kept via i.g");
    let pos_1g = text.find("1.g").expect("1.g kept via i.g");
    let pos_x1 = text.find("x1").expect("x1 kept");
    assert!(
        pos_2g < pos_1g && pos_1g < pos_x1,
        "multi-col sortvar(2.g 1.g x1) must order rows 2.g < 1.g < x1:\n{text}"
    );
    assert!(
        !text.contains("\nx3\t"),
        "x3 must be excluded by keep(x1 i.g):\n{text}"
    );
}

#[test]
fn crater_m3a_r2_timeseries_full_edge_cases() {
    let script = r#"
clear all
set obs 90
gen int t = _n
tsset t
gen double u1 = sin(_n * 0.37) + 0.4 * cos(_n * 0.83)
gen double u2 = cos(_n * 0.43) - 0.3 * sin(_n * 0.71)
gen double z = sin(_n * 0.19)
replace z = . in 35
gen double y1 = u1 in 1
gen double y2 = u2 in 1
forvalues i = 2/90 {
    quietly replace y1 = 0.50 * y1[`i'-1] + 0.20 * y2[`i'-1] + 0.15 * cos(`i' * 0.2) + u1[`i'] in `i'
    quietly replace y2 = 0.15 * y1[`i'-1] + 0.55 * y2[`i'-1] + u2[`i'] in `i'
}
gen double rw1 = sum(u1)
gen double rw2 = 1.4 * rw1 + u2
gen double q1 = (mod(_n, 4) == 1)
gen double q2 = (mod(_n, 4) == 2)

* 1. var & varsoc with `if` (pre-sample lags!), missing exog, rmse_#, dfk, small, lutstats
var y1 y2 if t >= 20, lags(1/2)
scalar v_if_N = e(N)
scalar v_if_rmse1 = e(rmse_1)
matrix v_if_b = e(b)

var y1 y2, lags(1/2) exog(z)
scalar v_ex_N = e(N)
matrix v_ex_b = e(b)

var y1 y2, lags(1/2) dfk small lutstats
scalar v_dsl_F1 = e(F_1)
scalar v_dsl_dfr1 = e(df_r1)
scalar v_dsl_p1 = e(p_1)
scalar v_dsl_detsig = e(detsig)
scalar v_dsl_detsigml = e(detsig_ml)
scalar v_dsl_aic = e(aic)
matrix v_dsl_Sig = e(Sigma)
vargranger
matrix vg_small = r(gstats)

* vargranger with TS-operated endogenous var
var y1 D.rw1, lags(1/2)
vargranger
matrix vg_diff = r(gstats)

* varsoc with exog, lutstats, and noconstant (no lag-0 row)
varsoc y1 y2 if t >= 20, maxlag(3) exog(z) lutstats
scalar vs_ex_N = r(N)
matrix vs_ex_st = r(stats)
varsoc y1 y2, maxlag(3) noconstant
matrix vs_nc_st = r(stats)

* 2. corrgram, yw + default lags + out-of-range lags r(498)
corrgram y1, lags(5) yw
scalar cg_yw_pac2 = r(pac2)
scalar cg_yw_pac4 = r(pac4)
corrgram y1 in 1/30
scalar cg_def_lags = r(lags)
capture corrgram y1 in 1/30, lags(50)
scalar cg_oob_rc = _rc

* 3. vecrank: all 5 trends (k_ce95/k_ce99), sindicators(), if pre-sample lags
vecrank rw1 rw2 if t >= 20, lags(2) trend(none)
scalar vr_none_N = e(N)
scalar vr_none_95 = e(k_ce95)
scalar vr_none_99 = e(k_ce99)
matrix vr_none_tr = e(trace)
vecrank rw1 rw2, lags(2) trend(rconstant)
scalar vr_rc_95 = e(k_ce95)
vecrank rw1 rw2, lags(2) trend(rtrend)
scalar vr_rt_95 = e(k_ce95)
vecrank rw1 rw2, lags(2) trend(trend) sindicators(q1 q2)
scalar vr_tr_95 = e(k_ce95)
matrix vr_tr_s = e(trace)

* 4. Gaps: var lags(1 3) and e(N_gaps) contiguous runs; vecrank rejects gaps r(498)
preserve
drop if t == 40 | t == 41 | t == 65
var y1 y2, lags(1 3)
scalar v_gap_N = e(N)
scalar v_gap_ng = e(N_gaps)
capture vecrank rw1 rw2, lags(2)
scalar vr_gap_rc = _rc
restore

* 5. delta(2) hex _TSdelta decoding + weighted estat bgodfrey + r(N)/r(k)/r(N_gaps)
preserve
gen int t2 = 2 * _n
tsset t2, delta(2)
corrgram y1, lags(3)
scalar cg_d2_ac2 = r(ac2)
var y1 y2, lags(1)
scalar v_d2_N = e(N)
gen double w = 1 + mod(_n, 3)
quietly regress y1 y2 [aw=w]
estat bgodfrey, lags(1 2)
scalar bg_aw_N = r(N)
scalar bg_aw_k = r(k)
scalar bg_aw_ng = r(N_gaps)
matrix bg_aw_c2 = r(chi2)
quietly regress y1 y2 [fw=w]
estat bgodfrey, lags(1 2)
matrix bg_fw_c2 = r(chi2)
restore

* 6. Panel data rejection across time-series commands
preserve
gen int pid = cond(_n <= 45, 1, 2)
gen int pt = cond(_n <= 45, _n, _n - 45)
xtset pid pt
capture corrgram y1, lags(2)
scalar pan_cg_rc = _rc
capture var y1 y2, lags(1)
scalar pan_var_rc = _rc
capture varsoc y1 y2, maxlag(2)
scalar pan_vs_rc = _rc
capture vecrank rw1 rw2, lags(2)
scalar pan_vr_rc = _rc
quietly regress y1 y2
capture estat bgodfrey, lags(1)
scalar pan_bg_rc = _rc
restore

* @OBSERVE
"#;

    let case = DiffCase::new("crater_m3a_r2_timeseries_full_edge_cases", script)
        .require_scalars(counted(33, script_scalars(script)))
        .require_matrices([
            "v_if_b",
            "v_ex_b",
            "v_dsl_Sig",
            "vg_small",
            "vg_diff",
            "vs_ex_st",
            "vs_nc_st",
            "vr_none_tr",
            "vr_tr_s",
            "bg_aw_c2",
            "bg_fw_c2",
        ])
        .tolerances(1e-6, 1e-5);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3a R2 time-series edge cases must match StataNow/SE 19.5");
}

#[test]
fn crater_m3a_r2_margins_ordered_mlogit_and_contrasts() {
    let script = r#"
clear all
set obs 120
gen double x1 = mod(7 * _n, 17) * 0.25 + 1.0
gen double x2 = mod(5 * _n, 13) * 0.30 + 1.5
gen int g = mod(_n, 3) + 1
gen int h = mod(_n, 2)
gen int fw = 1 + mod(_n, 4)
gen double pw = 0.5 + 0.7 * mod(_n, 3)
gen double lat = 0.8 * x1 - 0.5 * x2 + 0.6 * (g == 2) - 0.35 * (g == 3) + sin(_n * 0.9)
gen int y = cond(lat > 1.3, 3, cond(lat > 0.2, 2, 1))
gen double ycont = 1.5 + 0.9 * x1 + 0.7 * (g == 2) - 0.5 * (g == 3) + cos(_n * 0.8)

* 1. ologit: eyex/dyex/eydx, predict(xb), multiple predict(outcome()), r.g, rb2.g, over(h), subpop(h), at((p50))
quietly ologit y x1 x2 i.g
margins, predict(outcome(2)) eyex(x1)
matrix o_eyex_b = r(b)
matrix o_eyex_V = r(V)
margins, predict(outcome(2)) dyex(x1)
matrix o_dyex_b = r(b)
margins, predict(outcome(2)) eydx(x1)
matrix o_eydx_b = r(b)
margins, predict(xb)
matrix o_xb_b = r(b)
matrix o_xb_V = r(V)
margins, predict(outcome(1)) predict(outcome(3))
matrix o_mult_b = r(b)
margins r.g, predict(outcome(2))
matrix o_rg_b = r(b)
matrix o_rg_V = r(V)
margins rb2.g, predict(outcome(2))
matrix o_rb2_b = r(b)
margins, predict(outcome(2)) over(h)
matrix o_over_b = r(b)
margins, predict(outcome(2)) subpop(h)
matrix o_sub_b = r(b)
margins, predict(outcome(2)) at((mean) x1 (p50) x2)
matrix o_p50_b = r(b)
capture margins, predict(outcome(2)) vce(unconditional)
scalar o_unc_rc = _rc

* 2. ologit [fw] and [pw] + noweights control
quietly ologit y x1 x2 i.g [fw=fw]
margins, predict(outcome(2))
scalar o_fw_N = r(N)
matrix o_fw_b = r(b)
margins, predict(outcome(2)) noweights
scalar o_nw_N = r(N)
matrix o_nw_b = r(b)
quietly oprobit y x1 x2 i.g [pw=pw]
margins, predict(outcome(3)) dydx(x1)
matrix op_pw_b = r(b)

* 3. mlogit: predict(xb outcome(2)), eyex, r.g, over(h)
quietly mlogit y x1 x2 i.g
margins, predict(xb outcome(2))
matrix m_xb_b = r(b)
matrix m_xb_V = r(V)
margins, predict(outcome(2)) eyex(x1)
matrix m_eyex_b = r(b)
margins r.g, predict(outcome(2))
matrix m_rg_b = r(b)
margins, predict(outcome(2)) over(h)
matrix m_over_b = r(b)

* 4. Ordinary regress: rb2.g and fvset base 2 g followed by r.g
quietly regress ycont x1 i.g
margins rb2.g
matrix reg_rb2_b = r(b)
fvset base 2 g
quietly regress ycont x1 i.g
margins r.g
matrix reg_fvr_b = r(b)
fvset base default g

* @OBSERVE
"#;

    let case = DiffCase::new("crater_m3a_r2_margins_ordered_mlogit_and_contrasts", script)
        .require_scalars(counted(3, script_scalars(script)))
        .require_matrices([
            "o_eyex_b",
            "o_eyex_V",
            "o_dyex_b",
            "o_eydx_b",
            "o_xb_b",
            "o_xb_V",
            "o_mult_b",
            "o_rg_b",
            "o_rg_V",
            "o_rb2_b",
            "o_over_b",
            "o_sub_b",
            "o_p50_b",
            "o_fw_b",
            "o_nw_b",
            "op_pw_b",
            "m_xb_b",
            "m_xb_V",
            "m_eyex_b",
            "m_rg_b",
            "m_over_b",
            "reg_rb2_b",
            "reg_fvr_b",
        ])
        .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3a R2 ordered/mlogit margins and contrasts must match StataNow/SE 19.5");
}

#[test]
fn crater_m3a_r2_proportion_sts_stepwise_postest_and_tables() {
    let script = r#"
clear all

* 1. proportion stdize() + over() with missing stratum (default rescale vs nostdrescale)
input y g h sw
1 1 1 0.25
0 1 1 0.25
1 2 1 0.75
1 2 1 0.75
0 1 2 0.25
1 1 2 0.25
end
proportion y, over(h) stdize(g) stdweight(sw)
matrix pr_def_b = e(b)
matrix pr_def_V = e(V)
proportion y, over(h) stdize(g) stdweight(sw) nostdrescale
matrix pr_nos_b = e(b)
matrix pr_nos_V = e(V)

* 2. sts gen (before first failure, censored-only, s=0 carry-forward, fw weights) & sts test variants
clear
set obs 48
gen double dur = 1 + mod(_n, 11) + 2 * (_n > 24)
gen byte dead = (mod(_n, 4) != 0)
replace dead = 0 if dur == 1
replace dead = 1 if dur == 13
gen int grp = cond(_n <= 24, 1, 2)
gen int st = mod(_n, 3) + 1
gen int fw = 1 + mod(_n, 3)

stset dur [fw=fw], failure(dead)
sts gen s1=s se1=se(s) lb1=lb(s) ub1=ub(s) h1=h na1=na n1=n d1=d
summarize s1
scalar st_s_sum = r(sum)
summarize se1
scalar st_se_N = r(N)
scalar st_se_sum = r(sum)
summarize lb1
scalar st_lb_N = r(N)
scalar st_lb_sum = r(sum)
summarize ub1
scalar st_ub_sum = r(sum)
summarize h1
scalar st_h_N = r(N)
scalar st_h_sum = r(sum)
summarize n1
scalar st_n_N = r(N)
scalar st_n_sum = r(sum)
capture sts gen sbad=s, strata(grp)
scalar st_gen_str_rc = _rc

sts list, by(grp) saving("r2_sts_by.dta", replace)
preserve
use "r2_sts_by.dta", clear
capture confirm variable grp
scalar st_list_by_rc = _rc
restore

sts test grp
scalar st_lr_c2 = r(chi2)
sts test grp, wilcoxon
scalar st_wx_c2 = r(chi2)
sts test grp, tware
scalar st_tw_c2 = r(chi2)
sts test grp, peto
scalar st_pt_c2 = r(chi2)
sts test grp, fh(1 0)
scalar st_fh_c2 = r(chi2)
sts test grp, cox
scalar st_cx_c2 = r(chi2)
sts test grp, strata(st)
scalar st_st_c2 = r(chi2)
capture sts test grp, bogus
scalar st_bog_rc = _rc

* 3. stepwise joint factor test with fvset base 2, lincom/test clearing r(), dfbeta guards, qreg vce guard
clear
set obs 72
gen double x1 = mod(7 * _n, 13) * 0.25 - 1.0
gen double x2 = cos(_n * 0.9)
gen int g = mod(_n, 3) + 1
gen double w = 1 + mod(_n, 3)
gen double y = 1.0 + 1.8 * x1 + 0.01 * (g == 2) - 0.02 * (g == 3) + 0.02 * x2 + sin(_n * 0.6)

fvset base 2 g
stepwise, pr(.2): regress y x1 i.g x2
matrix sw_fv_b = e(b)
scalar sw_fv_k = colsof(sw_fv_b)
fvset base default g

quietly regress y x1 x2
summarize x2
capture lincom x1 + r(mean) * x2
scalar lc_r_rc = _rc
summarize x2
test x1 = r(mean) * x2
scalar tst_r_F = r(F)
scalar tst_r_p = r(p)
lincom x1 + e(N) * x2
scalar lc_e_est = r(estimate)

quietly regress y x1 x2, noconstant
capture dfbeta x1
scalar dfb_nc_rc = _rc
quietly regress y x1 x2 [aw=w]
capture dfbeta x1
scalar dfb_aw_rc = _rc
quietly regress y x1 x2, vce(robust)
capture dfbeta x1
scalar dfb_rob_rc = _rc

capture qreg y x1, vce(robust bogus)
scalar qr_bog_rc = _rc

* 4. esttab beta interaction blank & cells("b ci") omitted base "0,0"
quietly regress y c.x1##i.g
esttab using "r2_beta_int.csv", replace beta(4) se csv
esttab using "r2_ci_base.csv", replace cells("b(fmt(4)) ci(fmt(4))") csv

* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3a_r2_proportion_sts_stepwise_postest_and_tables",
        script,
    )
    .require_addons(["estout"])
    .require_scalars(counted(29, script_scalars(script)))
    .require_matrices(["pr_def_b", "pr_def_V", "pr_nos_b", "pr_nos_V", "sw_fv_b"])
    .capture_output_files(["r2_beta_int.csv", "r2_ci_base.csv"])
    .tolerances(1e-6, 1e-5);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M3a R2 proportion/sts/stepwise/postest/esttab must match StataNow/SE 19.5");
}

#[test]
fn crater_m3a_r3_neg_delta_ts_margins_prop_stepwise_and_survival_parity() {
    let script = r#"
clear all
set obs 60
gen int t = _n
gen int tt = -59 + 2 * (_n - 1)
gen double a = sin(_n * 0.37) + 0.5 * sin(_n * _n)
gen double b = cos(_n * 0.43) + sin(_n * _n * 0.44)
gen double rw1 = sum(sin(_n * 0.37))
gen double rw2 = 1.4 * rw1 + cos(_n * 0.43)
tsset tt, delta(2)

* 1. Negative & odd delta(2) time series crossing zero (no false gaps!)
corrgram a, lags(4) yw
scalar nts_ac1 = r(ac1)
scalar nts_pac2 = r(pac2)
var a b, lags(1)
scalar nts_var_N = e(N)
scalar nts_var_tmin = e(tmin)
scalar nts_var_tmax = e(tmax)
scalar nts_var_ng = e(N_gaps)
scalar nts_var_aic = e(aic)
vecrank rw1 rw2, lags(2)
scalar nts_vec_N = e(N)
scalar nts_vec_tmin = e(tmin)
scalar nts_vec_tmax = e(tmax)
quietly regress a b
estat bgodfrey, lags(1 2)
scalar nts_bg_ng = r(N_gaps)
matrix nts_bg_c2 = r(chi2)

* corrgram repeated time values returns r(451)
preserve
tsset t
replace t = 3 in 4
capture corrgram a
scalar cg_dup_rc = _rc
restore

* 2. margins: ologit/mlogit contrast ordering, at(unseen factor) r(198), mlogit default predict(xb)
*    & mixed predict(outcome(1)) predict(xb outcome(2)), and regress r.g with at()
clear
set obs 90
gen double x = sin(_n * 0.431)
gen double xp = 2 + x
gen double z = cos(_n * 0.713)
gen int g = mod(_n, 3) + 1
gen int h = mod(_n, 2)
gen int w = 1 + mod(_n, 3)
gen int u = 1 + (sin(_n * 1.74) + 0.35 * x + 0.12 * g > 0) + (sin(_n * 1.74) + 0.35 * x + 0.12 * g > 0.7)
gen double y = 1.0 + 1.2 * xp + 0.5 * (g == 2) - 0.3 * (g == 3) + 0.4 * z + sin(_n * 0.91)

quietly ologit u c.xp##i.g z [fw=w]
margins r.g, predict(outcome(2)) over(h)
matrix ol_rg_b = r(b)
matrix ol_rg_V = r(V)
capture margins, predict(outcome(2)) at(g=5)
scalar ol_atbad_rc = _rc
capture margins, predict(outcome(1)) predict(xb outcome(2))
scalar ol_mix_rc = _rc

quietly mlogit u c.xp##i.g z [fw=w], baseoutcome(1)
margins, predict(xb)
matrix ml_xb1_b = r(b)
margins, predict(outcome(1)) predict(xb outcome(2))
matrix ml_mix_b = r(b)
matrix ml_mix_V = r(V)
margins r.g, predict(outcome(2)) over(h)
matrix ml_rg_b = r(b)
matrix ml_rg_V = r(V)
capture margins, predict(outcome(2)) at(g=5)
scalar ml_atbad_rc = _rc

quietly mlogit u c.xp##i.g z [fw=w], baseoutcome(2)
margins, predict(xb)
matrix ml_xb2_b = r(b)
matrix ml_xb2_V = r(V)

quietly regress y c.xp##i.g z
margins r.g, at(xp=(1 2))
matrix reg_rg_b = r(b)
matrix reg_rg_V = r(V)

* 3. proportion nostdrescale with missing stratum in FIRST over() group (2-group and 3-group)
clear
input y g h sw
1 1 1 0.25
0 1 1 0.25
1 1 2 0.25
0 1 2 0.25
1 2 2 0.75
1 2 2 0.75
1 1 3 0.25
0 1 3 0.25
1 2 3 0.75
0 2 3 0.75
end
proportion y, over(h) stdize(g) stdweight(sw) nostdrescale
matrix pr3_b = e(b)
matrix pr3_V = e(V)

* 4. stepwise: unparenthesized varlist range (x1-x3) & unparenthesized i.g expand into separate terms
clear
set obs 60
gen double x1 = sin(_n * 0.431)
gen double x2 = cos(_n * 0.157)
gen double x3 = cos(_n * 1.231)
gen double y = 2 * x1 + 0.8 * x2 + sin(_n * 0.91)
gen int g = mod(_n, 3)
gen double y2 = y + 4 * (g == 1)
stepwise, pr(.2): regress y x1-x3
matrix sw_rng_b = e(b)
stepwise, pr(.2): regress y2 x1 x2 i.g
matrix sw_fac_b = e(b)
stepwise, pr(.2): regress y2 x1 x2 (i.g)
matrix sw_grp_b = e(b)

* 5. sts list (failure, cumhaz, at(numlist)) & weighted/unweighted stcurve S0(t) parity
clear
set obs 60
gen double x = sin(_n * 0.431)
gen int g = mod(_n, 3)
gen int w = 1 + mod(_n, 3)
gen byte f = mod(_n, 3) != 0
gen double dur = 1 + mod(_n, 13) + 2 * (g == 2)
stset dur [fw=w], failure(f)
sts list, failure saving("r3_sl_fail.dta", replace)
preserve
use "r3_sl_fail.dta", clear
capture confirm variable survivor
scalar sl_f_nosurv = _rc
scalar sl_f_1 = failure[1]
scalar sl_f_2 = failure[2]
scalar sl_f_3 = failure[3]
restore

sts list, cumhaz saving("r3_sl_ch.dta", replace)
preserve
use "r3_sl_ch.dta", clear
capture confirm variable survivor
scalar sl_ch_nosurv = _rc
scalar sl_ch_1 = cumhaz[1]
scalar sl_ch_2 = cumhaz[2]
scalar sl_ch_3 = cumhaz[3]
restore

sts list, at(1 5 10) saving("r3_sl_at.dta", replace)
preserve
use "r3_sl_at.dta", clear
scalar sl_at_N = _N
scalar sl_at_t1 = time[1]
scalar sl_at_t2 = time[2]
scalar sl_at_t3 = time[3]
scalar sl_at_s1 = survivor[1]
scalar sl_at_s2 = survivor[2]
scalar sl_at_s3 = survivor[3]
restore

stset dur, failure(f)
quietly stcox x
stcurve, survival at(x=0) outfile("r3_sc_u.dta", replace)
preserve
use "r3_sc_u.dta", clear
scalar sc_u_N = _N
summarize surv1 if _t == 1
scalar sc_u_t1 = r(mean)
scalar sc_u_t1N = r(N)
restore

stset dur [fw=w], failure(f)
quietly stcox x
stcurve, survival at(x=0) outfile("r3_sc_w.dta", replace)
preserve
use "r3_sc_w.dta", clear
scalar sc_w_N = _N
summarize surv1 if _t == 1
scalar sc_w_t1 = r(mean)
scalar sc_w_t1N = r(N)
restore

* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3a_r3_neg_delta_ts_margins_prop_stepwise_and_survival_parity",
        script,
    )
    .require_scalars(counted(36, script_scalars(script)))
    .require_matrices([
        "nts_bg_c2",
        "ol_rg_b",
        "ol_rg_V",
        "ml_xb1_b",
        "ml_mix_b",
        "ml_mix_V",
        "ml_rg_b",
        "ml_rg_V",
        "ml_xb2_b",
        "ml_xb2_V",
        "reg_rg_b",
        "reg_rg_V",
        "pr3_b",
        "pr3_V",
        "sw_rng_b",
        "sw_fac_b",
        "sw_grp_b",
    ])
    .tolerances(1e-6, 1e-5);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3a R3 ts/margins/proportion/stepwise/survival parity must match StataNow/SE 19.5",
    );
}

#[test]
fn crater_m3a_r4_survival_stepwise_margins_postest_and_dfbeta_parity() {
    let script = r#"
clear all
set obs 110
gen double u1 = mod(_n * 37 + 13, 101) / 101
gen double u2 = mod(_n * 53 + 29, 97) / 97
gen double u3 = mod(_n * 17 + 7, 89) / 89
gen double x1 = 2 * u1 - 1
gen double x2 = 1.5 * u2
gen double x3 = u3 - 0.5
gen int grp = 1 + mod(_n, 3)
gen double w = 1 + mod(_n, 3)
gen double dur = 1 + floor(10 * u2 + 2 * (grp == 2) + 1.5 * u1)
gen byte dead = (u3 > 0.25)
gen double y = 1.8 + 1.4 * x1 - 0.9 * x2 + 0.5 * x3 + 0.6 * (grp == 2) + 0.3 * (grp == 3) + 0.4 * (grp == 2) * x1 + 0.8 * sin(_n * 0.6)
gen byte yb = (y > 1.7)

* 1. Survival: stcurve factor defaults + smoothed hazard + width/kernel/noboundary + guards
stset dur [pw=w], failure(dead)
quietly stcox x1 i.grp
stcurve, survival outfile("r4_sc_fac.dta", replace)
preserve
use "r4_sc_fac.dta", clear
summarize surv1
scalar sc_fac_mean = r(mean)
scalar sc_fac_min = r(min)
restore

stcurve, survival at(x1) outfile("r4_sc_bare.dta", replace)
scalar sc_bare_rc = _rc
capture stcurve, survival at(grp=9) outfile("r4_sc_bad.dta", replace)
scalar sc_badlvl_rc = _rc
capture stcurve, survival at(grp=1.5) outfile("r4_sc_bad.dta", replace)
scalar sc_fraclvl_rc = _rc
capture stcurve, survival at1(x1=0) at1(x1=1) outfile("r4_sc_bad.dta", replace)
scalar sc_dupat_rc = _rc
capture stcurve, survival at(x1=0) at1(x1=1) outfile("r4_sc_bad.dta", replace)
scalar sc_mixat_rc = _rc
capture stcurve, survival range(5 5) outfile("r4_sc_bad.dta", replace)
scalar sc_rng_eq_rc = _rc
capture stcurve, survival range(1) outfile("r4_sc_bad.dta", replace)
scalar sc_rng_1_rc = _rc

stset dur, failure(dead)
quietly stcox x1 i.grp
stcurve, hazard at(x1=0.2 grp=2) outfile("r4_sc_haz.dta", replace)
preserve
use "r4_sc_haz.dta", clear
scalar sc_h_N = _N
summarize haz1
scalar sc_h_mean = r(mean)
scalar sc_h_max = r(max)
restore

stcurve, hazard at(x1=0.2 grp=2) width(2.5) kernel(gaussian) noboundary outfile("r4_sc_hazg.dta", replace)
preserve
use "r4_sc_hazg.dta", clear
scalar sc_hg_N = _N
summarize haz1
scalar sc_hg_mean = r(mean)
restore

quietly stcox x1, strata(grp)
capture stcurve, survival outfile("r4_sc_str.dta", replace)
scalar sc_strat_rc = _rc

* sts list: by() net_lost, at() beyond max_obs_t, enter row, empty sample r(2000) preserving sentinel
sts list, by(grp) saving("r4_sl_by.dta", replace)
preserve
use "r4_sl_by.dta", clear
capture confirm variable net_lost
scalar sl_has_nl = (_rc == 0)
capture confirm variable lost
scalar sl_no_lost = (_rc != 0)
restore

sts list, at(2 6 30) saving("r4_sl_at.dta", replace)
preserve
use "r4_sl_at.dta", clear
scalar sl_at_b1 = begin[1]
scalar sl_at_b2 = begin[2]
scalar sl_at_s3_miss = missing(survivor[3])
restore

sts list, enter saving("r4_sl_ent.dta", replace)
preserve
use "r4_sl_ent.dta", clear
capture confirm variable enter
scalar sl_has_ent = (_rc == 0)
scalar sl_ent_t1 = time[1]
restore

file open fh using "r4_sl_empty.dta", write text replace
file write fh "ORIGINAL" _n
file close fh
capture sts list if dur < 0, saving("r4_sl_empty.dta", replace)
scalar sl_emp_rc = _rc
file open fh using "r4_sl_empty.dta", read
file read fh sl_line
file close fh
scalar sl_emp_intact = ("`sl_line'" == "ORIGINAL")

* sts graph: hazard mode + by() repeated allowed + xlabel(bad) / addplot(bogus) rejected
capture sts graph, hazard width(2) kernel(biweight) noboundary name(r4_sh, replace)
scalar sg_haz_rc = _rc
capture sts graph, by(grp) by(grp) name(r4_sby, replace)
scalar sg_by2_rc = _rc
capture sts graph, xlabel(bad)
scalar sg_xl_rc = _rc
capture sts graph, addplot(bogus)
scalar sg_ap_rc = _rc

* 2. Stepwise: restricted sample factor base + concrete interaction token + duplicate/range guards
stepwise, pr(.15): regress y x1 i.grp if grp > 1
matrix sw_if_b = e(b)
stepwise, pr(.2): regress y i.grp#c.x1 x2 x3
scalar sw_int_b1 = _b[1.grp#c.x1]
scalar sw_int_b2 = _b[2.grp#c.x1]
scalar sw_int_b3 = _b[3.grp#c.x1]
scalar sw_int_bx2 = _b[x2]
scalar sw_int_bx3 = _b[x3]
scalar sw_int_cons = _b[_cons]
capture stepwise, pr(.1) pr(.2): regress y x1 x2
scalar sw_dup_rc = _rc
capture stepwise, pr(1.5): regress y x1 x2
scalar sw_rng_rc = _rc

* 3. Margins at() explicit value precedence over later (mean) _all / (asobserved) _all / (mean) x1
quietly regress y x1 x2 x3
margins, at(x1=0.4 (asobserved) _all)
matrix mg_r1 = r(b)
margins, at(x1=0.4 (mean) _all)
matrix mg_r2 = r(b)
margins, at(x1=0.4 (mean) x1)
matrix mg_r3 = r(b)
quietly logit yb x1 x2
margins, at(x1=0.4 (mean) _all)
matrix mg_l1 = r(b)

* 4. lincom / test: wrapper program _b[x1]-_b[x2], r() clearing, notest, missing RHS vs LHS, nonlinear r(131)
capture program drop r4_lc
program define r4_lc
    lincom `0'
end
quietly regress y x1 x2 x3
r4_lc _b[x1] - _b[x2]
scalar lc_w_est = r(estimate)
scalar lc_w_se = r(se)
capture lincom x1 * x2
scalar lc_nl_rc = _rc
scalar lc_nl_clr = missing(r(estimate))

quietly summarize x3
test x1 = r(mean)
scalar t_mrhs_df = r(df)
scalar t_mrhs_fmiss = missing(r(F))
scalar t_mrhs_dmiss = missing(r(dropped_1))

quietly summarize x3
test x1 = r(mean) * x2
scalar t_mlhs_df = r(df)
scalar t_mlhs_drop = r(dropped_1)

test x1 = 1, notest
scalar t_nt_fmiss = missing(r(F))

* 5. dfbeta: model order, dedup, stub(), i.g, label, VCE before weights, logit r(301)
quietly regress y x1 x2 x3
dfbeta x3 x1 x1, stub(MYDF)
scalar df_lbl1_ok = ("`: variable label MYDF1'" == "DFBETA, x1")
scalar df_lbl2_ok = ("`: variable label MYDF2'" == "DFBETA, x3")
capture confirm variable MYDF3
scalar df_no3 = (_rc != 0)
summarize MYDF1
scalar df_m1_max = r(max)

quietly regress y x1 x2 i.grp
dfbeta i.grp
scalar df_ig_lbl = ("`: variable label _dfbeta_1'" == "DFBETA, 2.grp")

quietly regress y x1 x2 [pw=w]
capture dfbeta
scalar df_pw_rc = _rc
quietly logit yb x1 x2
capture dfbeta
scalar df_log_rc = _rc

* 6. qreg duplicate vce() + user program `sc` shadowing short scatter abbreviation
capture qreg y x1 x2, vce(robust) vce(iid)
scalar qr_dup_rc = _rc

capture program drop sc
program define sc
    scalar sc_user_ran = 42
end
sc
scalar sc_prog_ok = sc_user_ran

* @OBSERVE
"#;

    let mut keys = script_scalars(script);
    // Only feeds sc_prog_ok.
    keys.retain(|k| k != "scalar(sc_user_ran)");
    let case = DiffCase::new(
        "crater_m3a_r4_survival_stepwise_margins_postest_and_dfbeta_parity",
        script,
    )
    .require_scalars(counted(55, keys))
    .require_matrices(["sw_if_b", "mg_r1", "mg_r2", "mg_r3", "mg_l1"])
    .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3a R4 survival/stepwise/margins/postest/dfbeta parity must match StataNow/SE 19.5",
    );
}

#[test]
fn crater_m3a_r5_survival_repeatable_options_and_width0_parity() {
    let script = r#"
clear all
set obs 60
gen double u1 = mod(_n*_n*_n*7919 + _n*_n*104729 + 1299709*_n, 65537)/65537
gen double u2 = mod(_n*_n*_n*6151 + _n*_n*86243 + 999983*_n + 17, 65521)/65521
gen double x = 2*u1 - 1
gen double y = 1 + 2*x + u2
gen int g = 1 + mod(_n, 3)
gen double dur = 1 + mod(_n, 10)
gen byte fail = mod(_n, 3) != 0
set graphics off

stset dur, failure(fail)

* 1. Repeatable standard twoway options on sts graph (plain, by(g), hazard)
capture sts graph, title("a") title(, size(small)) subtitle("s1") subtitle("s2") note("n1") note("n2") caption("c1") caption("c2") xtitle("x1") xtitle("x2") ytitle("y1") ytitle(, size(small)) xlabel(0(2)10) xlabel(, grid) ylabel(0(.25)1) ylabel(, angle(0)) xscale(range(0 12)) xscale(noline) yscale(range(0 1)) yscale(log) legend(order(1 "A")) legend(pos(6)) xtick(0(2)10) xtick(0(5)10) xmtick(0(1)10) xmtick(0(5)10) graphregion(color(white)) graphregion(margin(zero)) plotregion(color(white)) plotregion(margin(zero)) t1title("t1") t1title("t2")
scalar sg_rep_rc = _rc
capture graph drop _all

capture sts graph, by(g) title("a") title("b") xlabel(0(2)10) xlabel(, grid) legend(off) legend(on)
scalar sgb_rep_rc = _rc
capture graph drop _all

capture sts graph, hazard width(0) title("a") title("b") xlabel(0(2)10) xlabel(, grid)
scalar sgh_w0_rc = _rc
capture graph drop _all

* Single-use options still reject repeats with r(198)
capture sts graph, xsize(4) xsize(5)
scalar sg_xs2_rc = _rc
capture sts graph, ysize(4) ysize(5)
scalar sg_ys2_rc = _rc
capture sts graph, scheme(s1mono) scheme(s2color)
scalar sg_sc2_rc = _rc
capture sts graph, aspectratio(1) aspectratio(2)
scalar sg_as2_rc = _rc
capture sts graph, scale(1) scale(1.2)
scalar sg_sl2_rc = _rc
capture sts graph, nodraw nodraw
scalar sg_nd2_rc = _rc
capture graph drop _all

* Existing saving() file with addplot() returns r(602) and preserves file
file open fh using "r5_sg_exist.gph", write text replace
file write fh "ORIGINAL" _n
file close fh
capture sts graph, saving("r5_sg_exist.gph") addplot(scatter y x)
scalar sg_ap602_rc = _rc
file open fh using "r5_sg_exist.gph", read
file read fh line
file close fh
scalar sg_ap602_kept = ("`line'" == "ORIGINAL")

* 2. Repeatable standard twoway options + lpattern() + width(0) on stcurve
quietly stcox x
capture stcurve, survival title("a") title(, size(small)) xlabel(0(2)10) xlabel(, grid) legend(order(1 "A")) legend(pos(6)) lpattern(dash) lpattern(solid)
scalar sc_rep_rc = _rc
capture graph drop _all

capture stcurve, hazard width(0) outfile("r5_w0.dta", replace) title("h1") title("h2")
scalar sc_w0_rc = _rc
capture stcurve, hazard outfile("r5_wdef.dta", replace)
scalar sc_wdef_rc = _rc
capture stcurve, hazard width(0) width(2)
scalar sc_wdup_rc = _rc
capture stcurve, survival xsize(4) xsize(5)
scalar sc_xs2_rc = _rc
capture graph drop _all

preserve
use "r5_w0.dta", clear
quietly summarize haz1
scalar sc_w0_N = r(N)
scalar sc_w0_mean = r(mean)
use "r5_wdef.dta", clear
quietly summarize haz1
scalar sc_wdef_N = r(N)
scalar sc_wdef_mean = r(mean)
restore

* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m3a_r5_survival_repeatable_options_and_width0_parity",
        script,
    )
    .require_scalars(counted(20, script_scalars(script)))
    .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M3a R5 survival repeatable options and width(0) parity must match StataNow/SE 19.5",
    );
}
