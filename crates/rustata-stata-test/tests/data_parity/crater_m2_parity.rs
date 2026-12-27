//! Clean-room synthetic differential parity tests for Crater M2 Dev hardening:
//! nonparametric & hypothesis tests (`ranksum`, `kwallis`, `median`, `spearman`, `prtest`,
//! `prtesti`, `bitest`, `bitesti`, `ci`, `ameans`, `swilk`), panel descriptives & unit-root tests
//! (`xtsum`, `xtdescribe`, `dfuller`), `putexcel` round-trip, `egen concat()`, `ksmirnov` with
//! `if ==`, `levels`, `by: pwcorr`/`tab1`, weighted `tabulate, summarize()`, `input`, legacy
//! `for`, `translate`, and `twoway hist`/`rspike`/`xtline`.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, scalar_key};

#[test]
fn crater_m2_nonparam_and_hypothesis_tests() {
    let script = r#"
clear all
set obs 40
gen int grp2 = cond(_n <= 20, 0, 1)
gen int grp3 = mod(_n - 1, 3) + 1
gen double x = 10 + 1.5 * grp2 + 0.4 * mod(_n * 7, 11) + 0.2 * sin(_n)
* Introduce deliberate ties to test tie-adjusted variance formulas.
replace x = 11.5 if _n == 3 | _n == 4 | _n == 23
gen double y = 2.0 + 0.8 * x + 0.7 * cos(_n * 1.3)
gen double z = 5.0 - 0.3 * x + 0.5 * mod(_n, 5)
gen byte b1 = mod(_n, 3) != 0
gen byte b2 = mod(_n + 1, 4) != 0
gen double pos = 2.0 + abs(x - 8.0)

* ranksum (with ties + porder)
ranksum x, by(grp2) porder
scalar rs_N1 = r(N_1)
scalar rs_N2 = r(N_2)
scalar rs_sum = r(sum_obs)
scalar rs_exp = r(sum_exp)
scalar rs_z = r(z)
scalar rs_var = r(Var_a)
scalar rs_p = r(p)
scalar rs_porder = r(porder)

* kwallis
kwallis x, by(grp3)
scalar kw_df = r(df)
scalar kw_c2 = r(chi2)
scalar kw_c2a = r(chi2_adj)

* median
median x, by(grp2)
scalar med_N = r(N)
scalar med_p50 = r(p50)
scalar med_c2 = r(chi2)
scalar med_p = r(p)
scalar med_c2c = r(chi2_cc)
scalar med_pc = r(p_cc)

* spearman (2-var and 3-var matrix mode)
spearman x y
scalar sp_N = r(N)
scalar sp_rho = r(rho)
scalar sp_p = r(p)
scalar sp_pt = r(p_tdist)
scalar sp_k = r(kurtosis)
spearman x y z, stats(rho p)
matrix sp_Rho = r(Rho)
matrix sp_P = r(P)

* prtest (one-sample, by-group, two-variable) + prtesti
prtest b1 == 0.6
scalar pr1_N = r(N)
scalar pr1_P = r(P)
scalar pr1_z = r(z)
scalar pr1_p = r(p)
prtest b1, by(grp2)
scalar pr2_N1 = r(N_1)
scalar pr2_N2 = r(N_2)
scalar pr2_P1 = r(P_1)
scalar pr2_P2 = r(P_2)
scalar pr2_z = r(z)
scalar pr2_p = r(p)
prtest b1 == b2
scalar pr3_z = r(z)
scalar pr3_p = r(p)
prtesti 50 0.4 60 0.55
scalar pri_z = r(z)
scalar pri_p = r(p)

* bitest + bitesti
bitest b1 == 0.5
scalar bt_N = r(N)
scalar bt_k = r(k)
scalar bt_pu = r(p_u)
scalar bt_pl = r(p_l)
scalar bt_p = r(p)
bitesti 20 14 0.5
scalar bti_pu = r(p_u)
scalar bti_pl = r(p_l)
scalar bti_p = r(p)

* ci means / proportions / variances
ci means x
scalar cim_N = r(N)
scalar cim_m = r(mean)
scalar cim_se = r(se)
scalar cim_lb = r(lb)
scalar cim_ub = r(ub)
ci proportions b1, exact
scalar cip_p = r(proportion)
scalar cip_lb = r(lb)
scalar cip_ub = r(ub)
ci variances x
scalar civ_sd = r(sd)
scalar civ_lb = r(lb)
scalar civ_ub = r(ub)

* ameans / gmeans / hmeans
ameans pos
scalar am_N = r(N)
scalar am_m = r(mean)
scalar am_mg = r(mean_g)
scalar am_mh = r(mean_h)
scalar am_lb = r(lb)
scalar am_ub = r(ub)
scalar am_lbg = r(lb_g)
scalar am_ubg = r(ub_g)
scalar am_lbh = r(lb_h)
scalar am_ubh = r(ub_h)

* swilk
swilk y
scalar sw_N = r(N)
scalar sw_W = r(W)
scalar sw_V = r(V)
scalar sw_z = r(z)
scalar sw_p = r(p)

* bitest single `=`
bitest b1 = 0.5
scalar bt_eq_p = r(p)

* sdtest (one-sample, by-group, two-variable) + sdtesti
sdtest x == 1.2
scalar sd1_c2 = r(chi2)
scalar sd1_p = r(p)
sdtest x, by(grp2)
scalar sdby_F = r(F)
scalar sdby_p = r(p)
sdtest x == y
scalar sd2_F = r(F)
scalar sd2_p = r(p)
sdtesti 20 . 1.5 25 . 1.1
scalar sdi_F = r(F)
scalar sdi_p = r(p)

* oneway ANOVA + Bartlett
oneway x grp3
scalar ow_N = r(N)
scalar ow_dfm = r(df_m)
scalar ow_dfr = r(df_r)
scalar ow_mss = r(mss)
scalar ow_rss = r(rss)
scalar ow_F = r(F)
scalar ow_bart = r(chi2bart)

* signtest
signtest x = y
scalar st_pos = r(N_pos)
scalar st_neg = r(N_neg)
scalar st_tie = r(N_tie)
scalar st_p2 = r(p_2)

* pcorr
pcorr z x y
scalar pc_N = r(N)
scalar pc_df = r(df)
matrix pc_mat = r(p_corr)
matrix psp_mat = r(sp_corr)

* @OBSERVE
"#;

    let case = DiffCase::new("crater_m2_nonparam_and_hypothesis_tests", script)
        .require_scalars([
            scalar_key::scalar("rs_N1"),
            scalar_key::scalar("rs_N2"),
            scalar_key::scalar("rs_sum"),
            scalar_key::scalar("rs_exp"),
            scalar_key::scalar("rs_z"),
            scalar_key::scalar("rs_var"),
            scalar_key::scalar("rs_p"),
            scalar_key::scalar("rs_porder"),
            scalar_key::scalar("kw_df"),
            scalar_key::scalar("kw_c2"),
            scalar_key::scalar("kw_c2a"),
            scalar_key::scalar("med_N"),
            scalar_key::scalar("med_p50"),
            scalar_key::scalar("med_c2"),
            scalar_key::scalar("med_p"),
            scalar_key::scalar("med_c2c"),
            scalar_key::scalar("med_pc"),
            scalar_key::scalar("sp_N"),
            scalar_key::scalar("sp_rho"),
            scalar_key::scalar("sp_p"),
            scalar_key::scalar("sp_pt"),
            scalar_key::scalar("sp_k"),
            scalar_key::scalar("pr1_N"),
            scalar_key::scalar("pr1_P"),
            scalar_key::scalar("pr1_z"),
            scalar_key::scalar("pr1_p"),
            scalar_key::scalar("pr2_N1"),
            scalar_key::scalar("pr2_N2"),
            scalar_key::scalar("pr2_P1"),
            scalar_key::scalar("pr2_P2"),
            scalar_key::scalar("pr2_z"),
            scalar_key::scalar("pr2_p"),
            scalar_key::scalar("pr3_z"),
            scalar_key::scalar("pr3_p"),
            scalar_key::scalar("pri_z"),
            scalar_key::scalar("pri_p"),
            scalar_key::scalar("bt_N"),
            scalar_key::scalar("bt_k"),
            scalar_key::scalar("bt_pu"),
            scalar_key::scalar("bt_pl"),
            scalar_key::scalar("bt_p"),
            scalar_key::scalar("bti_pu"),
            scalar_key::scalar("bti_pl"),
            scalar_key::scalar("bti_p"),
            scalar_key::scalar("cim_N"),
            scalar_key::scalar("cim_m"),
            scalar_key::scalar("cim_se"),
            scalar_key::scalar("cim_lb"),
            scalar_key::scalar("cim_ub"),
            scalar_key::scalar("cip_p"),
            scalar_key::scalar("cip_lb"),
            scalar_key::scalar("cip_ub"),
            scalar_key::scalar("civ_sd"),
            scalar_key::scalar("civ_lb"),
            scalar_key::scalar("civ_ub"),
            scalar_key::scalar("am_N"),
            scalar_key::scalar("am_m"),
            scalar_key::scalar("am_mg"),
            scalar_key::scalar("am_mh"),
            scalar_key::scalar("am_lb"),
            scalar_key::scalar("am_ub"),
            scalar_key::scalar("am_lbg"),
            scalar_key::scalar("am_ubg"),
            scalar_key::scalar("am_lbh"),
            scalar_key::scalar("am_ubh"),
            scalar_key::scalar("sw_N"),
            scalar_key::scalar("sw_W"),
            scalar_key::scalar("sw_V"),
            scalar_key::scalar("sw_z"),
            scalar_key::scalar("sw_p"),
            scalar_key::scalar("bt_eq_p"),
            scalar_key::scalar("sd1_c2"),
            scalar_key::scalar("sd1_p"),
            scalar_key::scalar("sdby_F"),
            scalar_key::scalar("sdby_p"),
            scalar_key::scalar("sd2_F"),
            scalar_key::scalar("sd2_p"),
            scalar_key::scalar("sdi_F"),
            scalar_key::scalar("sdi_p"),
            scalar_key::scalar("ow_N"),
            scalar_key::scalar("ow_dfm"),
            scalar_key::scalar("ow_dfr"),
            scalar_key::scalar("ow_mss"),
            scalar_key::scalar("ow_rss"),
            scalar_key::scalar("ow_F"),
            scalar_key::scalar("ow_bart"),
            scalar_key::scalar("st_pos"),
            scalar_key::scalar("st_neg"),
            scalar_key::scalar("st_tie"),
            scalar_key::scalar("st_p2"),
            scalar_key::scalar("pc_N"),
            scalar_key::scalar("pc_df"),
        ])
        .require_matrices(["sp_Rho", "sp_P", "pc_mat", "psp_mat"])
        .tolerances(1e-6, 1e-5);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M2 nonparametric and hypothesis tests must match Stata/SE 19.5");
}

#[test]
fn crater_m2_panel_desc_and_dfuller() {
    let script = r#"
clear all
set obs 60
gen int id = ceil(_n / 6)
gen int t = mod(_n - 1, 6) + 1
gen double y = 3.0 + 0.5 * id + 0.4 * sin(_n * 0.9) + 0.2 * t
* Unbalanced panel: drop two observations.
drop if _n == 6 | _n == 19
xtset id t

xtsum y
scalar xs_N = r(N)
scalar xs_n = r(n)
scalar xs_Tbar = r(Tbar)
scalar xs_mean = r(mean)
scalar xs_sd = r(sd)
scalar xs_sdb = r(sd_b)
scalar xs_sdw = r(sd_w)
scalar xs_min = r(min)
scalar xs_max = r(max)
scalar xs_minb = r(min_b)
scalar xs_maxb = r(max_b)
scalar xs_minw = r(min_w)
scalar xs_maxw = r(max_w)

xtdescribe
scalar xd_N = r(N)
scalar xd_mean = r(mean)
scalar xd_sd = r(sd)
scalar xd_min = r(min)
scalar xd_max = r(max)
scalar xd_p50 = r(p50)

* dfuller on a synthetic stationary/AR(1) series (default, lags, trend, noconstant, drift)
clear
set obs 80
gen int time = _n
tsset time
gen double z = 0
replace z = 0.65 * z[_n - 1] + sin(_n * 0.7) + 0.3 * cos(_n * 1.9) in 2/80

dfuller z
scalar df0_N = r(N)
scalar df0_Zt = r(Zt)
scalar df0_p = r(p)
scalar df0_cv1 = r(cv1)
scalar df0_cv5 = r(cv5)
scalar df0_cv10 = r(cv10)

dfuller z, lags(2) trend
scalar df1_N = r(N)
scalar df1_Zt = r(Zt)
scalar df1_p = r(p)
scalar df1_cv5 = r(cv5)

dfuller z, noconstant lags(1)
scalar df2_N = r(N)
scalar df2_Zt = r(Zt)
scalar df2_p = r(p)
scalar df2_cv5 = r(cv5)

dfuller z, drift lags(1)
scalar df3_N = r(N)
scalar df3_Zt = r(Zt)
scalar df3_p = r(p)
scalar df3_cv5 = r(cv5)

* pperron (default and trend + explicit lags)
pperron z
scalar pp0_N = r(N)
scalar pp0_lags = r(lags)
scalar pp0_Zrho = r(Zrho)
scalar pp0_Zt = r(Zt)
scalar pp0_p = r(p)

pperron z, trend lags(3)
scalar pp1_N = r(N)
scalar pp1_Zrho = r(Zrho)
scalar pp1_Zt = r(Zt)
scalar pp1_p = r(p)

* @OBSERVE
"#;

    let case = DiffCase::new("crater_m2_panel_desc_and_dfuller", script)
        .require_scalars([
            scalar_key::scalar("xs_N"),
            scalar_key::scalar("xs_n"),
            scalar_key::scalar("xs_Tbar"),
            scalar_key::scalar("xs_mean"),
            scalar_key::scalar("xs_sd"),
            scalar_key::scalar("xs_sdb"),
            scalar_key::scalar("xs_sdw"),
            scalar_key::scalar("xs_min"),
            scalar_key::scalar("xs_max"),
            scalar_key::scalar("xs_minb"),
            scalar_key::scalar("xs_maxb"),
            scalar_key::scalar("xs_minw"),
            scalar_key::scalar("xs_maxw"),
            scalar_key::scalar("xd_N"),
            scalar_key::scalar("xd_mean"),
            scalar_key::scalar("xd_sd"),
            scalar_key::scalar("xd_min"),
            scalar_key::scalar("xd_max"),
            scalar_key::scalar("xd_p50"),
            scalar_key::scalar("df0_N"),
            scalar_key::scalar("df0_Zt"),
            scalar_key::scalar("df0_p"),
            scalar_key::scalar("df0_cv1"),
            scalar_key::scalar("df0_cv5"),
            scalar_key::scalar("df0_cv10"),
            scalar_key::scalar("df1_N"),
            scalar_key::scalar("df1_Zt"),
            scalar_key::scalar("df1_p"),
            scalar_key::scalar("df1_cv5"),
            scalar_key::scalar("df2_N"),
            scalar_key::scalar("df2_Zt"),
            scalar_key::scalar("df2_p"),
            scalar_key::scalar("df2_cv5"),
            scalar_key::scalar("df3_N"),
            scalar_key::scalar("df3_Zt"),
            scalar_key::scalar("df3_p"),
            scalar_key::scalar("df3_cv5"),
            scalar_key::scalar("pp0_N"),
            scalar_key::scalar("pp0_lags"),
            scalar_key::scalar("pp0_Zrho"),
            scalar_key::scalar("pp0_Zt"),
            scalar_key::scalar("pp0_p"),
            scalar_key::scalar("pp1_N"),
            scalar_key::scalar("pp1_Zrho"),
            scalar_key::scalar("pp1_Zt"),
            scalar_key::scalar("pp1_p"),
        ])
        .tolerances(1e-5, 1e-4);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M2 xtsum, xtdescribe, and dfuller must match Stata/SE 19.5");
}

#[test]
fn crater_m2_putexcel_concat_input_for_and_utils() {
    let script = r#"
clear all
* clear* alias
set obs 3
gen ztmp = _n
clear*
* input inline data
input double id str6 tag double val
1 "alpha" 10.5
2 "beta"  20.0
3 "gamma" .
4 "delta" 40.5
end
scalar inp_N = _N
scalar inp_v4 = val[4]
gen str6 tag_copy = tag

* egen concat() with punct, decode, format
label define idlbl 1 "one" 2 "two" 3 "three" 4 "four"
label values id idlbl
egen c_plain = concat(id tag)
egen c_punct = concat(id tag), punct("_")
egen c_decode = concat(id tag), punct("-") decode
egen c_fmt = concat(val), format(%5.1f)

* levels alias
levels id, local(lv)
gen str32 lv_str = "`lv'" in 1

* legacy for (varlist, parallel lists, numlist)
gen double a = id * 2
gen double b = id * 3
for var a b: gen double X_sq = X * X
for any p q \ num 10 20: gen double X = Y + id
scalar for_a4 = a_sq[4]
scalar for_b4 = b_sq[4]
scalar for_p1 = p[1]
scalar for_q4 = q[4]

* ksmirnov with `if g == 1 | g == 2, by(g)` (previously misread `==` as `= exp`)
preserve
clear
set obs 24
gen int g = mod(_n - 1, 3) + 1
gen double x = g * 2.0 + sin(_n)
ksmirnov x if g == 1 | g == 2, by(g)
scalar ks_D = r(D)
scalar ks_p = r(p)

* weighted tabulate, summarize()
gen double w = mod(_n, 3) + 1
tabulate g [aw=w], summarize(x)
tabulate g [fw=w], summarize(x)

* by: pwcorr and by: tab1
by g, sort: pwcorr x w
scalar by_pw_rho = r(rho)
by g, sort: tab1 g
restore

* putexcel round-trip via import excel
matrix M = (1.5, 2.5 \ 3.5, 4.5)
matrix rownames M = r1 r2
matrix colnames M = c1 c2
putexcel set "m2_out.xlsx", sheet("Summary") replace
putexcel A1 = "Title" B1 = (2 + 3.5)
putexcel A2 = matrix(M), names
putexcel save

preserve
import excel using "m2_out.xlsx", sheet("Summary") clear
scalar xl_N = _N
gen str16 xl_a1 = A[1] in 1
scalar xl_b1 = real(B[1])
scalar xl_m22 = real(C[4])
restore

* translate SMCL to plain text
file open sm using "m2_in.smcl", write replace
file write sm "{smcl}" _n "{txt}Hello {bf:world}{hline 5}" _n
file close sm
translate "m2_in.smcl" "m2_out.txt", replace
confirm file "m2_out.txt"
scalar tr_ok = _rc

* @OBSERVE
"#;

    let case = DiffCase::new("crater_m2_putexcel_concat_input_for_and_utils", script)
        .require_scalars([
            scalar_key::scalar("inp_N"),
            scalar_key::scalar("inp_v4"),
            scalar_key::scalar("for_a4"),
            scalar_key::scalar("for_b4"),
            scalar_key::scalar("for_p1"),
            scalar_key::scalar("for_q4"),
            scalar_key::scalar("ks_D"),
            scalar_key::scalar("ks_p"),
            scalar_key::scalar("by_pw_rho"),
            scalar_key::scalar("xl_N"),
            scalar_key::scalar("xl_b1"),
            scalar_key::scalar("xl_m22"),
            scalar_key::scalar("tr_ok"),
        ])
        .compare_dataset(true)
        .tolerances(1e-7, 1e-6);

    run_case_from_env(&case, &GoldenStore::workspace_default()).expect(
        "M2 putexcel, egen concat, input, for, ksmirnov, and utils must match Stata/SE 19.5",
    );
}

#[test]
fn crater_m2_twoway_hist_rspike_and_xtline() {
    let script = r#"
clear all
set obs 30
gen int id = ceil(_n / 10)
gen int t = mod(_n - 1, 10) + 1
gen double x = 1.5 * t + 0.5 * sin(_n) + id
gen double lo = x - 0.5
gen double hi = x + 0.5
xtset id t

twoway (hist x, bin(6) density)
scalar rc_hist = _rc
twoway (rspike lo hi t if id == 1)
scalar rc_rspike = _rc
xtline x
scalar rc_xtline = _rc
xtline x, overlay
scalar rc_xtline_ov = _rc
keep if id == 1
tsset t
twoway (tsline x)
scalar rc_tsline = _rc

* @OBSERVE
"#;

    let case = DiffCase::new("crater_m2_twoway_hist_rspike_and_xtline", script)
        .require_scalars([
            scalar_key::scalar("rc_hist"),
            scalar_key::scalar("rc_rspike"),
            scalar_key::scalar("rc_xtline"),
            scalar_key::scalar("rc_xtline_ov"),
            scalar_key::scalar("rc_tsline"),
        ])
        .tolerances(1e-9, 1e-9);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M2 twoway hist, rspike, and xtline must succeed cleanly");
}

#[test]
fn crater_m2_r2_ts_nonparam_data_regressions() {
    let script = r#"
clear all

* 1. dfuller on xtset panel data with if id==2 matches single-panel tsset, rejects multi-panel
set obs 240
gen int id = 1 + (_n > 80) + (_n > 160)
bysort id: gen int t = _n
gen double e = mod(_n * _n * 31 + 17 * _n, 101) / 101 - 0.5
gen double y = 0
bysort id (t): replace y = 0.6 * y[_n - 1] + e + 0.5 * id if _n > 1
xtset id t
capture dfuller y
scalar df_multi_rc = _rc
dfuller y if id == 2
scalar df_p2_Zt = r(Zt)
scalar df_p2_p = r(p)
preserve
keep if id == 2
tsset t
dfuller y
scalar df_iso_Zt = r(Zt)
scalar df_iso_p = r(p)
restore

* 2. MacKinnon p-value monotonicity for large negative Zt & pperron pre-sample lag with if
clear
set obs 1200
gen int time = _n
tsset time
gen double r = mod(_n * _n * 31 + 17 * _n, 1009) / 1009 - 0.5 + 0.1 * mod(_n * 7919, 97) / 97
dfuller r
scalar df_big_Zt = r(Zt)
scalar df_big_p = r(p)
pperron r
scalar pp_big_Zt = r(Zt)
scalar pp_big_p = r(pval)

gen double rw = sum(r - 0.05)
pperron rw if time > 100 & time <= 400
scalar pp_if_N = r(N)
scalar pp_if_Zrho = r(Zrho)
scalar pp_if_Zt = r(Zt)
scalar pp_if_p = r(pval)

* 3. swilk ties & small-n (n=10) r(V), spearman skewed ties (n=9, n=14), signtest n=60
clear
set obs 120
gen int ord5 = 1 + mod(_n * 7, 5)
swilk ord5
scalar sw_tie_W = r(W)
scalar sw_tie_p = r(p)

gen double z10 = _n * _n * 0.1 + mod(_n, 3)
swilk z10 in 1/10
scalar sw10_W = r(W)
scalar sw10_V = r(V)
scalar sw10_z = r(z)
scalar sw10_p = r(p)

gen int tA = mod(_n * 7, 4)
gen int tB = floor((tA + mod(_n, 5)) / 3)
spearman tA tB in 1/9
scalar sp9_rho = r(rho)
scalar sp9_p = r(p)
scalar sp9_pl = r(p_l)
scalar sp9_pu = r(p_u)
scalar sp9_sk = r(skewness)
spearman tA tB in 1/14
scalar sp14_rho = r(rho)
scalar sp14_p = r(p)

* 4. ci agresti/jeffreys/variances sd/empty sample, ameans fw & add() only, prtesti/prtest validation
gen byte d = mod(_n * 3 + floor(_n / 7), 5) < 2
gen byte grp2 = mod(_n, 2)
gen double x1 = mod(5 * _n, 11) * 0.3 + 0.05 * _n
gen double y1 = 1.5 + 0.8 * x1 + sin(_n * 0.9)
gen double pos = 0.5 + abs(y1)
gen int fw = 1 + mod(_n, 3)

ci proportions d, agresti
scalar cia_lb = r(lb)
scalar cia_ub = r(ub)
ci proportions d, jeffreys
scalar cij_lb = r(lb)
scalar cij_ub = r(ub)
ci variances y1, sd
scalar civsd_lb = r(lb)
scalar civsd_ub = r(ub)
ci means y1 if _n > 1000
scalar ciemp_N = r(N)
scalar ciemp_m = r(mean)

ameans pos [fw=fw]
scalar amfw_N = r(N)
scalar amfw_m = r(mean)
scalar amfw_mg = r(mean_g)
ameans pos, add(10) only
scalar amonly_m = r(mean)

capture prtest x1 == 0.5
scalar pr_nonbin_rc = _rc
capture prtest d, by(grp2) reverse
scalar pr_rev_rc = _rc
capture prtesti 10 0.5 10 1.2
scalar pri_bad_rc = _rc

* 5. pcorr collinear omission (larger-variance regressor kept, full k rows in r(p_corr))
gen double xx = 10 + 1.5 * grp2 + 0.4 * mod(_n * 7, 11) + 0.2 * sin(_n)
gen double xc = 2.0 * abs(xx - 8.0)
gen byte b2 = mod(_n * 5, 7) < 3
gen double yy = 1 + 0.5 * xx + cos(_n * 1.1) + 0.3 * b2
pcorr yy xx xc b2
matrix pc_col = r(p_corr)
scalar pc_col_df = r(df)

* 6. signtest n=60 exact binomial
preserve
clear
set obs 60
gen byte sa = 1
gen byte sb = 0
signtest sa = sb
scalar sg60_p = r(p)
scalar sg60_pos = r(N_pos)
restore

* 7. tabulate [fw] with zero weight + legacy for validation & dryrun
preserve
clear
set obs 5
gen int g = mod(_n, 2)
gen double vx = _n * 10
gen int wz = cond(_n == 1, 0, 2)
capture tabulate g [fw=wz], summarize(vx)
scalar tab_fw0_rc = _rc
restore

capture for any a b \ num 1 2 3: display "X"
scalar for_uneq_rc = _rc
local dry_hits = 0
for any a b, dryrun: display "X"
scalar for_dry_rc = _rc

* 8. egen concat %9.0g formatting, duplicate vars, maxlength only on decode
clear
set obs 3
gen double v = 0.5
replace v = 123456789 in 2
replace v = 2000000000 in 3
gen float f = 0.1
gen str4 s = "ab"
replace s = "cdef" in 2
egen k = concat(v)
egen kf = concat(f)
egen kdup = concat(s s), punct("-")
egen kml = concat(s), maxlength(2)
global c_v1 = k[1]
global c_v2 = k[2]
global c_v3 = k[3]
global c_f1 = kf[1]
global c_dup = kdup[1]
global c_ml = kml[2]

* 9. inline input: str3 width preservation, short-row drop, uppercase END as data
clear
input str3 name a b
"abcdef" 1 2
"xy" 3
"END" 5 6
end
scalar inp_N = _N
scalar inp_alast = a[_N]
global inp_type : type name
global inp_n1 = name[1]
global inp_n2 = name[2]
gen str20 chk_v1 = "$c_v1"
gen str20 chk_v2 = "$c_v2"
gen str20 chk_v3 = "$c_v3"
gen str20 chk_f1 = "$c_f1"
gen str20 chk_dup = "$c_dup"
gen str20 chk_ml = "$c_ml"
gen str10 chk_type = "$inp_type"

* @OBSERVE
"#;

    let case = DiffCase::new("crater_m2_r2_ts_nonparam_data_regressions", script)
        .require_scalars([
            scalar_key::scalar("df_multi_rc"),
            scalar_key::scalar("df_p2_Zt"),
            scalar_key::scalar("df_p2_p"),
            scalar_key::scalar("df_iso_Zt"),
            scalar_key::scalar("df_iso_p"),
            scalar_key::scalar("df_big_Zt"),
            scalar_key::scalar("df_big_p"),
            scalar_key::scalar("pp_big_Zt"),
            scalar_key::scalar("pp_big_p"),
            scalar_key::scalar("pp_if_N"),
            scalar_key::scalar("pp_if_Zrho"),
            scalar_key::scalar("pp_if_Zt"),
            scalar_key::scalar("pp_if_p"),
            scalar_key::scalar("sw_tie_W"),
            scalar_key::scalar("sw_tie_p"),
            scalar_key::scalar("sw10_W"),
            scalar_key::scalar("sw10_V"),
            scalar_key::scalar("sw10_z"),
            scalar_key::scalar("sw10_p"),
            scalar_key::scalar("sp9_rho"),
            scalar_key::scalar("sp9_p"),
            scalar_key::scalar("sp9_pl"),
            scalar_key::scalar("sp9_pu"),
            scalar_key::scalar("sp9_sk"),
            scalar_key::scalar("sp14_rho"),
            scalar_key::scalar("sp14_p"),
            scalar_key::scalar("cia_lb"),
            scalar_key::scalar("cia_ub"),
            scalar_key::scalar("cij_lb"),
            scalar_key::scalar("cij_ub"),
            scalar_key::scalar("civsd_lb"),
            scalar_key::scalar("civsd_ub"),
            scalar_key::scalar("ciemp_N"),
            scalar_key::scalar("ciemp_m"),
            scalar_key::scalar("amfw_N"),
            scalar_key::scalar("amfw_m"),
            scalar_key::scalar("amfw_mg"),
            scalar_key::scalar("amonly_m"),
            scalar_key::scalar("pr_nonbin_rc"),
            scalar_key::scalar("pr_rev_rc"),
            scalar_key::scalar("pri_bad_rc"),
            scalar_key::scalar("pc_col_df"),
            scalar_key::scalar("sg60_p"),
            scalar_key::scalar("sg60_pos"),
            scalar_key::scalar("tab_fw0_rc"),
            scalar_key::scalar("for_uneq_rc"),
            scalar_key::scalar("for_dry_rc"),
            scalar_key::scalar("inp_N"),
            scalar_key::scalar("inp_alast"),
        ])
        .require_matrices(["pc_col"])
        .compare_dataset(true)
        .tolerances(1e-6, 1e-5);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M2 R2 ts, nonparam, and data regressions must match Stata/SE 19.5");
}

#[test]
fn crater_m2_r2_putexcel_translate_and_fail_closed_guards() {
    use rustata_kernel::session::StataSession;
    use std::io::Read;

    let tmp = tempfile::tempdir().expect("tempdir");
    let xlsx = tmp.path().join("sentinel.xlsx");
    let xlsx2 = tmp.path().join("features.xlsx");
    let smcl = tmp.path().join("sample.smcl");
    let pdf = tmp.path().join("existing.pdf");
    std::fs::write(&smcl, "{txt}hello\n").expect("write smcl");
    std::fs::write(&pdf, b"KEEP_PDF_BYTES").expect("write pdf");

    let mut s = StataSession::new(tmp.path());
    s.run_script(&format!(
        r#"
putexcel set "{}", replace
putexcel A1 = "sentinel" B1 = 42
putexcel clear
putexcel set "{}", replace
"#,
        xlsx.display(),
        xlsx.display()
    ))
    .expect("putexcel initial write + deferred replace");

    // Failing putexcel assignments or unknown options must NOT overwrite sentinel.xlsx.
    let err = s
        .eval(r#"putexcel A1 = picture("img.png")"#)
        .expect_err("picture() must fail closed");
    assert_eq!(err.rc(), 199);
    let err = s
        .eval(r#"putexcel A1 = "ok", bogusopt"#)
        .expect_err("unknown putexcel option must fail");
    assert_eq!(err.rc(), 198);
    s.eval("putexcel clear").expect("putexcel clear");

    // Verify sentinel survived intact.
    {
        let file = std::fs::File::open(&xlsx).expect("open sentinel.xlsx");
        let mut zip = zip::ZipArchive::new(file).expect("zip");
        let mut all_xml = String::new();
        for name in ["xl/worksheets/sheet1.xml", "xl/sharedStrings.xml"] {
            if let Ok(mut entry) = zip.by_name(name) {
                let _ = entry.read_to_string(&mut all_xml);
            }
        }
        assert!(all_xml.contains("sentinel"), "sentinel.xlsx was clobbered");
    }

    // Verify formula <f>, blank removal (.), compound string expr, range fill, matrix transpose.
    s.run_script(&format!(
        r#"
matrix M = (1, 2 \ 3, 4)
putexcel set "{}", replace
putexcel A1 = 10 A2 = 20 A3 = formula("=SUM(A1:A2)") B1 = (("hi" + " ") + ("there" + "!")) C1 = 99
putexcel C1 = .
putexcel A5:C5 = "hdr"
putexcel E1 = matrix(M')
"#,
        xlsx2.display()
    ))
    .expect("putexcel features");
    {
        let file = std::fs::File::open(&xlsx2).expect("open features.xlsx");
        let mut zip = zip::ZipArchive::new(file).expect("zip");
        let mut sh = String::new();
        zip.by_name("xl/worksheets/sheet1.xml")
            .expect("sheet1")
            .read_to_string(&mut sh)
            .expect("read sheet1");
        let mut ss = String::new();
        if let Ok(mut entry) = zip.by_name("xl/sharedStrings.xml") {
            let _ = entry.read_to_string(&mut ss);
        }
        assert!(sh.contains("<f>SUM(A1:A2)</f>"), "missing OOXML <f>: {sh}");
        assert!((sh.clone() + &ss).contains("hi there!"), "missing concat");
        assert!(!sh.contains(">99<"), "C1 = . failed to clear cell");
        assert!(sh.contains("r=\"A5\"") && sh.contains("r=\"B5\"") && sh.contains("r=\"C5\""));
        assert!(sh.contains("r=\"E2\"") && sh.contains("<v>2</v>"));
    }

    // translate to .ps must fail closed with r(199) without touching existing destination file,
    // while smcl -> .pdf writes a valid PDF document.
    let ps = pdf.with_extension("ps");
    std::fs::write(&ps, b"KEEP_PS_BYTES").expect("write ps sentinel");
    let err = s
        .eval(&format!(
            r#"translate "{}" "{}", replace"#,
            smcl.display(),
            ps.display()
        ))
        .expect_err("translate to .ps must fail closed");
    assert_eq!(err.rc(), 199);
    assert_eq!(
        std::fs::read(&ps).expect("read ps"),
        b"KEEP_PS_BYTES",
        "translate clobbered existing ps before failing closed"
    );
    s.eval(&format!(
        r#"translate "{}" "{}", replace"#,
        smcl.display(),
        pdf.display()
    ))
    .expect("translate smcl to pdf");
    let pdf_bytes = std::fs::read(&pdf).expect("read pdf");
    assert!(
        pdf_bytes.starts_with(b"%PDF-1.4"),
        "translate to .pdf must emit valid PDF header"
    );

    // Fail-closed r(199) checks on unsupported nonparam options.
    s.run_script(
        r#"
clear
set obs 20
gen double y = _n + 0.5
gen byte b = mod(_n, 2)
gen int g = mod(_n, 2)
gen int cl = ceil(_n / 4)
"#,
    )
    .expect("setup");
    for cmd in [
        "swilk y, lnnormal",
        "prtest b, by(g) cluster(cl) rho(0.2)",
        "ci variances y, bonett",
        "spearman y b, exact",
    ] {
        let err = s.eval(cmd).expect_err(&format!("{cmd} must fail closed"));
        assert_eq!(err.rc(), 199, "{cmd}");
    }
}

#[test]
fn crater_m2_r3_swilk_pcorr_pperron_oneway_ci_regressions() {
    let script = r#"
clear all
set obs 60
gen double x1 = mod(7 * _n, 17) * 0.25 + 0.04 * _n
gen double x2 = mod(5 * _n, 13) * 0.30 - 0.8
gen double x1_dup = x1
gen int g3 = 1 + (_n > 10) + (_n > 30)
gen byte d1 = (g3 == 1)
gen byte d2 = (g3 == 2)
gen byte d3 = (g3 == 3)
gen int g3b = 1 + (_n > 20) + (_n > 50)
gen byte e1 = (g3b == 1)
gen byte e2 = (g3b == 2)
gen byte e3 = (g3b == 3)
gen double y = 2.0 + 0.9 * x1 - 0.5 * x2 + sin(_n * 0.7) + 0.4 * g3

* Asymmetric tied swilk + translation invariance + constant r(2000)
gen double bin_asym = (_n <= 20)
gen double bin_shift = bin_asym + 25
gen int score_int = round(40 + 10 * sin(_n * 0.8) + 5 * cos(_n * 1.9))
gen double rounded = round(10 + 2.5 * sin(_n * 1.1) + 0.05 * _n, 0.5)
gen double cval = 7
swilk bin_asym
scalar sw_ba_W = r(W)
scalar sw_ba_V = r(V)
scalar sw_ba_p = r(p)
swilk bin_shift
scalar sw_bs_W = r(W)
scalar sw_bs_p = r(p)
swilk score_int
scalar sw_sc_W = r(W)
scalar sw_sc_p = r(p)
swilk g3
scalar sw_g3_W = r(W)
scalar sw_g3_p = r(p)
swilk rounded in 1/12
scalar sw_r12_W = r(W)
scalar sw_r12_p = r(p)
capture swilk cval
scalar rc_sw_const = _rc

* Small heavily tied swilk samples (where centered m_ss makes num_phi and denom both negative)
preserve
clear
set obs 12
gen double x = 5
replace x = 100 in 1
swilk x
scalar sw_ext12_W = r(W)
scalar sw_ext12_p = r(p)
clear
set obs 9
gen double x = _n
replace x = 1 in 1/3
swilk x
scalar sw_ext9_W = r(W)
scalar sw_ext9_p = r(p)
clear
set obs 5
gen double x = (_n == 5)
swilk x
scalar sw_ext5_W = r(W)
scalar sw_ext5_p = r(p)

* Mixed-sign phi <= 0 cases (interior weights missing -> end-only W correlation)
clear
set obs 50
gen double x = 1 + (_n > 45) + (_n > 49)
swilk x
scalar sw_phi50_W = r(W)
scalar sw_phi50_p = r(p)
clear
set obs 12
gen double x = 1
replace x = 4 in 6/9
replace x = 9 in 10
replace x = 16 in 11
replace x = 25 in 12
swilk x
scalar sw_phi12_W = r(W)
scalar sw_phi12_p = r(p)
clear
set obs 6
gen double x = cond(_n <= 2, 1, cond(_n <= 5, 2, 3))
swilk x
scalar sw_phi6_W = r(W)
scalar sw_phi6_p = r(p)
clear
set obs 200
gen double x = (_n > 195) + (_n > 198)
swilk x
scalar sw_phi200_W = r(W)
scalar sw_phi200_p = r(p)
restore

* pcorr collinear omission matches regress (duplicate & dummy traps omitting d2 and e1) + option r(101)
pcorr y x1 x1_dup x2
matrix pc_dup = r(p_corr)
pcorr y d1 d2 d3
matrix pc_trap = r(p_corr)
pcorr y e1 e2 e3
matrix pc_trap_e = r(p_corr)
capture pcorr y x1 x2, sig
scalar rc_pc_opt = _rc

* pperron with if-gaps and missing-value gaps
preserve
clear
set obs 55
gen t = _n
gen double ys = sin(t * 0.8) + cos(t / 4) + t / 12
tsset t
pperron ys if mod(t, 6) != 0, lags(3)
scalar pp_if_N = r(N)
scalar pp_if_Zt = r(Zt)
scalar pp_if_Zrho = r(Zrho)
scalar pp_if_p = r(p)
replace ys = . in 25
pperron ys, lags(3)
scalar pp_gap_N = r(N)
scalar pp_gap_Zt = r(Zt)
scalar pp_gap_Zrho = r(Zrho)
scalar pp_gap_p = r(p)
restore

* oneway with missing option + weight validation
gen int gm = g3
replace gm = . in 5/9
gen double w_pos = mod(_n, 4) + 1
gen double w_frac = 1.5
oneway y gm, missing
scalar ow_m_N = r(N)
scalar ow_m_dfm = r(df_m)
scalar ow_m_F = r(F)
capture oneway y g3 [fw=w_frac]
scalar rc_ow_fw = _rc
capture oneway y g3 [pw=w_pos]
scalar rc_ow_pw = _rc

* ci proportions nonbinary/fractional -> missing, ci weight validation
gen double w_neg = cond(_n == 3, -1, 1)
gen byte y01 = mod(_n, 2)
capture ci proportions g3
scalar rc_ci_nonbin = _rc
scalar ci_nonbin_p = r(proportion)
capture ci proportions w_frac, wilson
scalar rc_ci_frac = _rc
scalar ci_frac_p = r(proportion)
capture ci means x1 [fw=w_frac]
scalar rc_ci_fw = _rc
capture ci means x1 [aw=w_neg]
scalar rc_ci_neg = _rc
capture ci proportions y01 [aw=w_pos]
scalar rc_ci_aw = _rc

* tabulate, summarize() and ci means with zero aw/iw weights
gen double w0 = cond(_n <= 5, 0, w_pos)
capture tabulate g3 [aw=w0], summarize(y)
scalar rc_tabs_aw0 = _rc
capture tabulate g3 [iw=w0], summarize(y)
scalar rc_tabs_iw0 = _rc
ci means y [aw=w0]
scalar ci_aw0_N = r(N)
scalar ci_aw0_m = r(mean)
scalar ci_aw0_se = r(se)

* @OBSERVE
"#;

    let case = DiffCase::new(
        "crater_m2_r3_swilk_pcorr_pperron_oneway_ci_regressions",
        script,
    )
    .require_scalars([
        scalar_key::scalar("sw_ba_W"),
        scalar_key::scalar("sw_ba_V"),
        scalar_key::scalar("sw_ba_p"),
        scalar_key::scalar("sw_bs_W"),
        scalar_key::scalar("sw_bs_p"),
        scalar_key::scalar("sw_sc_W"),
        scalar_key::scalar("sw_sc_p"),
        scalar_key::scalar("sw_g3_W"),
        scalar_key::scalar("sw_g3_p"),
        scalar_key::scalar("sw_r12_W"),
        scalar_key::scalar("sw_r12_p"),
        scalar_key::scalar("rc_sw_const"),
        scalar_key::scalar("sw_ext12_W"),
        scalar_key::scalar("sw_ext12_p"),
        scalar_key::scalar("sw_ext9_W"),
        scalar_key::scalar("sw_ext9_p"),
        scalar_key::scalar("sw_ext5_W"),
        scalar_key::scalar("sw_ext5_p"),
        scalar_key::scalar("sw_phi50_W"),
        scalar_key::scalar("sw_phi50_p"),
        scalar_key::scalar("sw_phi12_W"),
        scalar_key::scalar("sw_phi12_p"),
        scalar_key::scalar("sw_phi6_W"),
        scalar_key::scalar("sw_phi6_p"),
        scalar_key::scalar("sw_phi200_W"),
        scalar_key::scalar("sw_phi200_p"),
        scalar_key::scalar("rc_pc_opt"),
        scalar_key::scalar("pp_if_N"),
        scalar_key::scalar("pp_if_Zt"),
        scalar_key::scalar("pp_if_Zrho"),
        scalar_key::scalar("pp_if_p"),
        scalar_key::scalar("pp_gap_N"),
        scalar_key::scalar("pp_gap_Zt"),
        scalar_key::scalar("pp_gap_Zrho"),
        scalar_key::scalar("pp_gap_p"),
        scalar_key::scalar("ow_m_N"),
        scalar_key::scalar("ow_m_dfm"),
        scalar_key::scalar("ow_m_F"),
        scalar_key::scalar("rc_ow_fw"),
        scalar_key::scalar("rc_ow_pw"),
        scalar_key::scalar("rc_ci_nonbin"),
        scalar_key::scalar("ci_nonbin_p"),
        scalar_key::scalar("rc_ci_frac"),
        scalar_key::scalar("ci_frac_p"),
        scalar_key::scalar("rc_ci_fw"),
        scalar_key::scalar("rc_ci_neg"),
        scalar_key::scalar("rc_ci_aw"),
        scalar_key::scalar("rc_tabs_aw0"),
        scalar_key::scalar("rc_tabs_iw0"),
        scalar_key::scalar("ci_aw0_N"),
        scalar_key::scalar("ci_aw0_m"),
        scalar_key::scalar("ci_aw0_se"),
    ])
    .require_matrices(["pc_dup", "pc_trap", "pc_trap_e"])
    .tolerances(1e-6, 1e-5);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("M2 R3 swilk/pcorr/pperron/oneway/ci regressions must match Stata/SE 19.5");
}

#[test]
fn crater_m2_r3_putexcel_translate_xtline_guards() {
    use rustata_kernel::session::StataSession;
    use std::io::Read;

    let tmp = tempfile::tempdir().expect("tempdir");
    let a = tmp.path().join("a.xlsx");
    let b = tmp.path().join("b.xlsx");
    let c = tmp.path().join("c.xlsx");
    let d = tmp.path().join("d.xlsx");
    let e = tmp.path().join("e.xlsx");
    let smcl = tmp.path().join("sample.smcl");
    let csv = tmp.path().join("keep.csv");
    std::fs::write(&smcl, "{txt}hello\n").expect("write smcl");
    std::fs::write(&csv, "KEEP_CSV\n").expect("write csv");

    let mut s = StataSession::new(tmp.path());
    // 1. Empty RHS `putexcel A1 = 1 B1 =` must fail r(198) and leave a.xlsx intact.
    s.run_script(&format!(
        r#"
putexcel set "{}", replace
putexcel A1 = "original" B1 = 99
putexcel set "{}", replace
"#,
        a.display(),
        a.display()
    ))
    .expect("setup a.xlsx");
    let err = s
        .eval("putexcel A1 = 1 B1 =")
        .expect_err("empty RHS must fail");
    assert_eq!(err.rc(), 198);

    // 2. Invalid matrix suboption must fail r(111) and leave b.xlsx intact.
    s.run_script(&format!(
        r#"
matrix M = (1, 2)
putexcel set "{}", replace
putexcel A1 = "original" B1 = 99
putexcel set "{}", replace
"#,
        b.display(),
        b.display()
    ))
    .expect("setup b.xlsx");
    let err = s
        .eval("putexcel A1 = matrix(M, bogus)")
        .expect_err("invalid matrix suboption must fail");
    assert_eq!(err.rc(), 111);

    // 3. `putexcel set ..., replace open` followed by write + `putexcel clear` must NOT overwrite c.xlsx;
    //    `putexcel set ..., modify replace` must fail r(198) without replacing the target.
    s.run_script(&format!(
        r#"
putexcel set "{}", replace
putexcel A1 = "original" B1 = 99
putexcel clear
"#,
        c.display()
    ))
    .expect("setup c.xlsx");
    let err = s
        .eval(&format!(
            r#"putexcel set "{}", modify replace"#,
            c.display()
        ))
        .expect_err("modify + replace must fail");
    assert_eq!(err.rc(), 198);
    s.run_script(&format!(
        r#"
putexcel set "{}", replace open
putexcel A1 = 1
putexcel clear
"#,
        c.display()
    ))
    .expect("open + clear");

    for path in [&a, &b, &c] {
        let file = std::fs::File::open(path).expect("open xlsx");
        let mut zip = zip::ZipArchive::new(file).expect("zip");
        let mut xml = String::new();
        for name in ["xl/worksheets/sheet1.xml", "xl/sharedStrings.xml"] {
            if let Ok(mut entry) = zip.by_name(name) {
                let _ = entry.read_to_string(&mut xml);
            }
        }
        assert!(
            xml.contains("original") && xml.contains(">99<"),
            "{} was corrupted: {xml}",
            path.display()
        );
    }

    // 4. `open` + `putexcel save` commits buffered writes; matrix missing (.) clears stale cell;
    //    `nformat(number_d2)` emits builtin numFmtId="2".
    s.run_script(&format!(
        r#"
putexcel set "{}", replace open
putexcel A1 = 1 B1 = 99 D1 = 2, nformat(number_d2)
putexcel save
matrix M2 = (42, .)
putexcel set "{}", modify
putexcel A1 = matrix(M2)
"#,
        d.display(),
        d.display()
    ))
    .expect("open save + matrix missing + nformat");
    {
        let file = std::fs::File::open(&d).expect("open d.xlsx");
        let mut zip = zip::ZipArchive::new(file).expect("zip");
        let mut sh = String::new();
        zip.by_name("xl/worksheets/sheet1.xml")
            .expect("sheet1")
            .read_to_string(&mut sh)
            .expect("read sheet1");
        let mut st = String::new();
        zip.by_name("xl/styles.xml")
            .expect("styles")
            .read_to_string(&mut st)
            .expect("read styles");
        assert!(sh.contains(">42<"), "missing 42: {sh}");
        assert!(!sh.contains(">99<"), "stale B1=99 was not cleared: {sh}");
        assert!(
            st.contains(r#"numFmtId="2""#) && !st.contains("number_d2"),
            "expected builtin numFmtId=2, got: {st}"
        );
    }

    // 5. `translate` to unsupported destination (.xlsx) or unknown translator must fail r(111)
    //    and preserve existing files intact.
    std::fs::copy(&a, &e).expect("copy xlsx");
    let before_e = std::fs::read(&e).expect("read e.xlsx");
    let err = s
        .eval(&format!(
            r#"translate "{}" "{}", replace"#,
            smcl.display(),
            e.display()
        ))
        .expect_err("translate smcl -> xlsx must fail");
    assert_eq!(err.rc(), 111);
    assert_eq!(std::fs::read(&e).expect("read e.xlsx"), before_e);

    let err = s
        .eval(&format!(
            r#"translate "{}" "{}", translator(nonsense) replace"#,
            smcl.display(),
            csv.display()
        ))
        .expect_err("translate unknown translator must fail");
    assert_eq!(err.rc(), 111);
    assert_eq!(
        std::fs::read_to_string(&csv).expect("read csv"),
        "KEEP_CSV\n"
    );

    // 6. `putexcel close`, second `set` while open, unset `close`/`save`, unknown subcommands,
    //    and `translate` `.txt -> .txt` r(111) preservation.
    let f_close = tmp.path().join("close_test.xlsx");
    let f_mod_open = tmp.path().join("mod_open.xlsx");
    let txt_in = tmp.path().join("in.txt");
    let txt_out = tmp.path().join("keep.txt");
    std::fs::write(&txt_in, "NEW\n").expect("write txt_in");
    std::fs::write(&txt_out, "KEEP_TXT\n").expect("write txt_out");

    s.eval("putexcel clear").expect("clear");
    assert_eq!(s.eval("putexcel close").unwrap_err().rc(), 198);
    assert_eq!(s.eval("putexcel save").unwrap_err().rc(), 198);

    s.eval(&format!(
        r#"putexcel set "{}", replace open"#,
        f_close.display()
    ))
    .expect("open close_test");
    assert_eq!(
        s.eval(&format!(
            r#"putexcel set "{}", replace"#,
            f_mod_open.display()
        ))
        .unwrap_err()
        .rc(),
        198
    );
    s.eval(r#"putexcel A1 = "open_val" B1 = 5"#)
        .expect("buffer write");
    s.eval("putexcel close").expect("putexcel close saves");
    // Target stays active in immediate mode after close.
    s.eval(r#"putexcel A3 = "after_close""#)
        .expect("post-close write");
    {
        let file = std::fs::File::open(&f_close).expect("open close_test.xlsx");
        let mut zip = zip::ZipArchive::new(file).expect("zip");
        let mut xml = String::new();
        for name in ["xl/worksheets/sheet1.xml", "xl/sharedStrings.xml"] {
            if let Ok(mut entry) = zip.by_name(name) {
                let _ = entry.read_to_string(&mut xml);
            }
        }
        assert!(
            xml.contains("open_val") && xml.contains("after_close") && xml.contains(">5<"),
            "close_test.xlsx missing expected cells: {xml}"
        );
    }

    // modify open + close preserves prior cells and adds new row.
    s.run_script(&format!(
        r#"
putexcel set "{}", replace
putexcel A1 = "old" B1 = 1
putexcel clear
putexcel set "{}", modify open
putexcel A2 = "new" B2 = 2
putexcel close
"#,
        f_mod_open.display(),
        f_mod_open.display()
    ))
    .expect("modify open + close");
    {
        let file = std::fs::File::open(&f_mod_open).expect("open mod_open.xlsx");
        let mut zip = zip::ZipArchive::new(file).expect("zip");
        let mut xml = String::new();
        for name in ["xl/worksheets/sheet1.xml", "xl/sharedStrings.xml"] {
            if let Ok(mut entry) = zip.by_name(name) {
                let _ = entry.read_to_string(&mut xml);
            }
        }
        assert!(
            xml.contains("old") && xml.contains("new"),
            "mod_open.xlsx missing cells: {xml}"
        );
    }

    // Unknown subcommands / bare cells without formatting options fail r(198).
    for bad in ["putexcel frobnicate", "putexcel A1", "putexcel query"] {
        assert_eq!(s.eval(bad).unwrap_err().rc(), 198, "{bad}");
    }
    s.eval("putexcel clear").expect("clear");

    // translate .txt -> .txt fails r(111) and preserves destination file.
    assert_eq!(
        s.eval(&format!(
            r#"translate "{}" "{}", replace"#,
            txt_in.display(),
            txt_out.display()
        ))
        .unwrap_err()
        .rc(),
        111
    );
    assert_eq!(
        s.eval(&format!(
            r#"translate "{}" "{}", translator(log2txt) replace"#,
            txt_in.display(),
            txt_out.display()
        ))
        .unwrap_err()
        .rc(),
        111
    );
    assert_eq!(
        std::fs::read_to_string(&txt_out).expect("read txt_out"),
        "KEEP_TXT\n"
    );

    // 7. `xtline` validation: multi-var overlay (198), nonexistent i() (111), post-comma if (198).
    s.run_script(
        r#"
clear
set obs 20
gen id = ceil(_n / 10)
gen t = mod(_n - 1, 10) + 1
gen y = sin(t)
gen z = cos(t)
xtset id t
"#,
    )
    .expect("xtset");
    assert_eq!(s.eval("xtline y z, overlay").unwrap_err().rc(), 198);
    assert_eq!(
        s.eval("xtline y, overlay i(nonexistent)").unwrap_err().rc(),
        111
    );
    assert_eq!(
        s.eval("xtline y, overlay if id == 2").unwrap_err().rc(),
        198
    );
}
