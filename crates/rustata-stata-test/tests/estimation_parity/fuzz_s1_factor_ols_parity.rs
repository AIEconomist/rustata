//! Surface-1 P1 differential parity suite covering all 6 root-cause classes:
//! - `margins <marginlist>, over(...)` Cartesian grid, multi-`over()`, within-group
//!   `atmeans`/`at((stat))`, `dydx()`/`eyex()`, missing `over()` values, `nose`, `post`, errors.
//! - `predict ..., stdp` and `predict ..., score` (`sc`/`sco`/`scor`/`stub*`) after
//!   `regress` (all weights/VCEs/OOS/missing/errors) and other linear/MLE estimators + `ereturn post`.
//! - Canonical factor-before-continuous mixed interaction stripes (`2.g1#c.x1`,
//!   `1b.g1#co.x1`), `_b[...]`/`test`/`lincom`/`margins`, and cross-estimator parity.
//! - S1-P1-4: `##` self-interactions (`c.x1##c.x1`, `i.g1##i.g1`, 3-way chains) and cross-token
//!   interaction deduplication without breaking explicit continuous duplicates (`x1 x1`).
//! - Level-specific omit operators (`o#.var`, `o(# #).var`, `o(#/#).var`, chained/fused
//!   `ib#.o#.var`, `o.c.var`/`oc.var`, interactions, single-level factors, rejected `io.`/`oi.`).
//! - `regress` HC2/HC3 across unweighted/`[aw]`/`[pw]`/`[fw]`, near-1 leverage rows,
//!   `fw >= 2` singletons, rank-deficient/saturated/exact-fit cases, and clean HC2 singletons.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, scalar_key};

const MYMK: &str = r#"
capture program drop mymk
program define mymk
    syntax varlist, matrix(name)
    local k : word count `varlist'
    matrix `matrix' = J(`=_N', `k', .)
    forvalues i = 1/`=_N' {
        local j = 0
        foreach v of local varlist {
            local ++j
            scalar __mk = `v'[`i']
            matrix `matrix'[`i', `j'] = __mk
        }
    }
    scalar drop __mk
end
"#;

const MARGINS_FIXTURE_48: &str = r#"
clear
set obs 48
gen byte g1 = mod(_n - 1, 3) + 1
gen byte g2 = mod(floor((_n - 1) / 3), 2) + 1
gen byte g3 = mod(floor((_n - 1) / 6), 2)
gen byte ov1 = mod(floor((_n - 1) / 12), 2)
gen byte ov2 = mod(floor((_n - 1) / 24), 2) + 1
gen byte ov_const = 5
gen byte ov_sparse = cond(ov1 == 0 & ov2 == 1, 0, cond(ov1 == 1 & ov2 == 2, 2, 1))
gen byte cl = mod(_n - 1, 8) + 1
gen double x1 = mod(_n * 7, 13) * 0.35 - 1.4
gen double x2 = mod(_n * 11, 17) * 0.25 + 0.3
gen double y = 1.5 + 0.8*x1 - 0.5*x2 + 1.2*(g1==2) - 0.7*(g1==3) + 0.9*(g2==2) + 0.4*(g1==2)*x1 - 0.3*(g2==2)*x2 + 0.6*(g1==2)*(g2==2) + 0.2*mod(_n*5, 7)
gen str3 ov_str = cond(ov1==0, "a", "b")
gen double ov_neg = ov1 - 1
gen double ov_frac = ov1 + 0.5
gen double ov_miss = cond(_n <= 5, ., ov1)
gen double ov_allmiss = .
"#;

const FACTOR_FIXTURE_48: &str = r#"
clear
set obs 48
gen byte g1 = mod(_n - 1, 3) + 1
gen byte g2 = mod(floor((_n - 1) / 3), 2) + 1
gen byte g0 = mod(_n - 1, 3)
gen byte g_one = 1
gen byte fe = mod(_n - 1, 4) + 1
gen double x1 = mod(_n * 7, 13) * 0.35 - 1.4
gen double x2 = mod(_n * 11, 17) * 0.25 + 0.3
gen double x3 = mod(_n * 3, 19) * 0.15 - 0.8
gen double y = 1.5 + 0.8*x1 - 0.5*x2 + 0.3*x1*x1 + 0.4*x1*x2 + 1.1*(g1==2) - 0.6*(g1==3) + 0.7*(g2==2) + 0.5*(g1==2)*x1 - 0.3*(g1==3)*x2 + 0.25*mod(_n*5, 11)
gen byte yb = (mod(_n * 5 + 1, 7) >= 3)
gen int yc = 1 + mod(_n * 3 + g1, 5)
gen byte ycat = mod(_n + floor((_n - 1) / 3) + floor((_n - 1) / 7), 3) + 1
gen double st_t = 1 + mod(_n * 5, 12) + 0.1 * _n
gen byte st_d = (mod(_n, 4) != 0)
"#;

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

fn make_case(id: &str, body: &str, scalar_names: &[&str], matrices: &[&str]) -> DiffCase {
    let script = format!("{MYMK}\n{body}\n* @OBSERVE\n");
    DiffCase::new(id, script)
        .require_scalars(scalars(scalar_names))
        .require_matrices(matrices.iter().map(|m| (*m).to_string()))
        .timeout_secs(600)
}

// =============================================================================================
// margins <marginlist>, over(...)
// =============================================================================================

#[test]
fn fuzz_s1_p1_1_margins_marginlist_over_grids() {
    let body = format!(
        r#"{MARGINS_FIXTURE_48}
quietly regress y i.g1##c.x1 i.g2##c.x2 i.g1#i.g2 i.g3

quietly margins g1, over(ov1)
matrix b1 = r(b)
matrix V1 = r(V)
matrix N1 = r(_N)
scalar n1 = r(N)
scalar kby1 = r(k_by)
scalar ov1_mac = "`r(over)'"

quietly margins g1 g2, over(ov1)
matrix b2 = r(b)
matrix V2 = r(V)
matrix N2 = r(_N)

quietly margins g1, over(ov1 ov2)
matrix b3 = r(b)
matrix V3 = r(V)
matrix N3 = r(_N)
scalar kby3 = r(k_by)
scalar ov3_mac = "`r(over)'"

quietly margins g1#g2, over(ov1)
matrix b4 = r(b)
matrix N4 = r(_N)

quietly margins g1##g2, over(ov1)
matrix b5 = r(b)
matrix N5 = r(_N)

quietly margins g1, over(ov_const)
matrix b6 = r(b)
scalar kby6 = r(k_by)

quietly margins g1, over(ov_const ov2)
matrix b7 = r(b)

quietly margins g1, over(ov1 ov_sparse)
matrix b8 = r(b)
matrix N8 = r(_N)
scalar kby8 = r(k_by)

quietly margins g1, over(g2)
matrix b9 = r(b)
matrix V9 = r(V)

quietly margins g1, over(ov1) nose
matrix b10 = r(b)
matrix T10 = r(table)
"#
    );
    run(&make_case(
        "fuzz_s1_p1_1_margins_over_grids",
        &body,
        &["n1", "kby1", "ov1_mac", "kby3", "ov3_mac", "kby6", "kby8"],
        &[
            "b1", "V1", "N1", "b2", "V2", "N2", "b3", "V3", "N3", "b4", "N4", "b5", "N5", "b6",
            "b7", "b8", "N8", "b9", "V9", "b10", "T10",
        ],
    )
    .tolerances(1e-8, 1e-6));
}

#[test]
fn fuzz_s1_p1_1_margins_over_at_dydx_missing_vce() {
    let body = format!(
        r#"{MARGINS_FIXTURE_48}
quietly regress y i.g1##c.x1 i.g2##c.x2 i.g1#i.g2 i.g3

quietly margins g1 g2, at(x1=(0 1)) over(ov1)
matrix b_at2 = r(b)
matrix A_at2 = r(at)
matrix N_at2 = r(_N)

quietly margins g1, atmeans over(ov_miss)
matrix b_atm = r(b)
matrix A_atm = r(at)
matrix N_atm = r(_N)
scalar n_atm = r(N)

quietly margins g1, at((mean) x1 (median) x2) over(ov_miss)
matrix b_stat = r(b)
matrix A_stat = r(at)

quietly margins g1, dydx(x1) over(ov1)
matrix b_dx = r(b)
matrix V_dx = r(V)

quietly margins g1, dydx(g2) over(ov1)
matrix b_dg = r(b)
matrix V_dg = r(V)
matrix J_dg = r(Jacobian)
matrix N_dg = r(_N)
matrix T_dg = r(table)

quietly margins g1, eyex(x1) over(ov1)
matrix b_eyex = r(b)
matrix V_eyex = r(V)

capture margins g1, over(g1)
scalar rc_ovlp = _rc
capture margins g1#g2, over(g2)
scalar rc_ovlp2 = _rc
capture margins g1, over(ov_str)
scalar rc_str = _rc
capture margins g1, over(ov_neg)
scalar rc_neg = _rc
capture margins g1, over(ov_frac)
scalar rc_frac = _rc
capture margins g1, over(ov_allmiss)
scalar rc_allm = _rc
capture margins g1, over(no_such_var)
scalar rc_novar = _rc

quietly regress y i.g1##c.x1 i.g2, vce(cluster cl)
quietly margins g1, dydx(x1) over(ov1 ov2)
matrix b_cl = r(b)
matrix V_cl = r(V)

quietly regress y i.g1##c.x1 i.g2 if g1 <= 2
quietly margins g1, over(ov1) noesample
matrix b_ne = r(b)
matrix E_ne = r(error)
matrix N_ne = r(_N)
matrix T_ne = r(table)

quietly regress y i.g1##c.x1 i.g2
quietly margins g1, over(ov1) post
matrix eb_post = e(b)
matrix eV_post = e(V)

quietly areg y i.g1##c.x1 x2, absorb(cl)
quietly margins g1, over(ov1)
matrix b_areg = r(b)
matrix V_areg = r(V)

quietly reghdfe y i.g1##c.x1 x2, absorb(cl)
quietly margins g1, over(ov1)
matrix b_rh = r(b)
matrix V_rh = r(V)
"#
    );
    run(&make_case(
        "fuzz_s1_p1_1_margins_over_at_dydx",
        &body,
        &[
            "n_atm", "rc_ovlp", "rc_ovlp2", "rc_str", "rc_neg", "rc_frac", "rc_allm", "rc_novar",
        ],
        &[
            "b_at2", "A_at2", "N_at2", "b_atm", "A_atm", "N_atm", "b_stat", "A_stat", "b_dx",
            "V_dx", "b_dg", "V_dg", "J_dg", "N_dg", "T_dg", "b_eyex", "V_eyex", "b_cl", "V_cl",
            "b_ne", "E_ne", "N_ne", "T_ne", "eb_post", "eV_post", "b_areg", "V_areg", "b_rh",
            "V_rh",
        ],
    )
    .require_addons(["ftools", "reghdfe"])
    .tolerances(1e-8, 1e-6));
}

// =============================================================================================
// predict ..., stdp and predict ..., score
// =============================================================================================

#[test]
fn fuzz_s1_p1_2_predict_stdp_and_score_regress() {
    let body = r#"
clear
set obs 24
gen double x1 = mod(_n * 7, 13) * 0.4 - 1.8
gen double x2 = mod(_n * 5, 11) * 0.35 + 0.5
gen double xcoll = 2.0 * x1 - 0.5 * x2
gen byte g = mod(_n - 1, 3) + 1
gen byte cl = mod(_n - 1, 6) + 1
gen double aw = 0.5 + mod(_n * 3, 7) * 0.4
gen int fw = 1 + mod(_n, 3)
gen double y = 2.0 + 1.3*x1 - 0.8*x2 + 0.9*(g==2) - 0.4*(g==3) + 0.4*mod(_n*11, 9)

quietly regress y x1 x2
predict double st_ols, stdp
predict double sc_ols, score
predict double sc_abbr, sc
predict double scstub*, score
predict flt_stdp, stdp
predict flt_sc, score
local l1 : variable label st_ols
local l2 : variable label sc_ols
scalar lbl_stdp = "`l1'"
scalar lbl_score = "`l2'"

capture predict double e1, std
scalar rc_std = _rc
capture predict double estub*, stdp
scalar rc_stdp_stub = _rc
capture predict double ea eb, stdp
scalar rc_stdp_2v_ty = _rc
capture predict ea2 eb2, stdp
scalar rc_stdp_2v_noty = _rc
capture predict double ca cb, score
scalar rc_sc_2v = _rc
capture predict double e2, xb stdp
scalar rc_two1 = _rc
capture predict double e3, score xb
scalar rc_two2 = _rc

quietly regress y x1 x2, vce(robust)
predict double st_rob, stdp
predict double sc_rob, score

quietly regress y x1 x2, vce(cluster cl)
predict double st_cl, stdp

quietly regress y x1 x2, vce(hc2)
predict double st_hc2, stdp

quietly regress y x1 x2, vce(hc3)
predict double st_hc3, stdp

quietly regress y x1 x2 [aw=aw]
predict double st_aw, stdp
predict double sc_aw, score

quietly regress y x1 x2 [fw=fw], vce(robust)
predict double st_fw, stdp
predict double sc_fw, score

quietly regress y x1 x2 [pw=aw], vce(cluster cl)
predict double st_pw, stdp
predict double sc_pw, score

quietly regress y x1 x2 [iw=aw]
predict double st_iw, stdp
predict double sc_iw, score

quietly regress y x1 xcoll x2, noconstant
predict double st_nc, stdp
predict double sc_nc, score

quietly regress x1 x1
predict double st_exact, stdp
predict double sc_exact, score

quietly regress y c.x1##i.g x2 if _n <= 18 & g <= 2
gen double y_bak = y
gen double x1_bak = x1
replace y = . in 20
replace x1 = . in 21
predict double st_oos if _n >= 15, stdp
predict double sc_oos if _n >= 15, score
replace y = y_bak
replace x1 = x1_bak
drop y_bak x1_bak

preserve
quietly regress y x1 x2
drop x1
capture predict double e_drop_st if 0, stdp
scalar rc_drop_st = _rc
capture predict double e_drop_sc if 0, score
scalar rc_drop_sc = _rc
restore

mymk st_ols sc_ols sc_abbr scstub1 flt_stdp flt_sc st_rob sc_rob st_cl st_hc2 st_hc3 st_aw sc_aw st_fw sc_fw st_pw sc_pw st_iw sc_iw st_nc sc_nc st_exact sc_exact st_oos sc_oos, matrix(P_REG)
"#;
    run(&make_case(
        "fuzz_s1_p1_2_predict_regress",
        body,
        &[
            "lbl_stdp",
            "lbl_score",
            "rc_std",
            "rc_stdp_stub",
            "rc_stdp_2v_ty",
            "rc_stdp_2v_noty",
            "rc_sc_2v",
            "rc_two1",
            "rc_two2",
            "rc_drop_st",
            "rc_drop_sc",
        ],
        &["P_REG"],
    )
    .tolerances(1e-8, 1e-6));
}

#[test]
fn fuzz_s1_p1_2_predict_stdp_and_score_other_estimators() {
    let body = r#"
clear
set obs 48
gen double x1 = mod(_n * 7, 13) * 0.25 - 1.5
gen double x2 = mod(_n * 5, 11) * 0.25 - 1.2
gen byte g = mod(_n - 1, 3) + 1
gen double z = 0.5 + mod(_n * 3, 7) * 0.4
gen double y = 2.0 + 1.3*x1 - 0.8*x2 + 0.9*(g==2) - 0.4*(g==3) + 0.4*mod(_n*11, 9)
gen byte yb = (mod(_n * 3 + 1, 5) >= 2)
gen int yc = 1 + mod(_n * 3 + g, 5)

quietly areg y x1 x2 if _n <= 36, absorb(g)
predict double st_areg, stdp
predict double sc_areg, score
predict double asc*, sc

quietly reghdfe y x1 x2, absorb(g)
predict double st_rh, stdp
capture predict double sc_rh, score
scalar rc_rh_sc = _rc

quietly ppmlhdfe yc x1 x2, absorb(g)
capture predict double st_ppml, stdp
scalar rc_ppml_st = _rc
capture predict double sc_ppml, score
scalar rc_ppml_sc = _rc

quietly ivreg2 y x2 (x1 = z)
predict double st_iv, stdp
capture predict double sc_iv, score
scalar rc_iv_sc = _rc

quietly logit yb x1 x2
predict double st_logit, stdp
predict double sc_logit, sc

quietly probit yb x1 x2
predict double st_probit, stdp
predict double sc_probit, sc

gen byte dperf = (_n <= 4)
gen byte yb_pp = cond(dperf == 1, 1, yb)
quietly probit yb_pp dperf x1
predict double st_pp, stdp

quietly rreg y x1 x2
predict double st_rreg, stdp
local lr : variable label st_rreg
scalar lbl_rreg = "`lr'"
capture predict double sc_rreg, score
scalar rc_rreg_sc = _rc

quietly qreg y x1 x2
predict double st_qreg, stdp
capture predict double sc_qreg, score
scalar rc_qreg_sc = _rc

quietly regress y x1 x2
matrix _mb = e(b)
matrix _mV = e(V)
ereturn post _mb _mV
predict double st_epost, stdp

quietly regress y x1 x2
matrix _mb2 = e(b)
ereturn post _mb2
capture predict double st_epost_nov, stdp
scalar rc_epost_nov = _rc

mymk st_areg sc_areg asc1 st_rh st_iv st_logit sc_logit st_probit sc_probit st_pp st_rreg st_qreg st_epost, matrix(P_EST)
"#;
    run(&make_case(
        "fuzz_s1_p1_2_predict_estimators",
        body,
        &[
            "rc_rh_sc",
            "rc_ppml_st",
            "rc_ppml_sc",
            "rc_iv_sc",
            "lbl_rreg",
            "rc_rreg_sc",
            "rc_qreg_sc",
            "rc_epost_nov",
        ],
        &["P_EST"],
    )
    .require_addons(["ftools", "reghdfe", "ppmlhdfe", "ivreg2", "ranktest"])
    .tolerances(1e-8, 1e-6));
}

// =============================================================================================
// Canonical mixed factor-before-continuous interaction stripes
// =============================================================================================

#[test]
fn fuzz_s1_p1_3_canonical_mixed_interactions_ols() {
    let body = format!(
        r#"{FACTOR_FIXTURE_48}

quietly regress y c.x1#i.g1
matrix b1 = e(b)
matrix V1 = e(V)

quietly regress y c.x1##i.g1 x2
matrix b2 = e(b)
matrix V2 = e(V)
scalar coef_canon = _b[2.g1#c.x1]
scalar coef_rev = _b[c.x1#2.g1]
quietly test 2.g1#c.x1 = 0
scalar f_canon = r(F)
quietly test c.x1#2.g1 = 0
scalar f_rev = r(F)
quietly lincom 2.g1#c.x1 - 3.g1#c.x1
scalar lc_est = r(estimate)
scalar lc_se = r(se)
quietly margins g1, dydx(x1)
matrix mb2 = r(b)

quietly regress y c.x2#c.x1#i.g2#i.g1
matrix b3 = e(b)

quietly regress y i.g1#c.x1#i.g2
matrix b4 = e(b)

quietly regress y c.x1#ib2.g1
matrix b5 = e(b)

quietly regress y c.x1#ibn.g1, noconstant
matrix b6 = e(b)

quietly regress y c.x1#1b.g1
matrix b7 = e(b)

quietly regress y 1b.g1##c.x1
matrix b8 = e(b)

quietly regress y 2.g1##i.g2
matrix b9 = e(b)

quietly regress y co.x1##c.x3##2.g1##i.g2
matrix b10 = e(b)
"#
    );
    run(&make_case(
        "fuzz_s1_p1_3_canonical_ols",
        &body,
        &[
            "coef_canon",
            "coef_rev",
            "f_canon",
            "f_rev",
            "lc_est",
            "lc_se",
        ],
        &[
            "b1", "V1", "b2", "V2", "mb2", "b3", "b4", "b5", "b6", "b7", "b8", "b9", "b10",
        ],
    )
    .tolerances(1e-8, 1e-6));
}

#[test]
fn fuzz_s1_p1_3_canonical_mixed_interactions_multi_estimator() {
    let body = format!(
        r#"{FACTOR_FIXTURE_48}

quietly areg y c.x1##i.g1 x2, absorb(fe)
matrix b_areg = e(b)

quietly reghdfe y c.x1##i.g1 x2, absorb(fe)
matrix b_rh = e(b)

quietly logit yb c.x1##i.g1
matrix b_logit = e(b)

quietly probit yb c.x1##i.g1
matrix b_probit = e(b)

quietly poisson yc c.x1##i.g1
matrix b_pois = e(b)

quietly ppmlhdfe yc c.x1##i.g1, absorb(fe)
matrix b_ppml = e(b)

quietly mlogit ycat c.x1##i.g1
matrix b_mlogit = e(b)

quietly stset st_t, failure(st_d)
quietly stcox c.x1##i.g1 x2
matrix b_stcox = e(b)

quietly regress y c.x1##i.g1 if _n <= 30
estimates store _m1
quietly regress y c.x1##i.g1 if _n > 18
estimates store _m2
quietly suest _m1 _m2
matrix b_suest = e(b)
matrix V_suest = e(V)
"#
    );
    run(&make_case(
        "fuzz_s1_p1_3_canonical_multi_est",
        &body,
        &[],
        &[
            "b_areg", "b_rh", "b_logit", "b_probit", "b_pois", "b_ppml", "b_mlogit", "b_stcox",
            "b_suest", "V_suest",
        ],
    )
    .require_addons(["ftools", "reghdfe", "ppmlhdfe"])
    .tolerances(1e-6, 1e-6));
}

// =============================================================================================
// S1-P1-4: ## self-interactions & cross-token deduplication
// =============================================================================================

#[test]
fn fuzz_s1_p1_4_self_interactions_and_deduplication() {
    let body = format!(
        r#"{FACTOR_FIXTURE_48}

quietly regress y c.x1##c.x1
matrix b_xx = e(b)
matrix V_xx = e(V)

quietly regress y i.g1##i.g1
matrix b_gg = e(b)
matrix V_gg = e(V)

quietly regress y c.x1##c.x1##c.x1
matrix b_xxx = e(b)

quietly regress y c.x1#c.x2##c.x1
matrix b_xyx1 = e(b)

quietly regress y c.x1##c.x1#c.x2
matrix b_xyx2 = e(b)

quietly regress y i.g1#c.x1##i.g1
matrix b_gxg = e(b)

quietly regress y 2.g1##2.g1
matrix b_2g = e(b)

quietly regress y ibn.g1##ibn.g1, noconstant
matrix b_ibn = e(b)

quietly regress y x1 x1
matrix b_dupx = e(b)

quietly regress y c.x1##c.x1 x1
matrix b_self_x = e(b)

quietly regress y x1 c.x1##c.x1
matrix b_x_self = e(b)

quietly regress y c.x1#c.x2 c.x2#c.x1
matrix b_comm_c = e(b)

quietly regress y c.x1#i.g1 i.g1#c.x1
matrix b_comm_m = e(b)

quietly regress y i.g1#i.g2 i.g2#i.g1
matrix b_comm_f = e(b)

quietly regress y c.x1##c.x1 i.g1
quietly margins g1, dydx(x1)
matrix mb_quad = r(b)
matrix mV_quad = r(V)
"#
    );
    run(&make_case(
        "fuzz_s1_p1_4_self_interactions",
        &body,
        &[],
        &[
            "b_xx", "V_xx", "b_gg", "V_gg", "b_xxx", "b_xyx1", "b_xyx2", "b_gxg", "b_2g", "b_ibn",
            "b_dupx", "b_self_x", "b_x_self", "b_comm_c", "b_comm_m", "b_comm_f", "mb_quad",
            "mV_quad",
        ],
    )
    .tolerances(1e-8, 1e-6));
}

// =============================================================================================
// Level-specific omit operators o#.var, o(# #).var, o(#/#).var, chained/fused
// =============================================================================================

#[test]
fn fuzz_s1_p1_5_level_specific_omit_operators() {
    let body = format!(
        r#"{FACTOR_FIXTURE_48}

quietly regress y o2.g1
matrix b_o2 = e(b)
matrix V_o2 = e(V)

quietly regress y o1.g1
matrix b_o1 = e(b)

quietly regress y o0.g0
matrix b_o0 = e(b)

quietly regress y o99.g1
matrix b_o99 = e(b)

quietly regress y o(1 2).g1
matrix b_o12 = e(b)

quietly regress y o(1/2).g1
matrix b_o1s2 = e(b)

quietly regress y 2o.g1
matrix b_2o = e(b)

quietly regress y ib2.o3.g1
matrix b_ib2o3 = e(b)

quietly regress y o3.ib2.g1
matrix b_o3ib2 = e(b)

quietly regress y o2.ibn.g1, noconstant
matrix b_o2ibn = e(b)

quietly regress y ib2.o(1 3).g1
matrix b_ib2o13 = e(b)

quietly regress y co.x1 oc.x2 o.c.x3 x1
matrix b_co = e(b)

quietly regress y o2.g1 i.g1
matrix b_o2_ig = e(b)

quietly regress y i.g1 o2.g1
matrix b_ig_o2 = e(b)

quietly regress y o(1 2).g1 ib2.g1
matrix b_o12_ib2 = e(b)

quietly regress y c.x1##i.g1 o2.g1
matrix b_cxx_o2 = e(b)

quietly regress y o2.g1#c.x1
matrix b_o2_x_cx = e(b)

quietly regress y o2.g1#co.x1
matrix b_o2_x_cox = e(b)

quietly regress y o(1 2).g1#co.x1
matrix b_o12_x_cox = e(b)

quietly regress y o2.g1#o2.g2
matrix b_o2_x_o2 = e(b)

quietly regress y c.x1##o2.g1
matrix b_cx_xx_o2 = e(b)

quietly regress y co.x1##o2.g1
matrix b_cox_xx_o2 = e(b)

quietly regress y o.x1#o.x2
matrix b_ox_ox = e(b)

quietly regress y o2.g_one
matrix b_o2_one = e(b)

quietly regress y o1.g_one, noconstant
matrix b_o1_one_nc = e(b)

capture regress y io.g1
scalar rc_io = _rc
capture regress y oi.g1
scalar rc_oi = _rc
capture regress y o.i.g1
scalar rc_o_i = _rc
capture regress y o2.g1#o2.g1
scalar rc_o2xo2 = _rc
capture regress y o2.g1##o2.g1
scalar rc_o2xxo2 = _rc
"#
    );
    run(&make_case(
        "fuzz_s1_p1_5_omit_operators",
        &body,
        &["rc_io", "rc_oi", "rc_o_i", "rc_o2xo2", "rc_o2xxo2"],
        &[
            "b_o2",
            "V_o2",
            "b_o1",
            "b_o0",
            "b_o99",
            "b_o12",
            "b_o1s2",
            "b_2o",
            "b_ib2o3",
            "b_o3ib2",
            "b_o2ibn",
            "b_ib2o13",
            "b_co",
            "b_o2_ig",
            "b_ig_o2",
            "b_o12_ib2",
            "b_cxx_o2",
            "b_o2_x_cx",
            "b_o2_x_cox",
            "b_o12_x_cox",
            "b_o2_x_o2",
            "b_cx_xx_o2",
            "b_cox_xx_o2",
            "b_ox_ox",
            "b_o2_one",
            "b_o1_one_nc",
        ],
    )
    .tolerances(1e-8, 1e-6));
}

// =============================================================================================
// regress HC2/HC3 across weights, near-1 leverage, rank deficiency & clean singletons
// =============================================================================================

#[test]
fn fuzz_s1_p1_6_hc2_hc3_weights_and_near_leverage_one() {
    let body = r#"
clear
set obs 20
gen double x1 = _n * 0.4 + 0.3
gen double x2 = mod(_n, 5) * 1.1 - 1.3
gen double xcoll = 2.0 * x1 - 0.5
gen byte g = mod(_n - 1, 3) + 1
gen byte d1 = (_n == 1)
gen byte gsing = cond(_n == 1, 1, mod(_n, 3) + 2)
gen double dnear_e3 = (_n == 1) + 1e-3 * (_n == 2)
gen double dnear_e4 = (_n == 1) + 1e-4 * (_n == 2)
gen double aw = 0.7 + mod(_n * 3, 7) * 0.37
gen double aw_zero = cond(_n <= 3, 0, aw)
gen double aw_skew = cond(_n == 1, 50, 1)
gen int fw = 1 + mod(_n, 3)
gen int fw2 = cond(_n == 1, 2, 1 + mod(_n, 3))
gen double y = 1.5 + 1.2*x1 - 0.7*x2 + 1.1*(g==2) + 0.8*mod(_n*7, 11)

quietly regress y x1 x2 [pw=aw], vce(hc2)
matrix V_pw = e(V)
scalar rk_pw = e(rank)
scalar dfm_pw = e(df_m)
scalar F_pw = e(F)

quietly regress y x1 x2 [pw=aw], noconstant vce(hc2)
matrix V_pw_nc = e(V)
scalar rk_pw_nc = e(rank)
scalar F_pw_nc = e(F)

quietly regress y c.x1##i.g [pw=aw], vce(hc2)
matrix V_pw_fv = e(V)
scalar rk_pw_fv = e(rank)

quietly regress y x1 xcoll x2 [pw=aw], vce(hc2)
matrix V_pw_coll = e(V)
scalar rk_pw_coll = e(rank)

quietly regress y x1 x2 [pw=aw_zero], vce(hc2)
matrix V_pw_z = e(V)
scalar N_pw_z = e(N)

quietly regress y x1 x2 [pw=aw_skew], vce(hc2)
matrix V_pw_sk = e(V)

quietly regress y x1 x2 [aw=aw_skew], vce(hc3)
matrix V_aw_sk3 = e(V)

quietly regress y x1 dnear_e3 [pw=aw], vce(hc2)
matrix V_ne3 = e(V)
scalar rk_ne3 = e(rank)
scalar F_ne3 = e(F)

quietly regress y x1 dnear_e4 [pw=aw], vce(hc2)
matrix V_ne4 = e(V)
scalar rk_ne4 = e(rank)
scalar F_ne4 = e(F)

quietly regress y x1 dnear_e4 [aw=aw], vce(hc3)
matrix V_ne4_3 = e(V)
scalar rk_ne4_3 = e(rank)
scalar F_ne4_3 = e(F)

quietly regress y x1 d1 [fw=fw2], vce(hc2)
matrix V_fw2_2 = e(V)
scalar rk_fw2_2 = e(rank)
scalar F_fw2_2 = e(F)

quietly regress y x1 d1 [fw=fw2], vce(hc3)
matrix V_fw2_3 = e(V)
scalar rk_fw2_3 = e(rank)
scalar F_fw2_3 = e(F)

quietly regress y x1 i.gsing [pw=aw], vce(hc2)
matrix V_gs = e(V)
scalar rk_gs = e(rank)
scalar dfm_gs = e(df_m)
scalar F_gs = e(F)

quietly regress y d1, noconstant vce(hc2)
matrix V_d1nc = e(V)
scalar rk_d1nc = e(rank)
scalar dfm_d1nc = e(df_m)
scalar F_d1nc = e(F)

quietly regress y d1 [pw=aw], noconstant vce(hc2)
matrix V_pwd1nc = e(V)
scalar rk_pwd1nc = e(rank)
scalar dfm_pwd1nc = e(df_m)
scalar F_pwd1nc = e(F)

quietly regress y d1, vce(hc2)
matrix V_d1c = e(V)
scalar rk_d1c = e(rank)
scalar dfm_d1c = e(df_m)
scalar F_d1c = e(F)

quietly regress x1 x1 [pw=aw], vce(hc2)
matrix V_exact = e(V)
scalar rk_exact = e(rank)

quietly regress y x1 [pw=aw] in 1/2, vce(hc2)
matrix V_sat = e(V)
scalar rk_sat = e(rank)

capture regress y x1 [pw=aw], vce(hc3)
scalar rc_pw_hc3 = _rc
"#;
    run(&make_case(
        "fuzz_s1_p1_6_hc2_hc3_weights",
        body,
        &[
            "rk_pw",
            "dfm_pw",
            "F_pw",
            "rk_pw_nc",
            "F_pw_nc",
            "rk_pw_fv",
            "rk_pw_coll",
            "N_pw_z",
            "rk_ne3",
            "F_ne3",
            "rk_ne4",
            "F_ne4",
            "rk_ne4_3",
            "F_ne4_3",
            "rk_fw2_2",
            "F_fw2_2",
            "rk_fw2_3",
            "F_fw2_3",
            "rk_gs",
            "dfm_gs",
            "F_gs",
            "rk_d1nc",
            "dfm_d1nc",
            "F_d1nc",
            "rk_pwd1nc",
            "dfm_pwd1nc",
            "F_pwd1nc",
            "rk_d1c",
            "dfm_d1c",
            "F_d1c",
            "rk_exact",
            "rk_sat",
            "rc_pw_hc3",
        ],
        &[
            "V_pw",
            "V_pw_nc",
            "V_pw_fv",
            "V_pw_coll",
            "V_pw_z",
            "V_pw_sk",
            "V_aw_sk3",
            "V_ne3",
            "V_ne4",
            "V_ne4_3",
            "V_fw2_2",
            "V_fw2_3",
            "V_gs",
            "V_d1nc",
            "V_pwd1nc",
            "V_d1c",
            "V_exact",
            "V_sat",
        ],
    )
    .tolerances(1e-8, 1e-6));
}

#[test]
fn fuzz_s1_p1_6_hc2_singleton_clean_parity_and_invariants() {
    // Differential parity against Stata 19.5 on unweighted HC2 with a singleton indicator
    // (`h_1 == 1`, `rank = k - 1`, `df_m = k - 2`, `F = .`).
    let body = r#"
clear
set obs 20
gen double x1 = _n * 0.4 + 0.3
gen double x2 = mod(_n, 5) * 1.1 - 1.3
gen byte d1 = (_n == 1)
gen double y = 1.5 + 1.2*x1 - 0.7*x2 + 2.5*d1 + 0.8*mod(_n*7, 11)
regress y x1 x2 d1, vce(hc2)
matrix b_s = e(b)
matrix V_s = e(V)
scalar rk_s = e(rank)
scalar dfm_s = e(df_m)
scalar dfr_s = e(df_r)
scalar F_s = e(F)
"#;
    run(&make_case(
        "fuzz_s1_p1_6_hc2_singleton",
        body,
        &["rk_s", "dfm_s", "dfr_s", "F_s"],
        &["b_s", "V_s"],
    )
    .tolerances(1e-8, 1e-6));

    // Pure-Rust invariant verification: Rustata's HC2/HC3 handling of true `h_ii == 1` (`0/0`)
    // rows is deterministic and invariant to row sort order, column ordering, and shifting `y[1]`,
    // while legitimately retaining near-1 rows (`dnear = (_n == 1) + 1e-7 * (_n == 2)`).
    let mut session = rustata_kernel::session::StataSession::new(std::env::temp_dir());
    let script = r#"
clear all
set obs 20
gen double x1 = _n * 0.4 + 0.3
gen double aw = 1.0 + mod(_n, 3) * 0.5
gen byte d1 = (_n == 1)
gen double dnear = (_n == 1) + 1e-7 * (_n == 2)
gen double y = 1.5 + 1.2*x1 + 2.5*d1 + 0.8*mod(_n*7, 11)

quietly regress y x1 d1 [pw=aw], vce(hc2)
scalar r_ord1 = e(rank)
scalar v11_ord1 = el(e(V), 1, 1)

quietly regress y d1 x1 [pw=aw], vce(hc2)
scalar r_ord2 = e(rank)
scalar v22_ord2 = el(e(V), 2, 2)

gen double y_shift = cond(_n == 1, y + 100.0, y)
quietly regress y x1 d1, vce(hc3)
scalar v22_hc3_a = el(e(V), 2, 2)
quietly regress y_shift x1 d1, vce(hc3)
scalar v22_hc3_b = el(e(V), 2, 2)

quietly regress y x1 dnear [pw=aw], vce(hc2)
scalar r_near7 = e(rank)
scalar dfm_near7 = e(df_m)
"#;
    session
        .run_script(script)
        .expect("invariant script must succeed");
    let get = |name: &str| match session.scalar(name) {
        Some(rustata_kernel::session::StataScalar::Float(v)) => *v,
        other => panic!("expected finite scalar {name}, got {other:?}"),
    };
    assert_eq!(get("r_ord1"), 2.0);
    assert_eq!(get("r_ord2"), 2.0);
    assert!(
        (get("v11_ord1") - get("v22_ord2")).abs() < 1e-12,
        "HC2 [pw] must be invariant to column order"
    );
    assert!(
        (get("v22_hc3_a") - get("v22_hc3_b")).abs() < 1e-12,
        "HC3 must be invariant to shifting y on a leverage-1 row"
    );
    assert_eq!(get("r_near7"), 3.0);
    assert_eq!(get("dfm_near7"), 2.0);
}
