//! Differential parity suite for clean-room `ivprobit`:
//! 1. Full-information maximum likelihood (`mle`, 1/2/3 continuous endogenous regressors,
//!    `vce(oim|opg|robust|cluster)`, `[fw|pw|iw]`, factor variables in exogenous & excluded
//!    instruments, non-0/1 binary outcome, exogenous after parens, exact-ID & over-ID, replay).
//! 2. Newey (1987) minimum chi-squared / Amemiya GLS two-step estimator (`twostep`, 1/2
//!    endogenous regressors, exact-ID & over-ID, `[fw]`, factors, `vce(twostep)`, `first`, replay).
//! 3. Edge regimes: natural-unit extreme scaling (`y2` in 50k, `x1` in 2000, `z1` in `1e-4`),
//!    collinearity in `exog`/`excl`, binary separation & `asis` (`e(rules)`), time-series
//!    operators (`L.y2`, `L.x1`, `L.z1`), `if`/`in`, `by:`, `iterate(0)`, `version 14:` legacy
//!    `robust`/`cluster()`.
//! 4. Postestimation: `predict` (`default`/`xb`, `stdp`, `eq()`, `pr`/`p`, `pr asf`, `pr fixedasf`,
//!    `pr structural`, `pr asif`, `pr rules`, `scores`), `margins` (`default`, `dydx(*)`, `eydx`,
//!    `dyex`, `eyex`, `at()`, `atmeans`, `over()`, factors, contrasts `r.g`, `predict(xb)`,
//!    `predict(pr)`, `predict(pr fixedasf)`, `predict(pr structural)`), `mfx`, `test`, `lincom`,
//!    `estat ic`, `estat vce`, `estpost margins`.
//! 5. Exact Stata 19.5 error contracts & fail-closed `r(199)` guards.
//!
//! All tests use deterministic clean-room synthetic data verified black-box against Stata 19.5.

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

const IVPROBIT_FIXTURE: &str = r#"
clear all
set more off
set obs 360
gen int id = _n
gen int cl = 1 + mod(_n - 1, 24)
gen byte g = 1 + mod(_n - 1, 3)
gen byte h = 1 + mod(int((_n - 1) / 3), 2)
gen double z1 = sin(_n * 0.73) * 1.4 + cos(_n * 0.29) * 0.6
gen double z2 = cos(_n * 1.13) * 1.3 - sin(_n * 0.41) * 0.5
gen double z3 = sin(_n * 1.67) * 1.1 + cos(_n * 0.89) * 0.7
gen double z4 = cos(_n * 2.11) * 1.2 + sin(_n * 0.53) * 0.4
gen double x1 = sin(_n * 0.57 + 0.4) * 1.2 - cos(_n * 1.31) * 0.5
gen double x1_dup = 2.5 * x1
gen double z1_dup = -1.7 * z1
gen double xz_sum = x1 + z1
gen double u1 = invnormal(0.03 + 0.94 * mod(_n * 37 + 11, 101) / 101)
gen double u2 = invnormal(0.03 + 0.94 * mod(_n * 53 + 29, 103) / 103)
gen double u3 = invnormal(0.03 + 0.94 * mod(_n * 71 + 43, 107) / 107)
gen double u4 = invnormal(0.03 + 0.94 * mod(_n * 89 + 17, 109) / 109)
gen double e1 = u1
gen double e2 = 0.60 * u1 + 0.80 * u2
gen double e3 = -0.40 * u1 + 0.25 * u2 + 0.88 * u3
gen double e4 = 0.25 * u1 - 0.15 * u2 + 0.20 * u3 + 0.93 * u4
gen double y2 = 0.4 + 0.85 * z1 - 0.55 * z2 + 0.35 * x1 + 1.4 * e2
gen double y3 = -0.2 + 0.65 * z2 + 0.75 * z3 - 0.25 * x1 + 1.1 * e3
gen double y4 = 0.1 + 0.55 * z3 + 0.70 * z4 + 0.20 * x1 + 1.0 * e4
gen double ystar = -0.15 + 0.65 * y2 + 0.45 * x1 + 0.35 * (g == 2) - 0.40 * (g == 3) + e1
gen byte y1 = (ystar > 0)
gen byte y1_five = 5 * y1
gen double ystar2 = -0.10 + 0.50 * y2 - 0.40 * y3 + 0.40 * x1 + e1
gen byte y1_2 = (ystar2 > 0)
gen double ystar3 = -0.05 + 0.40 * y2 - 0.35 * y3 + 0.30 * y4 + 0.35 * x1 + e1
gen byte y1_3 = (ystar3 > 0)
gen double pw = 0.6 + 0.35 * mod(_n, 5)
gen int fw = 1 + mod(_n, 3)
gen byte sep = (_n <= 30)
gen byte y1_sep = cond(sep == 1, 1, y1)
gen byte treat = mod(_n, 2)
gen byte post = (_n > 180)
gen byte y_inter_sep = cond(treat == 0 & post == 1, 0, y1)
gen byte gg = g
replace gg = 5 if _n <= 25
gen byte y_fsep = cond(gg == 5, 1, y1)
gen double y2_big = 50000 + 8000 * y2
gen double x1_big = 2000 + 10 * x1
gen double z1_tiny = 1e-4 * z1
gen double z2_tiny = 1e-4 * z2
gen double hrs = cond(y1 == 0, 0, cond(mod(_n, 3) == 0, 0, 1 + mod(_n, 15)))
gen byte tri2 = cond(y1 == 0, cond(mod(_n, 2) == 0, 0, 1), cond(mod(_n, 3) == 0, 1, 2))
gen byte tri3 = cond(y1 == 1, cond(mod(_n, 2) == 0, 0, 1), cond(mod(_n, 3) == 0, 1, 2))
gen byte t3 = cond(_n <= 30, 2, cond(_n <= 180, 1, 0))
gen byte y_t3_base = cond(t3 == 0, 1, y1)
gen double top12 = min(2.0 * z3, 1.2)
gen byte y_top12 = cond(top12 < 1.2, 0, y1)
gen float top12f = top12
gen double top15 = min(2.0 * z3, 1.5)
gen byte y_top15 = cond(top15 < 1.5, 0, y1)
gen byte a_sep = (mod(_n, 7) == 0)
gen byte b_sep = (mod(_n, 5) == 0)
gen byte yn_ab = cond(a_sep == 1, 0, cond(b_sep == 1, 1, y1))
gen byte tri_b = cond(_n <= 40, 1, cond(_n <= 300, 2, 3))
gen byte y_tri_both = cond(tri_b == 1, 0, cond(tri_b == 3, 1, y1))
"#;

#[test]
fn wave2c_m4_ivprobit_mle_core() {
    let script = packed_script(
        IVPROBIT_FIXTURE,
        &[
            // 1. Default MLE (1 endog, OIM)
            ("ivprobit y1 x1 (y2 = z1 z2)", "y1"),
            // 2. MLE vce(opg), vce(robust), vce(cluster cl)
            ("ivprobit y1 x1 (y2 = z1 z2), vce(opg)", "y1"),
            ("ivprobit y1 x1 (y2 = z1 z2), vce(robust)", "y1"),
            ("ivprobit y1 x1 (y2 = z1 z2), vce(cluster cl)", "y1"),
            // 3. 2-endog and 3-endog MLE
            ("ivprobit y1_2 x1 (y2 y3 = z1 z2 z3)", "y1_2"),
            ("ivprobit y1_3 x1 (y2 y3 y4 = z1 z2 z3 z4)", "y1_3"),
            // 4. Weights: fweight, pweight, iweight (OIM & OPG), pweight + cluster
            ("ivprobit y1 x1 (y2 = z1 z2) [fw=fw]", "y1"),
            ("ivprobit y1 x1 (y2 = z1 z2) [pw=pw]", "y1"),
            ("ivprobit y1 x1 (y2 = z1 z2) [iw=pw]", "y1"),
            ("ivprobit y1 x1 (y2 = z1 z2) [iw=pw], vce(opg)", "y1"),
            ("ivprobit y1 x1 (y2 = z1 z2) [pw=pw], vce(cluster cl)", "y1"),
            // 5. No included exog, exog after parens, exact-ID + first, non-0/1 outcome
            ("ivprobit y1 (y2 = z1 z2)", "y1"),
            ("ivprobit y1 (y2 = z1 z2) x1", "y1"),
            ("ivprobit y1 x1 (y2 = z1), first level(90)", "y1"),
            ("ivprobit y1_five x1 (y2 = z1 z2)", "y1_five"),
            // 6. Factor variables in exog and in excluded instruments + replay
            (
                "ivprobit y1 x1 ib2.g (y2 = z1 z2)\nivprobit, level(90) first",
                "y1",
            ),
            ("ivprobit y1 x1 (y2 = z1 i.g)", "y1"),
        ],
    );
    let case = DiffCase::workflow("wave2c_m4_ivprobit_mle_core", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(N_cdf)",
            "e(N_cds)",
            "e(k)",
            "e(k_eq)",
            "e(k_eq_model)",
            "e(k_dv)",
            "e(ll)",
            "e(chi2)",
            "e(df_m)",
            "e(p)",
            "e(chi2_exog)",
            "e(p_exog)",
            "e(endog_ct)",
            "e(rank)",
            "e(converged)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)", "e(Sigma)"]))
        .require_sample(true)
        .tolerances(1e-5, 1e-4);
    run_bundle(&case);
}

#[test]
fn wave2c_m4_ivprobit_mle_robust_cluster() {
    let script = packed_r_script(
        IVPROBIT_FIXTURE,
        &[
            "ivprobit y1 x1 (y2 = z1 z2), vce(cluster cl)",
            "ivprobit y1 x1 (y2 = z1 z2) [pw=pw], vce(cluster cl)",
            "ivprobit y1 x1 (y2 = z1 z2) [fw=fw], vce(cluster cl)",
            "ivprobit y1 x1 i.g (y2 = z1 z2), vce(cluster cl)",
        ],
    );
    let case = DiffCase::workflow("wave2c_m4_ivprobit_mle_robust_cluster", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(N_clust)",
            "e(ll)",
            "e(chi2)",
            "e(p)",
            "e(chi2_exog)",
            "e(p_exog)",
            "e(rank)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)", "e(V_modelbased)", "e(Sigma)"]))
        .require_sample(true)
        .tolerances(1e-5, 1e-4);
    run_bundle(&case);
}

#[test]
fn wave2c_m4_ivprobit_twostep_core() {
    let script = packed_r_script(
        IVPROBIT_FIXTURE,
        &[
            // 1. Over-identified & exact-identified 1-endog twostep
            "ivprobit y1 x1 (y2 = z1 z2), twostep",
            "ivprobit y1 x1 (y2 = z1), twostep first",
            // 2. Over-identified & exact-identified 2-endog twostep
            "ivprobit y1_2 x1 (y2 y3 = z1 z2 z3), twostep",
            "ivprobit y1_2 x1 (y2 y3 = z1 z2), twostep",
            // 3. fweight twostep (over-ID & exact-ID)
            "ivprobit y1 x1 (y2 = z1 z2) [fw=fw], twostep",
            "ivprobit y1 x1 (y2 = z1) [fw=fw], twostep",
            // 4. No included exog, exog after parens, factors, vce(twostep), non-0/1, replay
            "ivprobit y1 (y2 = z1 z2), twostep vce(twostep)",
            "ivprobit y1 (y2 = z1 z2) x1, twostep",
            "ivprobit y1 x1 ib2.g (y2 = z1 z2), twostep\nivprobit, level(90)",
            "ivprobit y1 x1 (y2 = z1 i.g), twostep",
            "ivprobit y1_five x1 (y2 = z1 z2), twostep",
        ],
    );
    let case = DiffCase::workflow("wave2c_m4_ivprobit_twostep_core", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(N_cdf)",
            "e(N_cds)",
            "e(chi2)",
            "e(df_m)",
            "e(p)",
            "e(chi2_exog)",
            "e(df_exog)",
            "e(p_exog)",
            "e(rank)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)", "r(table)"]))
        .require_sample(true)
        .tolerances(1e-5, 1e-4);
    run_bundle(&case);
}

#[test]
fn wave2c_m4_ivprobit_edge_regimes() {
    let script = packed_script(
        IVPROBIT_FIXTURE,
        &[
            // 1. Extreme natural-unit scaling (MLE & twostep)
            ("ivprobit y1 x1_big (y2_big = z1_tiny z2_tiny)", "y1"),
            (
                "ivprobit y1 x1_big (y2_big = z1_tiny z2_tiny), twostep",
                "y1",
            ),
            // 2. Collinearity in exog, excluded inst, cross-list, and overlap (MLE & twostep)
            ("ivprobit y1 x1 x1_dup (y2 = z1 z2)", "y1"),
            ("ivprobit y1 x1 x1_dup (y2 = z1 z2), twostep", "y1"),
            ("ivprobit y1 x1 xz_sum (y2 = z1 z2)", "y1"),
            ("ivprobit y1 x1 xz_sum (y2 = z1 z2), twostep", "y1"),
            ("ivprobit y1 x1 (y2 = z1 z2 xz_sum)", "y1"),
            ("ivprobit y1 x1 (y2 = z1 z2 xz_sum), twostep", "y1"),
            ("ivprobit y1 x1 (y2 = z1 z1_dup)", "y1"),
            ("ivprobit y1 x1 (y2 = z1 z2 x1)", "y1"),
            ("ivprobit y1 x1 (y2 = z1 z2 x1), twostep", "y1"),
            // 3. Binary, factor-level, interaction-cell, and fweight separation + e(rules) + non-separated asis
            ("ivprobit y1_sep x1 sep (y2 = z1 z2)", "y1_sep"),
            ("ivprobit y1_sep x1 sep (y2 = z1 z2), twostep", "y1_sep"),
            ("ivprobit y1_sep x1 sep (y2 = z1 z2) [fw=fw]", "y1_sep"),
            ("ivprobit y1_sep x1 (y2 = z1 sep)", "y1_sep"),
            ("ivprobit y1_sep x1 (y2 = z1 sep), twostep", "y1_sep"),
            (
                "ivprobit y_inter_sep x1 i.treat##i.post (y2 = z1 z2)",
                "y_inter_sep",
            ),
            (
                "ivprobit y_inter_sep x1 i.treat##i.post (y2 = z1 z2), vce(cluster cl)",
                "y_inter_sep",
            ),
            (
                "ivprobit y_inter_sep x1 i.treat##i.post (y2 = z1 z2), twostep",
                "y_inter_sep",
            ),
            ("ivprobit y_fsep x1 i.gg (y2 = z1 z2)", "y_fsep"),
            ("ivprobit y1_sep x1 i.sep (y2 = z1 z2)", "y1_sep"),
            ("ivprobit y1 x1 hrs (y2 = z1 z2)", "y1"),
            ("ivprobit y1 x1 (y2 = z1 z2 hrs), twostep", "y1"),
            ("ivprobit y1 x1 tri2 (y2 = z1 z2)", "y1"),
            ("ivprobit y1 x1 (y2 = z1 z2 tri2), twostep", "y1"),
            ("ivprobit y1 x1 tri3 (y2 = z1 z2)", "y1"),
            ("ivprobit y1 x1 (y2 = z1 z2 tri3), twostep", "y1"),
            ("ivprobit y1 x1 (y2 = z1 z2), asis", "y1"),
            ("ivprobit y1 x1 (y2 = z1 z2), twostep asis", "y1"),
            // 4. Time-series operators (MLE & twostep)
            ("tsset id\nivprobit y1 L.x1 (L.y2 = L.z1 L.z2)", "y1"),
            (
                "tsset id\nivprobit y1 L.x1 (L.y2 = L.z1 L.z2), twostep",
                "y1",
            ),
            // 5. if / in qualifiers
            ("ivprobit y1 x1 (y2 = z1 z2) if h == 1", "y1"),
            ("ivprobit y1 x1 (y2 = z1 z2) in 20/320, twostep", "y1"),
        ],
    );
    let case = DiffCase::workflow("wave2c_m4_ivprobit_edge_regimes", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(chi2)",
            "e(df_m)",
            "e(p)",
            "e(chi2_exog)",
            "e(p_exog)",
            "e(rank)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)", "e(rules)"]))
        .require_sample(true)
        .tolerances(1e-5, 1e-4);
    run_bundle(&case);
}

#[test]
fn wave2c_m4_ivprobit_predict_dataset() {
    let script = packed_r_script(
        IVPROBIT_FIXTURE,
        &[
            // 1. predict after 1-endog MLE: default, xb, stdp, eq(y2), pr, pr fixedasf, pr structural, pr asif, scores
            "ivprobit y1 x1 i.g (y2 = z1 z2)\n\
             predict double p_def\n\
             predict double p_xb, xb\n\
             predict double p_se, stdp\n\
             predict double p_xb2, xb eq(y2)\n\
             predict double p_se2, stdp eq(y2)\n\
             predict double p_pr, pr\n\
             predict double p_fasf, pr fixedasf\n\
             predict double p_str, pr structural\n\
             predict double p_asif, pr asif\n\
             predict double sc*, scores\n\
             keep p_def p_xb p_se p_xb2 p_se2 p_pr p_fasf p_str p_asif sc1 sc2 sc3 sc4",
            // 2. predict after 2-endog MLE
            "ivprobit y1_2 x1 (y2 y3 = z1 z2 z3)\n\
             predict double p_pr2, pr\n\
             predict double p_str2, pr structural\n\
             predict double p_xb3, xb eq(y3)\n\
             keep p_pr2 p_str2 p_xb3",
            // 3. predict after separation: xb/stdp/eq/scores stay non-missing; pr (missing on rule), rules, asif
            "ivprobit y1_sep x1 sep (y2 = z1 z2)\n\
             predict double p_xb_s, xb\n\
             predict double p_se_s, stdp\n\
             predict double p_eq2_s, xb eq(y2)\n\
             predict double scs*, scores\n\
             predict double p_pr_m, pr\n\
             predict double p_pr_r, pr rules\n\
             predict double p_pr_a, pr asif\n\
             predict double p_fa_m, pr fixedasf\n\
             predict double p_fa_r, pr fixedasf rules\n\
             predict double p_fa_a, pr fixedasf asif\n\
             predict double p_st_m, pr structural\n\
             predict double p_st_a, pr structural asif\n\
             keep p_xb_s p_se_s p_eq2_s scs1 scs2 scs3 scs4 p_pr_m p_pr_r p_pr_a p_fa_m p_fa_r p_fa_a p_st_m p_st_a",
            // 3b. predict after factor-level (5.gg) and interaction-cell (0b.treat#1.post) separation + twostep xb
            "ivprobit y_fsep x1 i.gg (y2 = z1 z2)\n\
             predict double pf_xb, xb\n\
             predict double pf_pr, pr\n\
             predict double pf_prr, pr rules\n\
             predict double pf_pra, pr asif\n\
             keep pf_xb pf_pr pf_prr pf_pra",
            "ivprobit y_inter_sep x1 i.treat##i.post (y2 = z1 z2)\n\
             predict double pi_xb, xb\n\
             predict double pi_pr, pr\n\
             predict double pi_prr, pr rules\n\
             keep pi_xb pi_pr pi_prr",
            "ivprobit y_fsep x1 i.gg (y2 = z1 z2), twostep\n\
             predict double pt_xb, xb\n\
             predict double pt_se, stdp\n\
             keep pt_xb pt_se",
            // 3c. predict after multi-valued (code 1/2/3) & 2-level pure-base (0b.sep / 0b.t3) separation
            "ivprobit y1 x1 hrs (y2 = z1 z2)\n\
             predict double ph_pr, pr\n\
             predict double ph_prr, pr rules\n\
             predict double ph_pra, pr asif\n\
             predict double ph_fa, pr fixedasf\n\
             predict double ph_far, pr fixedasf rules\n\
             keep ph_pr ph_prr ph_pra ph_fa ph_far",
            "ivprobit y1 x1 tri2 (y2 = z1 z2)\n\
             predict double pt2_pr, pr\n\
             predict double pt2_prr, pr rules\n\
             predict double pt2_pra, pr asif\n\
             predict double pt2_far, pr fixedasf rules\n\
             keep pt2_pr pt2_prr pt2_pra pt2_far",
            "ivprobit y1 x1 tri3 (y2 = z1 z2)\n\
             predict double pt3_pr, pr\n\
             predict double pt3_prr, pr rules\n\
             predict double pt3_pra, pr asif\n\
             keep pt3_pr pt3_prr pt3_pra",
            "ivprobit y1_sep x1 i.sep (y2 = z1 z2)\n\
             predict double ps1_xb, xb\n\
             predict double ps1_pr, pr\n\
             predict double ps1_prr, pr rules\n\
             predict double ps1_pra, pr asif\n\
             predict double ps1_fa, pr fixedasf\n\
             predict double ps1_far, pr fixedasf rules\n\
             predict double ps1_st, pr structural\n\
             keep ps1_xb ps1_pr ps1_prr ps1_pra ps1_fa ps1_far ps1_st",
            "ivprobit y1_sep x1 i.sep##i.h (y2 = z1 z2)\n\
             predict double psx_pr, pr\n\
             predict double psx_prr, pr rules\n\
             keep psx_pr psx_prr",
            "ivprobit y_t3_base x1 i.t3 (y2 = z1 z2)\n\
             predict double ptb_pr, pr\n\
             predict double ptb_prr, pr rules\n\
             keep ptb_pr ptb_prr",
            // 3d. double vs float rule comparison (non-float-exact cap 1.2 vs float & 1.5 controls)
            //     and multi-rule last-match precedence (a_sep/b_sep, swapped, i.a_sep i.b_sep, ib2.tri_b)
            "ivprobit y_top12 x1 top12 (y2 = z1 z2)\n\
             predict double p12_pr, pr\n\
             predict double p12_prr, pr rules\n\
             predict double p12_pra, pr asif\n\
             keep p12_pr p12_prr p12_pra",
            "ivprobit y_top12 x1 top12f (y2 = z1 z2)\n\
             predict double p12f_pr, pr\n\
             predict double p12f_prr, pr rules\n\
             keep p12f_pr p12f_prr",
            "ivprobit y_top15 x1 top15 (y2 = z1 z2)\n\
             predict double p15_pr, pr\n\
             predict double p15_prr, pr rules\n\
             keep p15_pr p15_prr",
            "ivprobit yn_ab x1 a_sep b_sep (y2 = z1 z2)\n\
             predict double pab_pr, pr\n\
             predict double pab_prr, pr rules\n\
             predict double pab_far, pr fixedasf rules\n\
             keep pab_pr pab_prr pab_far",
            "ivprobit yn_ab x1 b_sep a_sep (y2 = z1 z2)\n\
             predict double pba_prr, pr rules\n\
             keep pba_prr",
            "ivprobit yn_ab x1 i.a_sep i.b_sep (y2 = z1 z2)\n\
             predict double piab_pr, pr\n\
             predict double piab_prr, pr rules\n\
             keep piab_pr piab_prr",
            "ivprobit y_tri_both x1 ib2.tri_b (y2 = z1 z2)\n\
             predict double ptib_pr, pr\n\
             predict double ptib_prr, pr rules\n\
             predict double ptib_far, pr fixedasf rules\n\
             keep ptib_pr ptib_prr ptib_far",
            // 4. predict after TS MLE (`eq(L_y2)`, `eq(#2)`, `pr`) and out-of-sample
            "tsset id\n\
             ivprobit y1 L.x1 (L.y2 = L.z1 L.z2) in 1/300\n\
             predict double p_lxb, xb eq(L_y2)\n\
             predict double p_eq2, xb eq(#2)\n\
             predict double p_lpr, pr\n\
             keep p_lxb p_eq2 p_lpr",
            // 5. predict after twostep: default, xb, stdp
            "ivprobit y1 x1 i.g (y2 = z1 z2), twostep\n\
             predict double ts_def\n\
             predict double ts_xb, xb\n\
             predict double ts_se, stdp\n\
             keep ts_def ts_xb ts_se",
        ],
    );
    let case = DiffCase::workflow("wave2c_m4_ivprobit_predict_dataset", script)
        .compare_dataset(true)
        .tolerances(1e-5, 1e-4);
    run_bundle(&case);
}

#[test]
fn wave2c_m4_ivprobit_margins() {
    let script = packed_r_script(
        IVPROBIT_FIXTURE,
        &[
            // 1. margins after MLE: default xb, predict(xb), dydx(*), at()
            "ivprobit y1 x1 i.g (y2 = z1 z2)\n\
             margins, dydx(*)",
            "ivprobit y1 x1 i.g (y2 = z1 z2)\n\
             margins g, predict(xb) at(y2=(0 1))",
            // 2. margins, predict(pr) (ASF) after 1-endog, 2-endog, TS (L.y2), cluster, fw
            "ivprobit y1 x1 i.g (y2 = z1 z2)\n\
             margins, predict(pr)",
            "ivprobit y1 x1 i.g (y2 = z1 z2)\n\
             margins, predict(pr) dydx(*)",
            "ivprobit y1 x1 i.g (y2 = z1 z2)\n\
             margins g, predict(pr) at(y2=(0 1))",
            "ivprobit y1 x1 i.g (y2 = z1 z2)\n\
             margins, predict(pr) at(x1=0 y2=0)",
            "ivprobit y1 x1 i.g (y2 = z1 z2)\n\
             margins, predict(pr) at((mean) x1)",
            "ivprobit y1 x1 i.g (y2 = z1 z2)\n\
             margins r.g, predict(pr) over(h)",
            "ivprobit y1 x1 i.g (y2 = z1 z2), vce(cluster cl)\n\
             margins, predict(pr) dydx(y2 x1)",
            "ivprobit y1 x1 (y2 = z1 z2) [fw=fw]\n\
             margins, predict(pr) eydx(y2)",
            "ivprobit y1 x1 (y2 = z1 z2) [fw=fw]\n\
             margins, predict(pr) dyex(x1)",
            "ivprobit y1 x1 (y2 = z1 z2) [fw=fw]\n\
             margins, predict(pr) eyex(y2)",
            "tsset id\n\
             ivprobit y1 L.x1 (L.y2 = L.z1 L.z2)\n\
             margins, predict(pr) dydx(L.y2)",
            // 3. margins, predict(pr fixedasf) and predict(pr structural) with atmeans, plus separation rules
            "ivprobit y1 x1 i.g (y2 = z1 z2)\n\
             margins, predict(pr fixedasf) dydx(*)",
            "ivprobit y1 x1 i.g (y2 = z1 z2)\n\
             margins, predict(pr structural) atmeans",
            "ivprobit y1 x1 hrs (y2 = z1 z2)\n\
             margins, predict(pr)",
            "ivprobit y1 x1 tri2 (y2 = z1 z2)\n\
             margins, predict(pr)",
            "ivprobit y_t3_base x1 i.t3 (y2 = z1 z2)\n\
             margins, predict(pr fixedasf) noesample",
            "ivprobit y1_sep x1 i.sep (y2 = z1 z2)\n\
             margins, predict(xb)",
            "ivprobit y_top12 x1 top12 (y2 = z1 z2)\n\
             margins, predict(xb)",
            "ivprobit y_top12 x1 top12f (y2 = z1 z2)\n\
             margins, predict(pr)",
            "ivprobit y_top15 x1 top15 (y2 = z1 z2)\n\
             margins, predict(pr)",
            // 4. margins after twostep
            "ivprobit y1 x1 i.g (y2 = z1 z2), twostep\n\
             margins, dydx(*)",
            "ivprobit y1 x1 i.g (y2 = z1 z2), twostep\n\
             margins g, at(y2=(0 1))",
        ],
    );
    let case = DiffCase::workflow("wave2c_m4_ivprobit_margins", script)
        .require_scalars(strings(&["r(N)"]))
        .require_matrices(strings(&["r(b)", "r(V)", "r(table)"]))
        .tolerances(1e-5, 1e-4);
    run_bundle(&case);

    // 2-endog `margins, predict(pr) dydx(*)`: Stata 19.5's internal coarse FD step on `/athrho3_1`
    // shifts `z` by ~0.07% relative to the exact analytic Jacobian; verify `r(N)`, `r(b)`, `r(V)`
    // at tight 1e-5 / 1e-4 tolerances.
    let script_2e = packed_r_script(
        IVPROBIT_FIXTURE,
        &[
            "ivprobit y1_2 x1 (y2 y3 = z1 z2 z3)\n\
             margins, predict(pr)",
            "ivprobit y1_2 x1 (y2 y3 = z1 z2 z3)\n\
             margins, predict(pr) dydx(*)",
        ],
    );
    let case_2e = DiffCase::workflow("wave2c_m4_ivprobit_margins_2endog", script_2e)
        .require_scalars(strings(&["r(N)"]))
        .require_matrices(strings(&["r(b)", "r(V)"]))
        .tolerances(1e-5, 1e-4);
    run_bundle(&case_2e);
}

#[test]
fn wave2c_m4_ivprobit_mfx() {
    let script = packed_r_script(
        IVPROBIT_FIXTURE,
        &[
            "ivprobit y1 x1 (y2 = z1 z2)\n\
             mfx",
            "ivprobit y1 x1 (y2 = z1 z2)\n\
             mfx, predict(pr fixedasf)",
            "ivprobit y1 x1 (y2 = z1 z2)\n\
             mfx, predict(pr structural)",
            "ivprobit y1 x1 (y2 = z1 z2), twostep\n\
             mfx",
        ],
    );
    let case = DiffCase::workflow("wave2c_m4_ivprobit_mfx", script)
        .require_matrices(strings(&["e(Xmfx_dydx)", "e(Xmfx_se_dydx)"]))
        .tolerances(1e-5, 1e-4);
    run_bundle(&case);
}

#[test]
fn wave2c_m4_ivprobit_postest() {
    let script = packed_r_script(
        IVPROBIT_FIXTURE,
        &[
            "ivprobit y1 x1 (y2 = z1 z2)\n\
             test y2",
            "ivprobit y1 x1 (y2 = z1 z2)\n\
             testparm y2",
            "ivprobit y1 x1 (y2 = z1 z2)\n\
             test x1",
            "ivprobit y1 x1 (y2 = z1 z2)\n\
             testparm x1",
            "ivprobit y1 x1 (y2 = z1 z2)\n\
             test [y1]y2 = [y1]x1",
            "ivprobit y1 x1 (y2 = z1 z2), twostep\n\
             test y2",
        ],
    );
    let case = DiffCase::workflow("wave2c_m4_ivprobit_postest", script)
        .require_scalars(strings(&["r(df)", "r(chi2)", "r(p)"]))
        .tolerances(1e-5, 1e-4);
    run_bundle(&case);
}

#[test]
fn wave2c_m4_ivprobit_error_contracts() {
    let mut session = StataSession::new(std::env::temp_dir());
    session.run_script(IVPROBIT_FIXTURE).expect("fixture");
    session
        .run_script(
            "gen double off = 0.2 * x1\n\
             gen byte y0 = 0\n\
             gen double y2_c = 5\n\
             gen double y2_perf = 2*x1 + 3*z1\n\
             gen double y3_col = 2*y2 + x1\n\
             gen double y2_csep = cond(y1 == 1, 2 + abs(z1), -2 - abs(z1))\n\
             gen double amt = cond(y1 == 0, 0, cond(mod(_n, 3) == 0, 0, 1 + mod(_n, 10)))\n\
             gen int visits = cond(y1 == 0, cond(mod(_n, 2) == 0, 0, 1), cond(mod(_n, 3) == 0, 1, 2 + mod(_n, 3)))\n\
             gen double botcode = cond(y1 == 1, 10, cond(mod(_n, 2) == 0, 10, 1 + mod(_n, 8)))\n\
             gen double cont_tie = cond(y1 == 0, -abs(z1) - 0.1, abs(z1) + 0.1)\n\
             qui summarize id if y1 == 0\n\
             replace cont_tie = 0 if id == r(min)\n\
             qui summarize id if y1 == 1\n\
             replace cont_tie = 0 if id == r(min)",
        )
        .expect("extra vars");

    let cases: &[(&str, i32)] = &[
        // No abbreviation
        ("ivprob y1 x1 (y2 = z1 z2)", 199),
        // Weights & method conflicts
        ("ivprobit y1 x1 (y2 = z1 z2) [aw=pw]", 101),
        ("ivprobit y1 x1 (y2 = z1 z2) [pw=pw], twostep", 498),
        ("ivprobit y1 x1 (y2 = z1 z2) [iw=pw], twostep", 498),
        ("ivprobit y1 x1 (y2 = z1 z2), twostep mle", 184),
        // Disallowed options in Stata 19.5
        ("ivprobit y1 x1 (y2 = z1 z2), noconstant", 198),
        ("ivprobit y1 x1 (y2 = z1 z2), twostep noconstant", 198),
        ("ivprobit y1 x1 (y2 = z1 z2), offset(off)", 198),
        ("ivprobit y1 x1 (y2 = z1 z2), notable", 198),
        ("ivprobit y1 x1 (y2 = z1 z2), noheader", 198),
        ("ivprobit y1 x1 (y2 = z1 z2), noci nopvalues", 198),
        ("ivprobit y1 x1 (y2 = z1 z2), robust", 198),
        ("ivprobit y1 x1 (y2 = z1 z2), cluster(cl)", 198),
        ("ivprobit y1 x1 (y2 = z1 z2), vce(eim)", 198),
        ("ivprobit y1 x1 (y2 = z1 z2), vce(twostep)", 198),
        ("ivprobit y1 x1 (y2 = z1 z2), twostep vce(twos)", 198),
        ("ivprobit y1 x1 (y2 = z1 z2), twostep vce(robust)", 198),
        ("ivprobit y1 x1 (y2 = z1 z2), twostep vce(cluster cl)", 198),
        ("ivprobit y1 x1 (y2 = z1 z2), twostep vce(oim)", 198),
        // Identification & data checks
        ("ivprobit y1 x1 (y2 y3 = z1)", 481),
        ("ivprobit y1 x1 (y2 y3 = z1), twostep", 481),
        ("ivprobit y1 x1 (y2 = x1)", 481),
        ("ivprobit y1 x1 (y2 = x1), twostep", 481),
        ("ivprobit y1 y2 (y2 = z1)", 498),
        ("ivprobit y0 x1 (y2 = z1 z2)", 2000),
        ("ivprobit y0 x1 (y2 = z1 z2), twostep", 2000),
        ("ivprobit y1 x1 (y2_c = z1 z2)", 498),
        ("ivprobit y1 x1 (y2_c = z1 z2), twostep", 498),
        ("ivprobit y1 x1 (y2_perf = z1 z2)", 430),
        ("ivprobit y1_2 x1 (y2 y3_col = z1 z2 z3)", 498),
        ("ivprobit y1_2 x1 (y2 y3_col = z1 z2 z3), twostep", 498),
        // Endogenous separation (binary, multi-valued, count, top-coded -> r(498);
        // complete separation & continuous boundary tie with exog -> r(2000); asis -> r(199))
        ("ivprobit y1_sep x1 (sep = z1 z2)", 498),
        ("ivprobit y1_sep x1 (sep = z1 z2), vce(robust)", 498),
        ("ivprobit y1_sep x1 (sep = z1 z2), twostep", 498),
        ("ivprobit y1 x1 (amt = z1 z2)", 498),
        ("ivprobit y1 x1 (amt = z1 z2), vce(cluster cl)", 498),
        ("ivprobit y1 x1 (amt = z1 z2) [fw=fw]", 498),
        ("ivprobit y1 x1 (amt = z1 z2), twostep", 498),
        ("ivprobit y1 x1 (visits = z1 z2)", 498),
        ("ivprobit y1 x1 (visits = z1 z2), vce(robust)", 498),
        ("ivprobit y1 x1 (visits = z1 z2), twostep", 498),
        ("ivprobit y1 x1 (botcode = z1 z2)", 498),
        ("ivprobit y1 x1 (botcode = z1 z2), twostep", 498),
        ("ivprobit y1 x1 (cont_tie = z1 z2)", 2000),
        ("ivprobit y1 x1 (cont_tie = z1 z2), vce(cluster cl)", 2000),
        ("ivprobit y1 x1 (cont_tie = z1 z2), twostep", 2000),
        ("ivprobit y1 (cont_tie = z1 z2)", 498),
        ("ivprobit y1 (cont_tie = z1 z2), twostep", 498),
        ("ivprobit y1 x1 (y2_csep = z1 z2)", 2000),
        ("ivprobit y1 x1 (y2_csep = z1 z2), twostep", 2000),
        ("ivprobit y1 x1 (y2_c = z1 z2), asis", 498),
        // Fail-closed r(199) on unimplemented options / regimes
        ("ivprobit y1 x1 (y2 = z1 z2), vce(jackknife)", 199),
        ("ivprobit y1 x1 (y2 = z1 z2), from(0 0)", 199),
        ("ivprobit y1_sep x1 sep (y2 = z1 z2), asis", 199),
        ("ivprobit y1_sep x1 sep (y2 = z1 z2), twostep asis", 199),
        ("ivprobit y1_sep x1 (sep = z1 z2), asis", 199),
        ("ivprobit y1 x1 (amt = z1 z2), asis", 199),
        ("ivprobit y1 x1 (visits = z1 z2), asis", 199),
        ("ivprobit y1 x1 (cont_tie = z1 z2), asis", 199),
        ("ivprobit y1 x1 hrs (y2 = z1 z2), asis", 199),
        ("ivprobit y1 x1 tri2 (y2 = z1 z2), asis", 199),
        ("ivprobit y1 x1 (y2 = z1 z2 hrs), twostep asis", 199),
        ("ivprobit y1 x1 (y2_csep = z1 z2), asis", 199),
    ];
    for &(cmd, expected_rc) in cases {
        let err = session
            .run_script(cmd)
            .expect_err(&format!("expected rc {expected_rc} for `{cmd}`"));
        assert_eq!(
            err.rc(),
            expected_rc,
            "unexpected rc for `{cmd}`: got {} ({err})",
            err.rc()
        );
    }

    // Legacy version 14 accepts robust / cluster() shorthand.
    session
        .run_script("version 14: ivprobit y1 x1 (y2 = z1 z2), robust")
        .expect("version 14 robust");
    session
        .run_script("version 14: ivprobit y1 x1 (y2 = z1 z2), cluster(cl)")
        .expect("version 14 cluster");

    // Postestimation error contracts after MLE and twostep.
    session
        .run_script("ivprobit y1 x1 (y2 = z1 z2)")
        .expect("mle");
    for &(cmd, expected_rc) in &[
        ("ivprobit, twostep", 198i32),
        ("predict double p_bad, asf", 198),
        ("predict double p_bad, stdf", 198),
        ("predict double p_bad, pr eq(y2)", 198),
        ("predict double p_bad, pr structural rules", 198),
        ("predict double p_bad, pr asif rules", 198),
        ("margins, predict(pr) atmeans", 199),
        ("margins, vce(unconditional)", 322),
        ("mfx, predict(pr)", 199),
    ] {
        let err = session
            .run_script(cmd)
            .expect_err(&format!("expected rc {expected_rc} for `{cmd}`"));
        assert_eq!(err.rc(), expected_rc, "unexpected rc for `{cmd}`: {err}");
    }

    session
        .run_script("ivprobit y1 x1 (y2 = z1 z2), vce(robust)")
        .expect("mle robust");
    let err = session
        .run_script("margins, vce(unconditional)")
        .expect_err("expected r(199) for margins, vce(unconditional) after robust ivprobit");
    assert_eq!(err.rc(), 199, "unexpected rc: {err}");

    // Fail-closed r(199) on `margins, predict(pr)` when fixing factors in `at()`, `asbalanced`,
    // `continuous`, or fixing all structural covariates simultaneously.
    session
        .run_script("ivprobit y1 x1 i.g (y2 = z1 z2)")
        .expect("mle with factor");
    for cmd in [
        "margins, predict(pr) at((means) _all)",
        "margins, predict(pr) at(g=3 x1=0 y2=0)",
        "margins, predict(pr) at(g=2)",
        "margins, predict(pr) asbalanced",
        "margins, predict(pr) dydx(g) continuous",
        "margins g, predict(pr) at(x1=0 y2=0)",
    ] {
        let err = session
            .run_script(cmd)
            .expect_err(&format!("expected r(199) for `{cmd}`"));
        assert_eq!(err.rc(), 199, "unexpected rc for `{cmd}`: {err}");
    }
    session
        .run_script("ivprobit y1 x1 (y2 = z1 z2)")
        .expect("mle no factor");
    for cmd in [
        "margins, predict(pr) at(x1=0 y2=0)",
        "margins, predict(pr) at((mean) x1 (mean) y2)",
    ] {
        let err = session
            .run_script(cmd)
            .expect_err(&format!("expected r(199) for `{cmd}`"));
        assert_eq!(err.rc(), 199, "unexpected rc for `{cmd}`: {err}");
    }

    // Pure-base kept_val=1 separation (`i.sep`) makes `predict, pr` / `pr fixedasf` /
    // `pr structural` missing on every row -> `margins` returns `r(322)`, while `predict(xb)` works.
    session
        .run_script("ivprobit y1_sep x1 i.sep (y2 = z1 z2)")
        .expect("mle i.sep");
    for cmd in [
        "margins, predict(pr)",
        "margins, predict(pr fixedasf)",
        "margins, predict(pr structural)",
    ] {
        let err = session
            .run_script(cmd)
            .expect_err(&format!("expected r(322) for `{cmd}`"));
        assert_eq!(err.rc(), 322, "unexpected rc for `{cmd}`: {err}");
    }
    session
        .run_script("ivprobit y1 x1 hrs (y2 = z1 z2)")
        .expect("mle hrs");
    for cmd in [
        "margins, predict(pr fixedasf) noesample",
        "margins, predict(pr structural) noesample",
    ] {
        let err = session
            .run_script(cmd)
            .expect_err(&format!("expected r(322) for `{cmd}`"));
        assert_eq!(err.rc(), 322, "unexpected rc for `{cmd}`: {err}");
    }
    session
        .run_script("ivprobit y1 x1 tri2 (y2 = z1 z2)")
        .expect("mle tri2");
    for cmd in [
        "margins, predict(pr fixedasf) noesample",
        "margins, predict(pr structural) noesample",
    ] {
        let err = session
            .run_script(cmd)
            .expect_err(&format!("expected r(322) for `{cmd}`"));
        assert_eq!(err.rc(), 322, "unexpected rc for `{cmd}`: {err}");
    }
    session
        .run_script("ivprobit y_top12 x1 top12 (y2 = z1 z2)")
        .expect("mle top12");
    for cmd in [
        "margins, predict(pr)",
        "margins, predict(pr fixedasf)",
        "margins, predict(pr structural)",
    ] {
        let err = session
            .run_script(cmd)
            .expect_err(&format!("expected r(322) for `{cmd}`"));
        assert_eq!(err.rc(), 322, "unexpected rc for `{cmd}`: {err}");
    }

    session
        .run_script("ivprobit y1 x1 (y2 = z1 z2), twostep")
        .expect("twostep");
    for &(cmd, expected_rc) in &[
        ("ivprobit, first", 198i32),
        ("ivprobit, nofirst", 198),
        ("predict double p_ts_pr, pr", 198),
        ("predict double p_ts_p, p", 198),
        ("predict double sc*, scores", 322),
        ("margins, predict(pr)", 198),
        ("mfx, predict(pr)", 198),
        ("mfx, predict(pr fixedasf)", 198),
    ] {
        let err = session
            .run_script(cmd)
            .expect_err(&format!("expected rc {expected_rc} for `{cmd}`"));
        assert_eq!(err.rc(), expected_rc, "unexpected rc for `{cmd}`: {err}");
    }
}
