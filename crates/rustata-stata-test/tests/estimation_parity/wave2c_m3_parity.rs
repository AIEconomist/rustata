//! Differential parity suite:
//! 1. `svyset` `psu()` option parity & error contracts (`psu(var)`, `psu()`, `psu` duplicate/
//!    conflict checks, `clear`, string PSU, minimum abbreviation).
//! 2. `svy: ologit` and `svy: oprobit` native Taylor-linearized survey ordered-response
//!    estimators (`strata()`, `fpc()` population-size / rate / certainty, `pweight` / `iweight` /
//!    unweighted, `subpop()`, `singleunit(missing|certainty|scaled|centered)`, `dof()`,
//!    `offset()`, `or`, `eform`, replay, factor variables, empty interaction cells, collinearity,
//!    constant-only, few-PSU regimes, zero-weight design rows & stratum omission, extreme
//!    covariate scaling, time-series operators).
//! 3. Postestimation (`predict`, `test`, `test, nosvyadjust`, `lincom`, `nlcom`, `margins`
//!    including `r(df_r)`, Student-t `r(table)`, `subpop()`, empty-cell estimability, `offset` /
//!    `nooffset`, `[iw]`, TS operators, and `estpost margins`) + fail-closed `r(199)` guards.
//!
//! All tests are clean-room synthetic workflows verified black-box against StataNow/SE 19.5.

use rustata_kernel::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, run_workflow_from_env};

fn run_bundle(case: &DiffCase) {
    run_workflow_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

fn strings(keys: &[&str]) -> Vec<String> {
    keys.iter().map(|k| (*k).to_string()).collect()
}

fn packed_script(fixture: &str, bodies: &[(&str, &str)]) -> String {
    let mut script = format!("{fixture}\n");
    for (body, keep_vars) in bodies {
        script.push_str("estimates clear\npreserve\n");
        script.push_str(body);
        script.push_str("\nkeep ");
        script.push_str(keep_vars);
        script.push_str("\n* @OBSERVE\nrestore\n");
    }
    script
}

fn packed_r_script(fixture: &str, bodies: &[&str]) -> String {
    let mut script = format!("{fixture}\n");
    for body in bodies {
        script.push_str("estimates clear\npreserve\n");
        script.push_str(body);
        script.push_str("\n* @OBSERVE\nrestore\n");
    }
    script
}

const SVY_ORDERED_FIXTURE: &str = r#"
clear all
set more off
set obs 240
gen int id = 1 + int((_n - 1) / 4)
gen int t = 1 + mod(_n - 1, 4)
gen int strata = 1 + mod(_n - 1, 4)
gen int psu = strata * 100 + 1 + mod(int((_n - 1) / 4), 10)
gen str4 st_s = "S" + string(strata)
gen str8 psu_s = st_s + "_P" + string(1 + mod(int((_n - 1) / 4), 10))
gen double pw = 1.0 + 0.5 * mod(_n, 5)
gen double fpc_n = 100
gen double fpc_r = 0.08
gen double fpc_cert = cond(strata == 1, 1.0, 0.2)
gen double x1 = sin(_n * 0.73) * 1.4 + cos(_n * 0.29) * 0.6
gen double x2 = cos(_n * 1.13) * 1.2 - sin(_n * 0.41) * 0.5
gen byte g = 1 + mod(_n - 1, 3)
gen byte h = 1 + mod(int((_n - 1) / 3), 2)
gen double off = 0.25 * sin(_n * 0.53 + 1.1)
gen byte sub = (_n <= 180)
gen byte sub_omit = (strata <= 3)
gen double u_noise = ln((0.05 + 0.90 * mod(_n * 37 + 13, 97) / 97) / (1 - (0.05 + 0.90 * mod(_n * 37 + 13, 97) / 97)))
gen double latent = 0.7 * x1 - 0.5 * x2 + 0.4 * (g == 2) - 0.6 * (g == 3) + 0.3 * (g == 2) * x1 + off + u_noise
gen byte y = 1 + (latent > -0.6) + (latent > 0.7) + (latent > 1.8)
gen byte y2 = (latent > 0.2)
gen double ydec = cond(y == 1, -1.5, cond(y == 2, 0.0, cond(y == 3, 2.25, 10.0)))
"#;

#[test]
fn wave2c_m3_svyset_psu_and_ordered_core() {
    let script = packed_script(
        SVY_ORDERED_FIXTURE,
        &[
            // 1. svyset psu() option + strata + population-size fpc + interactions (ologit)
            (
                "svyset [pw=pw], psu(psu) strata(strata) fpc(fpc_n)\n\
                 svy: ologit y x1 x2 i.g##c.x1",
                "y",
            ),
            // 2. svyset psu() option + strata + population-size fpc + interactions (oprobit)
            (
                "svyset [pw=pw], psu(psu) strata(strata) fpc(fpc_n)\n\
                 svy: oprobit y x1 x2 i.g##c.x1",
                "y",
            ),
            // 3. svyset psu() with clear + sampling-rate fpc + or option + svy replay + bare replay
            (
                "svyset [pw=pw], psu(psu) strata(strata) fpc(fpc_r) clear\n\
                 svy: ologit y x1 x2 i.g, or\n\
                 svy: ologit, or\n\
                 ologit, or",
                "y",
            ),
            // 4. svy, or: prefix + svy, notable eform: + abbreviations olog / oprob
            (
                "svyset psu, psu(psu) strata(strata)\n\
                 svy, or: olog y x1 x2 i.g",
                "y",
            ),
            (
                "svyset psu [pw=pw]\n\
                 svy, notable eform: oprob y x1 x2 i.g",
                "y",
            ),
            // 5. pweight-only (_n PSU via empty psu()) + unweighted PSU
            (
                "svyset [pw=pw], psu()\n\
                 svy: ologit y x1 x2 i.g",
                "y",
            ),
            // 6. iweight survey design
            (
                "svyset [iw=pw], psu(psu) strata(strata)\n\
                 svy: ologit y x1 x2 i.g",
                "y",
            ),
            // 7. Certainty stratum FPC == 1 + string PSU/strata via psu() option
            (
                "svyset [pw=pw], psu(psu_s) strata(st_s) fpc(fpc_cert)\n\
                 svy: ologit y x1 x2",
                "y",
            ),
            // 8. Offset (ologit & oprobit)
            (
                "svyset psu [pw=pw], strata(strata)\n\
                 svy: ologit y x1 x2, offset(off)",
                "y",
            ),
            (
                "svyset psu [pw=pw], strata(strata)\n\
                 svy: oprobit y x1 x2, offset(off)",
                "y",
            ),
            // 9. Binary outcome & negative/non-integer outcome values
            (
                "svyset psu [pw=pw], strata(strata)\n\
                 svy: ologit y2 x1 x2",
                "y2",
            ),
            (
                "svyset psu [pw=pw], strata(strata)\n\
                 svy: oprobit ydec x1 x2",
                "ydec",
            ),
        ],
    );
    let case = DiffCase::workflow("wave2c_m3_svyset_psu_and_ordered_core", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(N_strata)",
            "e(N_strata_omit)",
            "e(N_psu)",
            "e(N_pop)",
            "e(df_r)",
            "e(df_m)",
            "e(F)",
            "e(p)",
            "e(rank)",
            "e(k)",
            "e(k_eq)",
            "e(k_eq_model)",
            "e(k_cat)",
            "e(k_aux)",
            "e(k_autoCns)",
            "e(noconstant)",
            "e(consonly)",
            "e(converged)",
            "e(stages)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)", "e(cat)"]))
        .require_sample(true)
        .tolerances(1e-5, 1e-5);
    run_bundle(&case);
}

#[test]
fn wave2c_m3_svy_ordered_subpop_edge_regimes() {
    let script = packed_script(
        SVY_ORDERED_FIXTURE,
        &[
            // 1. subpop(var), subpop(if), subpop(var if), subpop omitting stratum, subpop reducing cats
            (
                "svyset psu [pw=pw], strata(strata)\n\
                 svy, subpop(sub): ologit y x1 x2 i.g",
                "y",
            ),
            (
                "svyset psu [pw=pw], strata(strata)\n\
                 svy, subpop(if x1 > -0.5): ologit y x1 x2 i.g",
                "y",
            ),
            (
                "svyset psu [pw=pw], strata(strata)\n\
                 svy, subpop(sub if x1 > -0.5): oprobit y x1 x2 i.g",
                "y",
            ),
            (
                "svyset psu [pw=pw], strata(strata)\n\
                 svy, subpop(sub_omit): ologit y x1 x2 i.g",
                "y",
            ),
            (
                "gen byte sub_fewcat = (y <= 2)\n\
                 svyset psu [pw=pw], strata(strata)\n\
                 svy, subpop(sub_fewcat): ologit y x1 x2 if x2 > -1.5 in 1/220",
                "y",
            ),
            // 2. Non-binary / extended-missing subpop + dof() on svyset and prefix
            (
                "gen double sub_ext = (_n <= 150)\n\
                 replace sub_ext = .a if _n <= 10\n\
                 svyset psu [pw=pw], strata(strata) dof(20)\n\
                 svy, subpop(sub_ext) dof(12): ologit y x1 x2",
                "y",
            ),
            // 3. Constant-only & all-collinear RHS
            (
                "svyset psu [pw=pw], strata(strata)\n\
                 svy: ologit y",
                "y",
            ),
            (
                "svyset psu [pw=pw], strata(strata)\n\
                 svy: oprobit y",
                "y",
            ),
            (
                "gen double xconst = 5\n\
                 svyset psu [pw=pw], strata(strata)\n\
                 svy: ologit y xconst",
                "y",
            ),
            // 4. Base factor level + exact duplicate + empty interaction cell
            (
                "gen double xdup = x1\n\
                 replace h = 1 if g == 3\n\
                 svyset psu [pw=pw], strata(strata)\n\
                 svy: ologit y ib2.g##i.h x1 xdup x2",
                "y",
            ),
            // 5. Extreme covariate scaling (x1 * 1e8) & huge weights (pw * 1e6)
            (
                "gen double x1_e8 = x1 * 1e8\n\
                 gen double pw_huge = pw * 1e6\n\
                 svyset psu [pw=pw_huge], strata(strata)\n\
                 svy: ologit y x1_e8",
                "y",
            ),
            // 6. Zero weights: missing x1 on zero-weight row, unique y on zero-weight row,
            //    subpop with zero weights, and stratum with only zero-weight rows omitted
            (
                "gen double pw0 = cond(_n <= 10, 0, pw)\n\
                 replace x1 = . if _n <= 5\n\
                 replace y = 9 if _n >= 6 & _n <= 10\n\
                 gen byte sub0 = (_n > 5 & _n <= 160)\n\
                 svyset psu [pw=pw0], strata(strata)\n\
                 svy, subpop(sub0): ologit y x1 x2",
                "y",
            ),
            (
                "gen double pw_st4 = cond(strata == 4, 0, pw)\n\
                 replace x1 = . if strata == 4 & _n <= 40\n\
                 svyset psu [pw=pw_st4], strata(strata)\n\
                 svy: ologit y x1 x2",
                "y",
            ),
            // 7. Singleton stratum across all four singleunit() modes
            (
                "clear\n\
                 set obs 100\n\
                 gen int st = cond(_n <= 90, 1 + mod(_n - 1, 3), 4)\n\
                 gen int p1 = cond(st < 4, st * 100 + 1 + mod(_n, 5), 401)\n\
                 gen double w1 = 1 + mod(_n, 3)\n\
                 gen double z1 = sin(_n * 0.71)\n\
                 gen double z2 = cos(_n * 1.17)\n\
                 gen byte yy = 1 + (0.6*z1 - 0.4*z2 + sin(_n * 2.3) > 0) + (0.6*z1 - 0.4*z2 + sin(_n * 2.3) > 0.8)\n\
                 svyset p1 [pw=w1], strata(st) singleunit(missing)\n\
                 svy: ologit yy z1 z2",
                "yy",
            ),
            (
                "clear\n\
                 set obs 100\n\
                 gen int st = cond(_n <= 90, 1 + mod(_n - 1, 3), 4)\n\
                 gen int p1 = cond(st < 4, st * 100 + 1 + mod(_n, 5), 401)\n\
                 gen double w1 = 1 + mod(_n, 3)\n\
                 gen double z1 = sin(_n * 0.71)\n\
                 gen double z2 = cos(_n * 1.17)\n\
                 gen byte yy = 1 + (0.6*z1 - 0.4*z2 + sin(_n * 2.3) > 0) + (0.6*z1 - 0.4*z2 + sin(_n * 2.3) > 0.8)\n\
                 svyset p1 [pw=w1], strata(st) singleunit(certainty)\n\
                 svy: ologit yy z1 z2",
                "yy",
            ),
            (
                "clear\n\
                 set obs 100\n\
                 gen int st = cond(_n <= 90, 1 + mod(_n - 1, 3), 4)\n\
                 gen int p1 = cond(st < 4, st * 100 + 1 + mod(_n, 5), 401)\n\
                 gen double w1 = 1 + mod(_n, 3)\n\
                 gen double z1 = sin(_n * 0.71)\n\
                 gen double z2 = cos(_n * 1.17)\n\
                 gen byte yy = 1 + (0.6*z1 - 0.4*z2 + sin(_n * 2.3) > 0) + (0.6*z1 - 0.4*z2 + sin(_n * 2.3) > 0.8)\n\
                 svyset p1 [pw=w1], strata(st) singleunit(scaled)\n\
                 svy: ologit yy z1 z2",
                "yy",
            ),
            (
                "clear\n\
                 set obs 100\n\
                 gen int st = cond(_n <= 90, 1 + mod(_n - 1, 3), 4)\n\
                 gen int p1 = cond(st < 4, st * 100 + 1 + mod(_n, 5), 401)\n\
                 gen double w1 = 1 + mod(_n, 3)\n\
                 gen double z1 = sin(_n * 0.71)\n\
                 gen double z2 = cos(_n * 1.17)\n\
                 gen byte yy = 1 + (0.6*z1 - 0.4*z2 + sin(_n * 2.3) > 0) + (0.6*z1 - 0.4*z2 + sin(_n * 2.3) > 0.8)\n\
                 svyset p1 [pw=w1], strata(st) singleunit(centered)\n\
                 svy: ologit yy z1 z2",
                "yy",
            ),
            // 8. Few-PSU regimes (df_r = 2 < k = 4 -> F/p missing, df_m = rank = 2; df_r = 4 == k -> F finite)
            (
                "clear\n\
                 set obs 60\n\
                 gen int st = 1\n\
                 gen int p1 = 1 + mod(_n - 1, 3)\n\
                 gen double w1 = 1 + 0.3 * mod(_n, 4)\n\
                 gen double z1 = sin(_n * 0.73)\n\
                 gen double z2 = cos(_n * 1.13)\n\
                 gen double z3 = sin(_n * 1.71 + 0.5)\n\
                 gen double z4 = cos(_n * 2.09 - 0.3)\n\
                 gen double lt = 0.5*z1 - 0.3*z2 + 0.4*z3 - 0.2*z4 + sin(_n * 2.7)\n\
                 gen byte yy = 1 + (lt > -0.3) + (lt > 0.6)\n\
                 svyset p1 [pw=w1], strata(st)\n\
                 svy: ologit yy z1 z2 z3 z4",
                "yy",
            ),
            (
                "clear\n\
                 set obs 100\n\
                 gen int st = 1\n\
                 gen int p1 = 1 + mod(_n - 1, 5)\n\
                 gen double w1 = 1 + 0.3 * mod(_n, 4)\n\
                 gen double z1 = sin(_n * 0.73)\n\
                 gen double z2 = cos(_n * 1.13)\n\
                 gen double z3 = sin(_n * 1.71 + 0.5)\n\
                 gen double z4 = cos(_n * 2.09 - 0.3)\n\
                 gen double lt = 0.5*z1 - 0.3*z2 + 0.4*z3 - 0.2*z4 + sin(_n * 2.7)\n\
                 gen byte yy = 1 + (lt > -0.3) + (lt > 0.6)\n\
                 svyset p1 [pw=w1], strata(st)\n\
                 svy: ologit yy z1 z2 z3 z4",
                "yy",
            ),
            // 9. Time-series operators (tsset + L.x1 + predict)
            (
                "tsset id t\n\
                 svyset id [pw=pw], strata(strata)\n\
                 svy: ologit y x1 L.x1 x2\n\
                 predict double pts, pr outcome(#2)",
                "pts",
            ),
        ],
    );
    let case = DiffCase::workflow("wave2c_m3_svy_ordered_subpop_edge_regimes", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(N_strata)",
            "e(N_strata_omit)",
            "e(N_psu)",
            "e(N_pop)",
            "e(df_r)",
            "e(rank)",
            "e(k)",
            "e(k_eq)",
            "e(k_eq_model)",
            "e(k_cat)",
            "e(k_autoCns)",
            "e(noconstant)",
            "e(consonly)",
        ]))
        .optional_scalars(strings(&[
            "e(N_sub)",
            "e(N_subpop)",
            "e(df_m)",
            "e(F)",
            "e(p)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)", "e(cat)"]))
        .require_sample(true)
        .tolerances(1e-5, 1e-5);
    run_bundle(&case);
}

#[test]
fn wave2c_m3_svy_ordered_postest_and_margins() {
    let script = packed_r_script(
        SVY_ORDERED_FIXTURE,
        &[
            // 1. predict (stub, outcome(#2), outcome(3), xb, stdp, offset vs nooffset)
            "svyset psu [pw=pw], strata(strata)\n\
             svy: ologit y x1 x2 i.g, offset(off)\n\
             predict double pstub*, pr\n\
             predict double p_val, pr outcome(3)\n\
             predict double p_nooff, pr outcome(#2) nooffset\n\
             predict double pxb, xb\n\
             predict double pxb_nooff, xb nooffset\n\
             predict double pse, stdp\n\
             keep pstub1 pstub2 pstub3 pstub4 p_val p_nooff pxb pxb_nooff pse",
            // 2. test (Korn-Graubard default, nosvyadjust, factor equality, cutpoint equality)
            "svyset psu [pw=pw], strata(strata)\n\
             svy: ologit y x1 x2 i.g\n\
             test x1 x2",
            "svyset psu [pw=pw], strata(strata)\n\
             svy: ologit y x1 x2 i.g\n\
             test x1 x2, nosvyadjust",
            "svyset psu [pw=pw], strata(strata)\n\
             svy: ologit y x1 x2 i.g\n\
             test 2.g = 3.g",
            "svyset psu [pw=pw], strata(strata)\n\
             svy: ologit y x1 x2 i.g\n\
             test [/]cut1 = [/]cut2",
            // 3. lincom & nlcom (including after drop x1)
            "svyset psu [pw=pw], strata(strata)\n\
             svy: ologit y x1 x2 i.g\n\
             drop x1\n\
             lincom x1 + 2*x2",
            "svyset psu [pw=pw], strata(strata)\n\
             svy: ologit y x1 x2 i.g\n\
             nlcom exp(_b[x1])",
            // 4. margins after svy: ologit (all outcomes, outcome(#2), dydx(*), at(), over(), xb, atmeans)
            "svyset psu [pw=pw], strata(strata)\n\
             svy: ologit y x1 x2 i.g\n\
             margins g",
            "svyset psu [pw=pw], strata(strata)\n\
             svy: ologit y x1 x2 i.g\n\
             margins g, predict(outcome(#2))",
            "svyset psu [pw=pw], strata(strata)\n\
             svy: ologit y x1 x2 i.g\n\
             margins, dydx(*) predict(outcome(#3))",
            "svyset psu [pw=pw], strata(strata)\n\
             svy: ologit y x1 x2 i.g\n\
             margins, at(x1=(-1 0 1)) predict(outcome(#2))",
            "svyset psu [pw=pw], strata(strata)\n\
             svy: ologit y x1 x2 i.g\n\
             margins g, over(h) predict(outcome(#2))",
            "svyset psu [pw=pw], strata(strata)\n\
             svy: ologit y x1 x2 i.g\n\
             margins g, predict(xb)",
            "svyset psu [pw=pw], strata(strata)\n\
             svy: ologit y x1 x2 i.g\n\
             margins g, atmeans predict(outcome(#2))",
            // 5. margins after svy: oprobit (all outcomes + dydx)
            "svyset psu [pw=pw], strata(strata)\n\
             svy: oprobit y x1 x2 i.g\n\
             margins g, predict(outcome(#2))",
            "svyset psu [pw=pw], strata(strata)\n\
             svy: oprobit y x1 x2 i.g\n\
             margins, dydx(x1 g) predict(outcome(#3))",
            // 6. margins after svy: ologit with [iw], subpop, subpop empty-cell estimability,
            //    offset/nooffset, zero weights, TS operators, and estpost margins
            "svyset psu [iw=pw], strata(strata)\n\
             svy: ologit y x1 x2 i.g\n\
             margins g, predict(outcome(#2))",
            "svyset psu [pw=pw], strata(strata)\n\
             svy, subpop(sub_omit): ologit y x1 x2 i.g\n\
             margins g, predict(outcome(#2))",
            "svyset psu [pw=pw], strata(strata)\n\
             gen byte sub_empty = (_n <= 180) & !(g == 3 & h == 2)\n\
             svy, subpop(sub_empty): ologit y i.g##i.h x1\n\
             margins g, predict(outcome(#2))",
            "svyset psu [pw=pw], strata(strata)\n\
             svy: ologit y x1 i.g, offset(off)\n\
             margins g, predict(outcome(#2) nooffset)",
            "svyset psu [pw=pw], strata(strata)\n\
             svy: ologit y x1 i.g, offset(off)\n\
             margins g, predict(nooffset)",
            "svyset psu [pw=pw], strata(strata)\n\
             svy: ologit y x1 i.g, offset(off)\n\
             margins g, predict(xb nooffset)",
            "gen double pw0 = cond(_n <= 10, 0, pw)\n\
             replace x1 = . if _n <= 5\n\
             svyset psu [pw=pw0], strata(strata)\n\
             svy: ologit y x1 x2 i.g\n\
             margins g, predict(outcome(#2))",
            "tsset id t\n\
             svyset id [pw=pw], strata(strata)\n\
             svy: ologit y x1 L.x1 x2\n\
             margins, dydx(x2) predict(outcome(#2))",
            "tsset id t\n\
             svyset id [pw=pw], strata(strata)\n\
             svy: ologit y x1 L.x1 x2\n\
             margins, dydx(L.x1) predict(outcome(#2))",
            "svyset psu [pw=pw], strata(strata)\n\
             svy: ologit y x1 x2 i.g\n\
             estpost margins g, predict(outcome(#2))",
        ],
    );
    let case = DiffCase::workflow("wave2c_m3_svy_ordered_postest_and_margins", script)
        .with_reference_ssc_packages(["estout"])
        .optional_scalars(strings(&[
            "r(N)",
            "r(df_r)",
            "r(F)",
            "r(p)",
            "r(df)",
            "r(estimate)",
            "r(se)",
            "r(lb)",
            "r(ub)",
        ]))
        .optional_matrices(strings(&["r(b)", "r(V)", "r(table)"]))
        .require_matrices(strings(&["e(b)", "e(V)"]))
        .tolerances(1e-5, 1e-5);
    run_bundle(&case);
}

#[test]
fn wave2c_m3_svy_ordered_error_contracts() {
    let script = r#"
clear all
set more off
set obs 80
gen int strata = 1 + mod(_n - 1, 4)
gen int psu = 1 + mod(_n - 1, 8)
gen int altpsu = 1 + mod(_n, 10)
gen double pw = 1 + mod(_n, 3)
gen double pw_neg = cond(_n == 1, -1, 1)
gen double x1 = sin(_n * 0.7)
gen double expv = exp(0.2 * x1)
gen byte y = 1 + mod(_n, 3)
gen byte yconst = 2

* svyset psu() error contracts
capture svyset psu, psu(altpsu)
scalar rc_psu_conflict = _rc
capture svyset, psu(_n)
scalar rc_psu_n = _rc
capture svyset, psu(psu strata)
scalar rc_psu_two = _rc
capture svyset, p(psu)
scalar rc_p_abbrev = _rc
capture svyset, ps(psu)
scalar rc_ps_abbrev = _rc
capture svyset, psu
scalar rc_psu_noparen = _rc
capture svyset, psu(psu) psu(psu)
scalar rc_psu_dup = _rc
capture svyset, PSU(psu)
scalar rc_psu_upper = _rc

* svy: ologit / oprobit error contracts
capture svy: ologit y x1
scalar rc_nosvyset = _rc

svyset psu [pw=pw]
capture svy: ologit y x1 [pw=pw]
scalar rc_cmd_wt = _rc
capture svy: ologit y x1, noconstant
scalar rc_noconst = _rc
capture svy: ologit y x1, vce(robust)
scalar rc_vce_rob = _rc
capture svy: ologit y x1, robust
scalar rc_rob = _rc
capture svy: ologit y x1, cluster(psu)
scalar rc_clust = _rc
capture svy: ologit y x1, exposure(expv)
scalar rc_expos = _rc
capture svy: oprobit y x1, or
scalar rc_oprob_or = _rc
capture svy, or: oprobit y x1
scalar rc_prefix_oprob_or = _rc
capture svy: ologit y x1, or eform
scalar rc_or_eform = _rc
capture svy, or: ologit y x1, eform
scalar rc_prefix_or_eform = _rc
capture svy, eform: ologit y x1, or
scalar rc_prefix_eform_or = _rc
qui ologit y x1
capture ologit, vce(robust)
scalar rc_olog_replay_vce = _rc
qui mlogit y x1
capture margins, predict(outcome(1) nooffset)
scalar rc_mlog_nooff = _rc
capture svy: ologit y x1, bogusopt
scalar rc_bogus = _rc
capture svy: ologit yconst x1
scalar rc_yconst = _rc
capture svy: ologit y x1 if x1 > 999
scalar rc_noobs = _rc

svyset psu [pw=pw_neg]
capture svy: ologit y x1
scalar rc_neg_pw = _rc

svyset psu [pw=pw]
drop psu
capture svy: ologit y x1
scalar rc_drop_psu = _rc

* @OBSERVE
"#;
    let case = DiffCase::workflow("wave2c_m3_svy_ordered_error_contracts", script).require_scalars(
        strings(&[
            "scalar(rc_psu_conflict)",
            "scalar(rc_psu_n)",
            "scalar(rc_psu_two)",
            "scalar(rc_p_abbrev)",
            "scalar(rc_ps_abbrev)",
            "scalar(rc_psu_noparen)",
            "scalar(rc_psu_dup)",
            "scalar(rc_psu_upper)",
            "scalar(rc_nosvyset)",
            "scalar(rc_cmd_wt)",
            "scalar(rc_noconst)",
            "scalar(rc_vce_rob)",
            "scalar(rc_rob)",
            "scalar(rc_clust)",
            "scalar(rc_expos)",
            "scalar(rc_oprob_or)",
            "scalar(rc_prefix_oprob_or)",
            "scalar(rc_or_eform)",
            "scalar(rc_prefix_or_eform)",
            "scalar(rc_prefix_eform_or)",
            "scalar(rc_olog_replay_vce)",
            "scalar(rc_mlog_nooff)",
            "scalar(rc_bogus)",
            "scalar(rc_yconst)",
            "scalar(rc_noobs)",
            "scalar(rc_neg_pw)",
            "scalar(rc_drop_psu)",
        ]),
    );
    run_bundle(&case);
}

#[test]
fn wave2c_m3_svy_ordered_fail_closed_guards() {
    let mut session = StataSession::new(std::env::temp_dir());
    let setup = r#"
clear all
set obs 120
gen int id = 1 + int((_n - 1) / 4)
gen int t = 1 + mod(_n - 1, 4)
tsset id t
gen int strata = 1 + mod(id - 1, 3)
gen int psu = id
gen int psu2 = 1 + mod(_n, 10)
gen double pw = 1.0 + 0.3 * mod(_n, 5)
gen double x1 = sin(_n * 0.73) * 1.3
gen double x2 = cos(_n * 1.13) * 1.1
gen byte g = 1 + mod(_n - 1, 3)
gen double lat = 0.6*x1 - 0.4*x2 + 0.3*(g == 2) - 0.5*(g == 3) + sin(_n * 2.1)
gen byte y = 1 + (lat > -0.3) + (lat > 0.6)
svyset [pw=pw], psu(psu) strata(strata)
"#;
    session
        .run_script(setup)
        .expect("setup should succeed cleanly");

    let cases: &[(&str, i32)] = &[
        ("svy: ologit y x1 x2, constraints(1)", 199),
        ("svy: ologit y x1 x2, collinear", 199),
        ("svy, vce(brr): ologit y x1 x2", 199),
        ("svyset psu || psu2", 199),
        (
            "svy: ologit y x1 x2 i.g\nmargins g, vce(unconditional) predict(outcome(#2))",
            199,
        ),
    ];

    for (cmd, expected_rc) in cases {
        let err = session
            .run_script(cmd)
            .expect_err(&format!("expected fail-closed error for `{cmd}`"));
        assert_eq!(err.rc(), *expected_rc, "unexpected rc for `{cmd}`: {err:?}");
    }

    // Verify printed table header & exponentiated slope vs raw cutpoints on `svy: ologit, or`,
    // `svy, eform: ologit`, and table suppression under `svy, notable: ologit`.
    let out_or = session
        .run_script("svy: ologit y x1 x2, or")
        .expect("svy: ologit, or should succeed");
    let text_or = &out_or.output;
    assert!(
        text_or.contains("Odds ratio"),
        "expected Odds ratio header in printed table:\n{text_or}"
    );
    let out_notable = session
        .run_script("svy, notable: ologit y x1 x2")
        .expect("svy, notable: ologit should succeed");
    let text_notable = &out_notable.output;
    assert!(
        !text_notable.contains("cut1"),
        "expected notable to suppress coefficient table:\n{text_notable}"
    );
    // Verify bare ologit display replay options (`coeflegend`, `cformat`, `noci`, `nopvalues`,
    // `nofvlabel`, `fvwrap`) succeed while `ologit, eform` is rejected with r(198).
    session
        .run_script("ologit y x1 x2\nologit, coeflegend cformat(%9.3f) pformat(%6.3f) sformat(%8.2f) noci nopvalues nofvlabel fvwrap(2)")
        .expect("bare ologit display replay options should succeed");
    let err_eform = session
        .run_script("ologit, eform")
        .expect_err("bare ologit, eform must fail with r(198)");
    assert_eq!(err_eform.rc(), 198);
    // Verify non-cutpoint `/` auxiliary rows keep z & p-value columns in printed tables.
    let out_heck = session
        .run_script("gen byte sel = x1 + sin(_n) > 0\ngen double yc = 2*x1 + cos(_n)\nheckman yc x1, select(sel = x1 x2)")
        .expect("heckman should succeed");
    let athrho_line = out_heck
        .output
        .lines()
        .find(|l| l.contains("athrho"))
        .expect("expected athrho row in heckman printed table");
    assert!(
        athrho_line.split_whitespace().count() >= 8,
        "expected z and P>|z| columns on heckman /athrho row, got: {athrho_line}"
    );
}

#[test]
fn wave2c_m3_r2_shared_svy_eform_and_zero_weight() {
    let script = r#"
clear all
set more off
set seed 20261217
set obs 600
gen id = ceil(_n/6)
gen st = ceil(id/25)
gen psu = id
gen x1 = rnormal()
gen x2 = rnormal()
gen d  = mod(_n,2)
gen pw = 1 + mod(_n,3)
gen pw0 = pw
replace pw0 = 0 if mod(_n,11)==0
gen y  = 1 + (x1+rnormal()>-.5) + (x1+rnormal()>.7)
gen yb = x1+rnormal()>0
gen yc = 2*x1+rnormal()
gen cnt = floor(exp(.3*x1)+runiform())
gen g3 = 1+mod(_n,3)
gen gm = g3
replace gm = . if mod(_n,22)==0

* 1. Zero-weight missing over()/tabulate/proportion rows (R1 P1-1)
svyset psu [pw=pw0], strata(st)
svy: mean yc, over(gm)
* @OBSERVE
svy: total yc, over(gm)
* @OBSERVE
svy: proportion gm
* @OBSERVE
svyset [pw=pw0]
svy: mean yc, over(gm)
* @OBSERVE
svy: tabulate gm d
* @OBSERVE

* 2. margins, noesample zero-weight r(N) on svy vs non-svy
svyset psu [pw=pw0], strata(st)
svy: ologit y x1 i.g3 if _n <= 400
margins g3, noesample predict(outcome(#2))
* @OBSERVE
ologit y x1 i.g3 [pw=pw0] if _n <= 400
margins g3, noesample predict(outcome(#2))
* @OBSERVE

* 3. Rank-deficient V under few-PSU subpop (R1 P1-2: F/p must be missing)
clear
set seed 5
set obs 500
gen int psu = 1 + int((_n-1)/20)
gen int st = 1 + mod(psu,4)
gen double pw = exp(0.5*rnormal())*30000
gen double x1 = rnormal()
gen double x2 = 40 + 12*rnormal()
gen byte fem = runiform()<.5
gen byte ed = 1+floor(4*runiform())
gen double l = .5*x1 + .02*(x2-40) + .4*fem + .3*(ed==3) + ln(1/runiform()-1)
gen byte y = 1 + (l>0) + (l>1.1)
gen byte yb = l>.5
gen int cnt = floor(exp(.3*x1+.2*fem)*(-2*ln(runiform())))
gen double frac = 1/(1+exp(-l))
gen double yc = l
svyset psu [pw=pw], strata(st)
svy, subpop(if psu<=6): regress yc x1 x2 i.ed fem
* @OBSERVE
svy, subpop(if psu<=6): fracreg logit frac x1 x2 i.ed fem
* @OBSERVE
svy, subpop(if psu<=6): poisson cnt x1 x2 i.ed fem
* @OBSERVE

* 4. Exponentiated r(table) under svy, eform: and svy: ologit, or (R1 P1-3)
svy, eform: logit yb x1
* @OBSERVE
svy, eform: regress yc x1
* @OBSERVE
svy, eform: poisson cnt x1
* @OBSERVE
svy: ologit y x1, or
* @OBSERVE
svy, or: ologit y x1
* @OBSERVE
svy, eform: oprobit y x1
* @OBSERVE
"#;
    let case = DiffCase::workflow("wave2c_m3_r2_shared_svy_eform_and_zero_weight", script)
        .optional_scalars(strings(&[
            "e(N)", "e(N_psu)", "e(df_r)", "e(F)", "e(p)", "r(N)",
        ]))
        .optional_matrices(strings(&["e(b)", "e(V)", "r(b)", "r(V)", "r(table)"]))
        .tolerances(1e-5, 1e-5);
    run_bundle(&case);
}

#[test]
fn wave2c_m3_r3_predict_r_and_aux_stats() {
    let script = r#"
clear all
set more off
set seed 20261217
set obs 600
gen x1 = rnormal()
gen x2 = 20 + 30*runiform()
gen x3 = runiform()
gen u  = rnormal()
gen y  = 1 + (x1+u+rnormal()>-.5) + (x1+u+rnormal()>.7)
gen sel = x1+x3+u+rnormal()>0
gen d  = x3+.6*u+rnormal()>.3
gen yc = 2*x1+u+rnormal()
gen g3 = 1 + mod(_n, 3)
gen pw0 = cond(mod(_n, 11) == 0, 0, 1 + mod(_n, 3))

* 1. predict preserves r() for mlogit one-var and ologit/oprobit xb/stdp (R2 P1-1)
qui mlogit y x1 x2
qui summarize x2
qui predict p1, outcome(2)
gen byte hi = x2 > r(mean)
qui count if hi
scalar cnt_mlog_pr = r(N)
drop hi p1

qui summarize x2
qui predict p1, xb outcome(2)
gen byte hi = x2 > r(mean)
qui count if hi
scalar cnt_mlog_xb = r(N)
drop hi p1

qui ologit y x1 x2
qui summarize x2
qui predict p1, xb
gen byte hi = x2 > r(mean)
qui count if hi
scalar cnt_olog_xb = r(N)
drop hi p1

qui summarize x2
qui predict p1, stdp
gen byte hi = x2 > r(mean)
qui count if hi
scalar cnt_olog_stdp = r(N)
drop hi p1

qui oprobit y x1 x2
qui summarize x2
qui predict p1, xb
gen byte hi = x2 > r(mean)
qui count if hi
scalar cnt_oprob_xb = r(N)
drop hi p1

* 2. Non-cutpoint `/` auxiliary params retain z & p-value in r(table) (R2 P1-2)
qui bootstrap, reps(20) seed(3): heckman yc x1 x2, select(sel = x1 x3)
matrix T = r(table)
scalar z_heck_ath = T[3, colnumb(T, "/:athrho")]
scalar p_heck_ath = T[4, colnumb(T, "/:athrho")]
scalar z_heck_lns = T[3, colnumb(T, "/:lnsigma")]
scalar p_heck_lns = T[4, colnumb(T, "/:lnsigma")]

qui bootstrap, reps(20) seed(3): etregress yc x1, treat(d = x1 x3)
matrix T = r(table)
scalar z_etr_ath = T[3, colnumb(T, "/:athrho")]
scalar p_etr_ath = T[4, colnumb(T, "/:athrho")]
scalar z_etr_lns = T[3, colnumb(T, "/:lnsigma")]
scalar p_etr_lns = T[4, colnumb(T, "/:lnsigma")]

qui bootstrap, reps(20) seed(3): biprobit (sel = x1) (d = x3)
matrix T = r(table)
scalar z_bip_ath = T[3, colnumb(T, "/:athrho")]
scalar p_bip_ath = T[4, colnumb(T, "/:athrho")]

qui bootstrap, reps(20) seed(3): truncreg yc x1, ll(-1)
matrix T = r(table)
scalar z_trn_sig = T[3, colnumb(T, "/:sigma")]
scalar p_trn_sig = T[4, colnumb(T, "/:sigma")]

* 3. margins, noesample after [iw=] with zero weights preserves full r(N) = 600 (R2 P2)
qui ologit y x1 i.g3 [iw=pw0] if _n <= 400
margins g3, noesample predict(outcome(#2))
* @OBSERVE
"#;
    let case = DiffCase::workflow("wave2c_m3_r3_predict_r_and_aux_stats", script)
        .require_scalars(strings(&[
            "scalar(cnt_mlog_pr)",
            "scalar(cnt_mlog_xb)",
            "scalar(cnt_olog_xb)",
            "scalar(cnt_olog_stdp)",
            "scalar(cnt_oprob_xb)",
            "scalar(z_heck_ath)",
            "scalar(p_heck_ath)",
            "scalar(z_heck_lns)",
            "scalar(p_heck_lns)",
            "scalar(z_etr_ath)",
            "scalar(p_etr_ath)",
            "scalar(z_etr_lns)",
            "scalar(p_etr_lns)",
            "scalar(z_bip_ath)",
            "scalar(p_bip_ath)",
            "scalar(z_trn_sig)",
            "scalar(p_trn_sig)",
            "r(N)",
        ]))
        .require_matrices(strings(&["r(b)", "r(V)", "r(table)"]))
        .tolerances(2e-4, 2e-4);
    run_bundle(&case);
}
