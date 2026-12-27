//! Differential parity suite:
//! 1. Standalone `margins` after M2 estimators (`mixed`/`xtmixed`, `xtpcse`, `xtlogit`,
//!    `xtprobit`, `xtgee`, `melogit`/`xtmelogit`) plus `estpost margins`.
//! 2. Native Rust `fracreg` (`logit`, `probit`, `probit, het()`, weights, VCE, offsets, `or`,
//!    replay, `by:`, time-series operators, `svy: fracreg`, `predict`, `margins`).
//! 3. Bimodal & large-scale `heckman` ML + `twostep` `rhotrunc` (`|rho_2s_raw| > 1`) parity.
//!
//! All tests are clean-room synthetic workflows verified black-box against StataNow/SE 19.5.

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

fn packed_margins_script(fixture: &str, bodies: &[&str]) -> String {
    let mut script = format!("{fixture}\n");
    for body in bodies {
        script.push_str("estimates clear\npreserve\n");
        script.push_str(body);
        script.push_str("\n* @OBSERVE\nrestore\n");
    }
    script
}

const WAVE2C_M1_FIXTURE: &str = r#"
clear all
set seed 20261218
set obs 200
gen int id = ceil(_n / 10)
bysort id: gen int t = _n
xtset id t
gen byte grp = mod(id, 3) + 1
gen byte subgrp = ceil(_n / 5)
gen int cl = ceil(id / 2)
gen double x1 = rnormal()
gen double x2 = rnormal()
gen double z1 = rnormal() * 0.5
gen double off1 = 0.15 * rnormal()
gen double off2 = 0.10 * rnormal()
gen double expo = 1.0 + mod(_n, 5) * 0.5
gen int fw = 1 + mod(_n, 3)
gen double pw = 0.5 + mod(_n, 5) * 0.3
gen double iw = 0.8 + mod(_n, 4) * 0.25
gen double u = rnormal() * 0.8
bysort id (t): replace u = u[1]
gen double u_sub = rnormal() * 0.4
bysort subgrp (id t): replace u_sub = u_sub[1]
sort id t
gen double e = rnormal() * 0.6
gen double y = 1.5 + 0.8*x1 - 0.5*x2 + 0.4*(grp==2) - 0.3*(grp==3) + u + u_sub + e
gen byte yb = (0.2 + 0.7*x1 - 0.5*x2 + 0.4*(grp==2) + u + rnormal() > 0)
gen byte yb0 = (0.1 + 0.6*x1 - 0.4*x2 + rnormal() > 0)
gen int yc = floor(exp(0.3 + 0.4*x1 - 0.3*x2 + ln(expo) + 0.3*u) * (0.5 + runiform()))
gen double lin_f = -0.2 + 0.8*x1 - 0.5*x2 + 0.3*(grp==2) - 0.4*(grp==3) + off1
gen double y_frac = invlogit(lin_f + 0.4*rnormal())
replace y_frac = 0 if _n <= 8
replace y_frac = 1 if _n >= 193
"#;

#[test]
fn wave2c_m1_fracreg_core() {
    let script = packed_script(
        WAVE2C_M1_FIXTURE,
        &[
            (
                "fracreg logit y_frac x1 x2 i.grp\n\
                 predict double pcm, cm\n\
                 predict double pxb, xb\n\
                 predict double psp, stdp\n\
                 predict double psc, scores",
                "pcm pxb psp psc",
            ),
            (
                "fracreg logit y_frac x1 x2 [pw=pw], vce(cluster cl) offset(off1)\n\
                 predict double pcm, cm\n\
                 predict double pno, cm nooffset\n\
                 predict double pxb, xb",
                "pcm pno pxb",
            ),
            ("fracreg logit y_frac x1 x2 [fw=fw], noconstant", "y_frac"),
            ("fracreg logit y_frac x1 x2 [iw=iw], nolo", "y_frac"),
            (
                "fracreg logit y_frac x1 x2, or\n\
                 fracreg, or",
                "y_frac",
            ),
            (
                "fracreg logit y_frac L.x1 x2, offset(off1)\n\
                 predict double pcm, cm\n\
                 predict double pno, cm nooffset",
                "pcm pno",
            ),
            ("bysort grp (id t): fracreg logit y_frac x1 x2", "y_frac"),
            (
                "fracreg probit y_frac x1 x2 i.grp\n\
                 predict double pcm, cm\n\
                 predict double pxb, xb\n\
                 predict double psp, stdp\n\
                 predict double psc, scores",
                "pcm pxb psp psc",
            ),
            (
                "fracreg probit y_frac x1 x2 i.grp, het(z1 x1)\n\
                 predict double pcm, cm\n\
                 predict double pxb, xb\n\
                 predict double psp, stdp\n\
                 predict double psg, sigma\n\
                 predict double psc1 double psc2, scores",
                "pcm pxb psp psg psc1 psc2",
            ),
            (
                "fracreg probit y_frac x1 x2, het(z1) offset(off1)\n\
                 predict double pxb, xb\n\
                 predict double pno, cm nooffset",
                "pxb pno",
            ),
            (
                "fracreg probit y_frac x1 x2, het(z1, offset(off2)) vce(cluster cl)\n\
                 predict double pcm, cm\n\
                 predict double pxb, xb\n\
                 predict double psg, sigma\n\
                 predict double pno, cm nooffset",
                "pcm pxb psg pno",
            ),
        ],
    );
    let case = DiffCase::workflow("wave2c_m1_fracreg_core", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(ll)",
            "e(ll_0)",
            "e(r2_p)",
            "e(chi2)",
            "e(p)",
            "e(df_m)",
            "e(rank)",
            "e(converged)",
            "e(cmd)",
            "e(estimator)",
            "e(depvar)",
            "e(vce)",
            "e(vcetype)",
            "e(chi2type)",
        ]))
        .optional_scalars(strings(&[
            "e(N_clust)",
            "e(clustvar)",
            "e(offset)",
            "e(wtype)",
            "e(wexp)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)", "e(V_modelbased)"]))
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-6, 1e-5);
    run_bundle(&case);
}

#[test]
fn wave2c_m1_svy_fracreg() {
    let script = packed_margins_script(
        WAVE2C_M1_FIXTURE,
        &[
            "svyset cl [pw=pw]\nsvy: fracreg logit y_frac x1 x2 i.grp",
            "svyset cl [pw=pw]\nsvy: fracreg probit y_frac x1 x2",
        ],
    );
    let case = DiffCase::workflow("wave2c_m1_svy_fracreg", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(N_psu)",
            "e(N_strata)",
            "e(df_m)",
            "e(df_r)",
            "e(F)",
            "e(p)",
            "e(rank)",
            "e(converged)",
            "e(cmd)",
            "e(estimator)",
            "e(prefix)",
            "e(depvar)",
            "e(vce)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)"]))
        .require_sample(true)
        .tolerances(1e-6, 1e-5);
    run_bundle(&case);
}

#[test]
fn wave2c_m1_fracreg_margins() {
    let script = packed_margins_script(
        WAVE2C_M1_FIXTURE,
        &[
            "fracreg logit y_frac x1 x2 i.grp\nmargins",
            "fracreg logit y_frac x1 x2 i.grp\nmargins gr",
            "fracreg logit y_frac x1 x2 i.grp\nmargins, dydx(gr)",
            "fracreg logit y_frac x1 x2 i.grp\nmargins, dydx(*)",
            "fracreg logit y_frac x1 x2 i.grp\nmargins i.grp, at(x1=(-0.5 0.5))",
            "fracreg logit y_frac x1 x2 i.grp\nmargins, dydx(x1) vce(unconditional)",
            "fracreg logit y_frac x1 x2 i.grp\nmargins, predict(xb) dydx(x1)",
            "fracreg logit y_frac x1 x2 [pw=pw], vce(cluster cl) offset(off1)\n\
             margins, dydx(x1 x2)",
            "fracreg logit y_frac x1 x2, offset(off1)\n\
             margins, predict(cm nooffset) dydx(x1)",
            "fracreg logit y_frac x1 x2 [iw=iw]\nmargins, dydx(x1)",
            "fracreg probit y_frac x1 x2 i.grp\nmargins, dydx(*)",
            "fracreg probit y_frac x1 x2 i.grp\nmargins, dydx(x1) vce(unconditional)",
            "svyset cl [pw=pw]\n\
             svy: fracreg logit y_frac x1 x2 i.grp\n\
             margins, dydx(x1 i.grp)",
            "svyset cl [pw=pw]\n\
             svy: fracreg probit y_frac x1 x2\n\
             margins, dydx(x1)",
        ],
    );
    let case = DiffCase::workflow("wave2c_m1_fracreg_margins", script)
        .require_scalars(strings(&["r(N)", "r(predict_label)"]))
        .optional_scalars(strings(&["r(df_r)"]))
        .require_matrices(strings(&["r(b)", "r(V)", "r(table)"]))
        .tolerances(1e-5, 2e-4);
    run_bundle(&case);
}

#[test]
fn wave2c_m1_fracreg_hetprobit_margins() {
    // Separate `fracreg probit, het(...)` margins case: Rustata computes exact analytic
    // second derivatives (verified to 10 digits against central finite differences) whereas
    // Stata's `margins` uses nested numerical finite differences, introducing ~1e-3 relative
    // noise on `r(table)` z-statistics when a covariate enters both `y` and `lnsigma`.
    let script = packed_margins_script(
        WAVE2C_M1_FIXTURE,
        &[
            "fracreg probit y_frac x1 x2 i.grp, het(z1 x1)\nmargins",
            "fracreg probit y_frac x1 x2 i.grp, het(z1 x1)\nmargins, dydx(*)",
            "fracreg probit y_frac x1 x2 i.grp, het(z1 x1)\n\
             margins i.grp, at(x1=0.5 z1=0.2)",
            "fracreg probit y_frac x1 x2 i.grp, het(z1 x1)\n\
             margins, predict(sigma) dydx(z1 x1)",
            "fracreg probit y_frac x1 x2 i.grp, het(z1 x1)\n\
             margins, predict(xb) dydx(x1)",
            "fracreg probit y_frac x1 x2, het(z1, offset(off2)) vce(cluster cl)\n\
             margins, dydx(x1 z1)",
            "fracreg probit y_frac x1 x2, het(z1, offset(off2)) vce(cluster cl)\n\
             margins, predict(sigma) dydx(z1)",
        ],
    );
    let case = DiffCase::workflow("wave2c_m1_fracreg_hetprobit_margins", script)
        .require_scalars(strings(&["r(N)", "r(predict_label)"]))
        .optional_scalars(strings(&["r(df_r)"]))
        .require_matrices(strings(&["r(b)", "r(V)", "r(table)"]))
        .tolerances(1e-4, 2e-3);
    run_bundle(&case);
}

#[test]
fn wave2c_m1_margins_mixed_xtpcse() {
    let script = packed_margins_script(
        WAVE2C_M1_FIXTURE,
        &[
            "mixed y x1 x2 i.grp || id:\nmargins",
            "mixed y x1 x2 i.grp || id:\nmargins i.grp, at(x1=(-0.5 0.5))",
            "mixed y x1 x2 i.grp || id:\nmargins, dydx(*)",
            "mixed y x1 x2 i.grp || id:\nmargins, over(grp) atmeans",
            "xtmixed y x1 x2 i.grp || id: x1, reml\nmargins i.grp, dydx(x1)",
            "mixed y x1 x2 i.grp || id: || subgrp:, vce(robust)\n\
             margins, dydx(x1 x2 i.grp)",
            "mixed y x1 x2 i.grp || id:, residuals(ar 1, t(t))\n\
             margins i.grp, at(x1=0)",
            "mixed y x1 x2, noconstant\nmargins, dydx(x1 x2)",
            "xtpcse y x1 x2 i.grp\nmargins",
            "xtpcse y x1 x2 i.grp\nmargins i.grp, at(x1=(-0.5 0.5))",
            "xtpcse y x1 x2 i.grp\nmargins, dydx(*)",
            "xtpcse y x1 x2 i.grp\nmargins, over(grp)",
            "xtpcse y x1 x2 i.grp, corr(ar1)\nmargins, dydx(x1 i.grp)",
            "xtpcse y x1 x2, corr(psar1) het\nmargins, dydx(x1 x2)",
            "xtpcse y L.x1 x2\nmargins, dydx(x2)",
            "xtpcse y L.x1 x2\nmargins, at(x2=(-1 1))",
            "mixed y x1 x2 i.grp || id:\nmargins grp, at(x1=(-0.5 0.5))\nmarginsplot, xdimension(at(x1)) nodraw",
        ],
    );
    let case = DiffCase::workflow("wave2c_m1_margins_mixed_xtpcse", script)
        .require_scalars(strings(&["r(N)", "r(predict_label)"]))
        .optional_scalars(strings(&["r(df_r)"]))
        .require_matrices(strings(&["r(b)", "r(V)", "r(table)"]))
        .tolerances(1e-5, 2e-4);
    run_bundle(&case);
}

#[test]
fn wave2c_m1_estpost_margins_mixed_xtpcse() {
    let script = packed_margins_script(
        WAVE2C_M1_FIXTURE,
        &[
            "mixed y x1 x2 i.grp || id:\nestpost margins, dydx(*)",
            "xtpcse y x1 x2 i.grp\nestpost margins, dydx(*)",
        ],
    );
    let case = DiffCase::workflow("wave2c_m1_estpost_margins_mixed_xtpcse", script)
        .with_reference_ssc_packages(["estout"])
        .require_scalars(strings(&["e(cmd)"]))
        .require_matrices(strings(&["e(b)", "e(V)"]))
        .tolerances(1e-5, 2e-4);
    run_bundle(&case);
}

#[test]
fn wave2c_m1_margins_xt_re_gee_me() {
    let script = packed_margins_script(
        WAVE2C_M1_FIXTURE,
        &[
            "xtlogit yb x1 x2 i.grp, re\nmargins",
            "xtlogit yb x1 x2 i.grp, re\nmargins, dydx(*)",
            "xtlogit yb x1 x2 i.grp, re\nmargins i.grp, at(x1=(-0.5 0.5))",
            "xtlogit yb x1 x2 i.grp, re\nmargins, predict(pu0) dydx(x1)",
            "xtlogit yb x1 x2 i.grp, re\nmargins, predict(xb) dydx(x1)",
            "xtlogit yb0 x1 x2, re\nmargins, dydx(x1 x2)",
            "xtlogit yb x1 x2 i.grp, pa\nmargins, dydx(*)",
            "xtlogit yb x1 x2, fe\nmargins, dydx(x1 x2)",
            "xtprobit yb x1 x2 i.grp, re\nmargins",
            "xtprobit yb x1 x2 i.grp, re\nmargins, dydx(*)",
            "xtprobit yb x1 x2 i.grp, re\nmargins, predict(pu0) dydx(x1)",
            "xtprobit yb x1 x2 i.grp, re\nmargins, predict(xb) dydx(x1)",
            "xtprobit yb x1 x2 i.grp, pa\nmargins, dydx(*)",
            "xtgee y x1 x2 i.grp, family(gaussian) link(identity) corr(exchangeable)\n\
             margins, dydx(*)",
            "xtgee yb x1 x2 i.grp, family(binomial) link(logit) corr(exchangeable)\n\
             margins",
            "xtgee yb x1 x2 i.grp, family(binomial) link(logit) corr(exchangeable)\n\
             margins, dydx(*)",
            "xtgee yb x1 x2 i.grp, family(binomial) link(logit) corr(exchangeable)\n\
             margins, predict(xb) dydx(x1)",
            "xtgee yc x1 x2 i.grp, family(poisson) link(log) exposure(expo) corr(ar1)\n\
             margins",
            "xtgee yc x1 x2 i.grp, family(poisson) link(log) exposure(expo) corr(ar1)\n\
             margins, predict(rate)",
            "xtgee yc x1 x2 i.grp, family(poisson) link(log) exposure(expo) corr(ar1)\n\
             margins, dydx(x1)",
            "melogit yb x1 x2 i.grp || id:\nmargins",
            "melogit yb x1 x2 i.grp || id:\nmargins, dydx(*)",
            "melogit yb x1 x2 i.grp || id:\nmargins i.grp, at(x1=(-0.5 0.5))",
            "melogit yb x1 x2 i.grp || id:\nmargins, predict(mu fixedonly) dydx(x1)",
            "melogit yb x1 x2 i.grp || id:\nmargins, predict(pr fixedonly) dydx(x1)",
            "melogit yb x1 x2 i.grp || id:\nmargins, predict(xb) dydx(x1)",
            "melogit yb x1 x2 i.grp || id:\nmargins, predict(eta) dydx(x1)",
            "xtmelogit yb x1 x2 || id:\nmargins",
            "xtmelogit yb x1 x2 || id:\nmargins, dydx(x1 x2)",
            "xtmelogit yb x1 x2 || id:\nmargins, predict(fixedonly) dydx(x1)",
        ],
    );
    let case = DiffCase::workflow("wave2c_m1_margins_xt_re_gee_me", script)
        .require_scalars(strings(&["r(N)", "r(predict_label)"]))
        .optional_scalars(strings(&["r(df_r)"]))
        .require_matrices(strings(&["r(b)", "r(V)", "r(table)"]))
        .tolerances(1e-5, 3e-4);
    run_bundle(&case);
}

#[test]
fn wave2c_m1_heckman_bimodal_and_scale() {
    // Clean-room synthetic bimodal no-exclusion Heckman ML & twostep parity covering:
    // - large outcome scale (1e6) requiring exact DesignScale + y_scale standardization
    // - inadmissible two-step correlation (|rho_2s_raw| > 1) exercising Stata's `rhotrunc`
    //   `sigma = |beta_lambda|` contract and opposite-sign ML basin selection.
    let mut script = String::from("clear all\nset seed 12345\n");
    for _ in 1..=6 {
        script.push_str(
            "clear\n\
             set obs 250\n\
             gen double x1 = rnormal()\n\
             gen double x2 = rnormal()\n\
             gen double x3 = rnormal()\n\
             gen double e1 = rnormal()\n\
             gen double e2 = 0.85*e1 + sqrt(1 - 0.85^2)*rnormal()\n\
             gen byte sel = (0.3 + 0.5*x1 - 0.4*x2 + 0.3*x3 + e2 > 0)\n\
             gen double y = 1000000 * (2.0 + 0.7*x1 - 0.3*x2 + 0.2*x3 + e1) if sel\n\
             heckman y x1 x2 x3, select(sel = x1 x2 x3)\n\
             * @OBSERVE\n\
             heckman y x1 x2 x3, select(sel = x1 x2 x3) twostep\n\
             * @OBSERVE\n",
        );
    }
    let case = DiffCase::workflow("wave2c_m1_heckman_bimodal_and_scale", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(N_selected)",
            "e(rho)",
            "e(sigma)",
            "e(lambda)",
            "e(cmd)",
            "e(method)",
        ]))
        .optional_scalars(strings(&["e(ll)", "e(converged)", "e(chi2)", "e(df_m)"]))
        .require_matrices(strings(&["e(b)", "e(V)"]))
        .tolerances(1e-4, 5e-4);
    run_bundle(&case);
}

#[test]
fn wave2c_m1_error_contracts() {
    let script = format!(
        r#"{WAVE2C_M1_FIXTURE}
gen double y_const = 0.5
gen byte grpx = mod(id, 3) + 1
capture fracreg log y_frac x1
scalar rc_abbrev_kw = _rc
capture fracreg logit y_frac x1, nol
scalar rc_nol = _rc
capture fracreg logit y_frac x1, het(z1)
scalar rc_logit_het = _rc
capture fracreg probit y_frac x1, or
scalar rc_probit_or = _rc
capture fracreg logit y_frac x1, vce(oim)
scalar rc_vce_oim = _rc
capture fracreg logit y_frac x1 [aw=pw]
scalar rc_aw = _rc
capture fracreg logit x1 x2
scalar rc_out_of_range = _rc
capture fracreg logit y_const x1
scalar rc_const_y = _rc
qui fracreg logit y_frac x1 x2
capture predict double pbad, sigma
scalar rc_logit_sigma = _rc
qui mixed y x1 x2 || id:
capture margins, predict(fitted)
scalar rc_mixed_fitted = _rc
capture margins, dydx(x1) vce(unconditional)
scalar rc_mixed_uncond = _rc
qui xtpcse y x1 x2
capture margins, dydx(x1) vce(unconditional)
scalar rc_xtpcse_uncond = _rc
qui xtmelogit yb x1 x2 || id:
capture margins, predict(mu)
scalar rc_xtmelogit_mu = _rc
capture mfx
scalar rc_xtmelogit_mfx = _rc
qui melogit yb x1 x2 || id:
capture mfx
scalar rc_melogit_mfx = _rc
qui xtlogit yb x1 x2, fe
capture mfx
scalar rc_xtlogit_fe_mfx = _rc
svyset cl [pw=pw]
capture svy: fracreg logit y_frac x1 x2, irr
scalar rc_svy_fracreg_irr = _rc
qui regress y i.grpx x1 x2
capture margins grp
scalar rc_ml_exact_nonfitted = _rc
capture margins r.grp
scalar rc_ml_contrast_nonfitted = _rc
capture margins gr
scalar rc_ml_ambig = _rc
capture margins, at(x=1)
scalar rc_at_ambig = _rc
capture margins, dydx(x)
scalar rc_dydx_ambig = _rc
* @OBSERVE
"#
    );
    let case = DiffCase::workflow("wave2c_m1_error_contracts", script)
        .require_scalars(strings(&[
            "scalar(rc_abbrev_kw)",
            "scalar(rc_nol)",
            "scalar(rc_logit_het)",
            "scalar(rc_probit_or)",
            "scalar(rc_vce_oim)",
            "scalar(rc_aw)",
            "scalar(rc_out_of_range)",
            "scalar(rc_const_y)",
            "scalar(rc_logit_sigma)",
            "scalar(rc_mixed_fitted)",
            "scalar(rc_mixed_uncond)",
            "scalar(rc_xtpcse_uncond)",
            "scalar(rc_xtmelogit_mu)",
            "scalar(rc_xtmelogit_mfx)",
            "scalar(rc_melogit_mfx)",
            "scalar(rc_xtlogit_fe_mfx)",
            "scalar(rc_svy_fracreg_irr)",
            "scalar(rc_ml_exact_nonfitted)",
            "scalar(rc_ml_contrast_nonfitted)",
            "scalar(rc_ml_ambig)",
            "scalar(rc_at_ambig)",
            "scalar(rc_dydx_ambig)",
        ]))
        .tolerances(1e-9, 1e-9);
    run_bundle(&case);
}

#[test]
fn wave2c_m1_fracreg_edge_parity() {
    let fixture = format!(
        r#"{WAVE2C_M1_FIXTURE}
gen byte g1 = (grp == 1)
gen byte g2 = (grp == 2)
gen byte g3 = (grp == 3)
gen double xc = 2 * x1 + 1
gen byte cl4 = mod(id - 1, 4) + 1
gen byte cl2 = mod(id - 1, 2) + 1
gen double y_sep = y_frac
replace y_sep = 0 if grp == 3
"#
    );
    let script = packed_script(
        &fixture,
        &[
            // Implicit constant collinearity in `het()` (exhaustive dummies & affine collinear).
            ("fracreg probit y_frac x1 x2, het(g1 g2 g3)", "y_frac"),
            ("fracreg probit y_frac x1 x2, het(z1 x1 xc)", "y_frac"),
            // Few clusters (N_clust=4 and rank-deficient N_clust=2 pivoted Wald).
            ("fracreg logit y_frac x1 x2 z1, vce(cluster cl4)", "y_frac"),
            ("fracreg logit y_frac x1 x2 z1, vce(cluster cl2)", "y_frac"),
            // Constant-only models (missing df_m / chi2 / p / empty chi2type).
            ("fracreg logit y_frac", "y_frac"),
            ("fracreg probit y_frac", "y_frac"),
            // Empty `het()` falls back to homoskedastic probit.
            ("fracreg probit y_frac x1 x2, het()", "y_frac"),
            // Single-variable `predict, scores` after `het()`.
            (
                "fracreg probit y_frac x1 x2, het(z1)\n\
                 predict double ps1, scores",
                "ps1",
            ),
            // Abbreviated ML & display options accepted by Stata 19.5 `fracreg`.
            (
                "fracreg logit y_frac x1 x2 i.grp, diff showtol nonrtol allbase noempty fvlabel nocnsr",
                "y_frac",
            ),
        ],
    );
    let case = DiffCase::workflow("wave2c_m1_fracreg_edge_parity", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(rank)",
            "e(converged)",
            "e(cmd)",
            "e(estimator)",
        ]))
        .optional_scalars(strings(&[
            "e(ll)",
            "e(ll_0)",
            "e(chi2)",
            "e(F)",
            "e(p)",
            "e(df_m)",
            "e(df_r)",
            "e(chi2type)",
            "e(N_clust)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)"]))
        .compare_dataset(true)
        .tolerances(1e-4, 5e-4);
    run_bundle(&case);

    // All-zero / all-one outcome group (`y_sep == 0` / `y_sep1 == 1` for `grp == 3`): verify PSD
    // sandwich (`pos_v == 1`), exact rank/df_m/convergence, separated-column SE parity, and exact
    // non-separated coefficients for `fracreg logit`, `svy: fracreg logit`, and `svy: fracreg probit`
    // (both unstratified and stratified).
    let sep_fixture = format!(
        r#"{fixture}
gen byte st2 = 1 + (id > 10)
gen double y_sep1 = y_frac
replace y_sep1 = 1 if grp == 3
"#
    );
    let sep_script = packed_margins_script(
        &sep_fixture,
        &[
            "fracreg logit y_sep x1 x2 i.grp\n\
             scalar b_x1 = _b[x1]\n\
             scalar b_x2 = _b[x2]\n\
             scalar b_g2 = _b[2.grp]\n\
             scalar b_c = _b[_cons]\n\
             scalar has_f = !missing(e(chi2))\n\
             scalar pos_v = (el(e(V),1,1) > 0 & el(e(V),2,2) > 0 & el(e(V),4,4) > 0 & el(e(V),5,5) > 0 & el(e(V),6,6) > 0)",
            "svyset cl [pw=pw]\n\
             svy: fracreg logit y_sep x1 x2 i.grp\n\
             scalar b_x1 = _b[x1]\n\
             scalar b_x2 = _b[x2]\n\
             scalar b_g2 = _b[2.grp]\n\
             scalar b_c = _b[_cons]\n\
             scalar has_f = !missing(e(F)) & e(F) > 0\n\
             scalar pos_v = (el(e(V),1,1) > 0 & el(e(V),2,2) > 0 & el(e(V),4,4) > 0 & el(e(V),5,5) > 0 & el(e(V),6,6) > 0)",
            "svyset cl [pw=pw], strata(st2)\n\
             svy: fracreg logit y_sep x1 x2 i.grp\n\
             scalar b_x1 = _b[x1]\n\
             scalar b_x2 = _b[x2]\n\
             scalar b_g2 = _b[2.grp]\n\
             scalar b_c = _b[_cons]\n\
             scalar has_f = !missing(e(F)) & e(F) > 0\n\
             scalar pos_v = (el(e(V),1,1) > 0 & el(e(V),2,2) > 0 & el(e(V),4,4) > 0 & el(e(V),5,5) > 0 & el(e(V),6,6) > 0)",
            "svyset cl [pw=pw]\n\
             svy: fracreg probit y_sep x1 x2 i.grp\n\
             scalar b_x1 = _b[x1]\n\
             scalar b_x2 = _b[x2]\n\
             scalar b_g2 = _b[2.grp]\n\
             scalar b_c = _b[_cons]\n\
             scalar has_f = !missing(e(F)) & e(F) > 0\n\
             scalar pos_v = (el(e(V),1,1) > 0 & el(e(V),2,2) > 0 & el(e(V),4,4) > 0 & el(e(V),5,5) > 0 & el(e(V),6,6) > 0)",
            "svyset cl [pw=pw], strata(st2)\n\
             svy: fracreg probit y_sep x1 x2 i.grp\n\
             scalar b_x1 = _b[x1]\n\
             scalar b_x2 = _b[x2]\n\
             scalar b_g2 = _b[2.grp]\n\
             scalar b_c = _b[_cons]\n\
             scalar has_f = !missing(e(F)) & e(F) > 0\n\
             scalar pos_v = (el(e(V),1,1) > 0 & el(e(V),2,2) > 0 & el(e(V),4,4) > 0 & el(e(V),5,5) > 0 & el(e(V),6,6) > 0)",
            "svyset cl [pw=pw]\n\
             svy: fracreg probit y_sep1 x1 x2 i.grp\n\
             scalar b_x1 = _b[x1]\n\
             scalar b_x2 = _b[x2]\n\
             scalar b_g2 = _b[2.grp]\n\
             scalar b_c = _b[_cons]\n\
             scalar has_f = !missing(e(F)) & e(F) > 0\n\
             scalar pos_v = (el(e(V),1,1) > 0 & el(e(V),2,2) > 0 & el(e(V),4,4) > 0 & el(e(V),5,5) > 0 & el(e(V),6,6) > 0)",
        ],
    );
    let sep_case = DiffCase::workflow("wave2c_m1_fracreg_allzero_sep", sep_script)
        .require_scalars(strings(&[
            "e(N)",
            "e(rank)",
            "e(df_m)",
            "e(converged)",
            "scalar(b_x1)",
            "scalar(b_x2)",
            "scalar(b_g2)",
            "scalar(b_c)",
            "scalar(pos_v)",
            "scalar(has_f)",
        ]))
        .tolerances(5e-4, 1e-3);
    run_bundle(&sep_case);
}

#[test]
fn wave2c_m1_fracreg_het_factor_and_ts_margins() {
    let ts_fixture = format!(
        r#"{WAVE2C_M1_FIXTURE}
gen double xp = 2.5 + sin(_n * 0.7)
gen byte treat = (sin(_n * 1.9 + id) > 0)
gen double y_lag = 1.0 + 0.8*xp + 0.5*L.xp + 1.2*treat + 0.9*L.treat + 0.4*L2.treat + 0.3*(grp==2) + 0.2*cos(_n * 1.1)
"#
    );
    let script = packed_margins_script(
        &ts_fixture,
        &[
            // Factor variables inside `het()` must pass estimability check.
            "fracreg probit y_frac x1 x2, het(i.grp)\nmargins",
            "fracreg probit y_frac x1 x2, het(i.grp)\nmargins i.grp",
            "fracreg probit y_frac x1 x2, het(i.grp)\nmargins, dydx(*)",
            // `dydx(*)` preserves model order when TS-operated and bare covariates coexist.
            "regress y L.x1 x2 x1\nmargins, dydx(*)",
            "regress y L.x1 x2 x1\nmargins, dydx(L.x1)",
            "regress y L.x1 x2 x1\nmargins, atmeans",
            "regress y L.x1 x2 x1\nmargins, at(x1=1 L.x1=0)",
            // Decoupled continuous + lag forms (`atmeans` / explicit lag pin) with real lag effect.
            "regress y_lag xp L.xp x2\nmargins, at(xp=3) atmeans",
            "regress y_lag xp L.xp x2\nmargins, dydx(xp) atmeans",
            "regress y_lag xp L.xp x2\nmargins, dydx(xp) at(L.xp=2)",
            "regress y_lag xp L.xp x2\nmargins, at(xp=3 l.xp=2)",
            // Decoupled factor + lag forms (`atmeans` / all siblings pinned / `at(d=...)` / `over()`).
            "regress y_lag i.treat L.treat L2.treat xp\nmargins treat, atmeans",
            "regress y_lag i.treat L.treat L2.treat xp\nmargins treat, at(L.treat=0 L2.treat=0)",
            "regress y_lag i.treat L.treat L2.treat xp\nmargins, dydx(*) atmeans",
            "regress y_lag i.treat L.treat L2.treat xp\nmargins, dydx(*) at(L.treat=0 L2.treat=0)",
            "regress y_lag i.treat L.treat L2.treat xp\nmargins, at(treat=(0 1))",
            "regress y_lag i.treat L.treat L2.treat xp\nmargins, over(treat)",
            "regress y_lag i.treat L.treat L2.treat xp\nmargins, dydx(L.treat)",
            // Lowercase and explicit-order TS spellings (`l.x`, `L1.x`, `d.x`, `D1.x`, `l2.x`).
            "regress y_lag L.xp L2.xp D.x2 x2\nmargins, at(l.xp=2)",
            "regress y_lag L.xp L2.xp D.x2 x2\nmargins, at(L1.xp=2 d.x2=0)",
            "regress y_lag L.xp L2.xp D.x2 x2\nmargins, at(l2.xp=2 D1.x2=0)",
            "regress y_lag L.xp L2.xp D.x2 x2\nmargins, dydx(l.xp)",
            "regress y_lag L.xp L2.xp D.x2 x2\nmargins, dydx(L1.xp d.x2)",
            "regress y_lag L.xp L2.xp D.x2 x2\nmargins, eyex(l.xp)",
            "regress y_lag L.xp L2.xp D.x2 x2\nmargins, dyex(L1.xp)",
            // `predict(nooffset)` without stat after `xtlogit`/`xtprobit, re` -> linear xb.
            "xtlogit yb x1 x2, re offset(off1)\nmargins, predict(nooffset)",
            "xtprobit yb x1 x2, re offset(off1)\nmargins, predict(nooffset)",
            // `melogit` `predict(mu marginal)` and no-RE `melogit` labels (`mu`/`fixedonly`/`xb`/`eta`).
            "melogit yb x1 x2 || id:\nmargins, predict(mu marginal)",
            "melogit yb x1 x2\nmargins",
            "melogit yb x1 x2\nmargins, predict(mu fixedonly)",
            "melogit yb x1 x2\nmargins, predict(xb)",
            "melogit yb x1 x2\nmargins, predict(eta)",
            // `xtgee` label parity with and without offset/exposure (including gaussian/identity).
            "xtgee yc x1 x2, family(poisson) link(log) corr(exchangeable)\nmargins",
            "xtgee yb x1 x2, family(binomial) link(logit) offset(off1) corr(exchangeable)\nmargins",
            "xtgee y x1 x2, family(gaussian) link(identity) offset(off1) corr(exchangeable)\nmargins",
            "xtgee y x1 x2, family(gaussian) link(identity) offset(off1) corr(exchangeable)\nmargins, predict(rate)",
            "xtgee y x1 x2, family(gaussian) link(identity) offset(off1) corr(exchangeable)\nmargins, predict(xb)",
        ],
    );
    let case = DiffCase::workflow("wave2c_m1_fracreg_het_factor_and_ts_margins", script)
        .require_scalars(strings(&["r(N)", "r(predict_label)"]))
        .optional_scalars(strings(&["r(df_r)"]))
        .require_matrices(strings(&["r(b)", "r(V)", "r(table)"]))
        .tolerances(1e-4, 2e-3);
    run_bundle(&case);
}

#[test]
fn wave2c_m1_re_high_sigma_and_mfx() {
    let high_sigma_fixture = r#"
clear all
set seed 20261219
set obs 400
gen int id = ceil(_n / 10)
bysort id: gen int t = _n
xtset id t
gen double x1 = rnormal()
gen double x2 = rnormal()
gen double u_hi = rnormal() * 2.2
bysort id (t): replace u_hi = u_hi[1]
sort id t
gen byte yb_hi = (runiform() < invlogit(0.1 + 0.8*x1 - 0.6*x2 + u_hi))
gen double u_vh = rnormal() * 5.0
bysort id (t): replace u_vh = u_vh[1]
sort id t
gen byte yb_vh = (runiform() < invlogit(0.1 + 0.7*x1 - 0.5*x2 + u_vh))
"#;
    let script = packed_margins_script(
        high_sigma_fixture,
        &[
            // Large sigma_u (~3.4): default intpoints(7) vs custom intpoints(12) on `melogit`.
            "melogit yb_hi x1 x2 || id:\nmargins",
            "melogit yb_hi x1 x2 || id:\nmargins, dydx(*)",
            "melogit yb_hi x1 x2 || id:, intpoints(12)\nmargins, dydx(*)",
            // Very large sigma_u (~7+) with intpoints(25): exact discrete GH derivative, no SE blowup.
            "melogit yb_vh x1 x2 || id:, intpoints(25)\nmargins",
            "melogit yb_vh x1 x2 || id:, intpoints(25)\nmargins, dydx(x1)",
            // `xtlogit, re` and `xtprobit, re` at large sigma with intpoints(30).
            "xtlogit yb_hi x1 x2, re intpoints(30)\nmargins",
            "xtlogit yb_hi x1 x2, re intpoints(30)\nmargins, dydx(*)",
            "xtprobit yb_hi x1 x2, re\nmargins",
            "xtprobit yb_hi x1 x2, re\nmargins, dydx(*)",
        ],
    );
    let case = DiffCase::workflow("wave2c_m1_re_high_sigma_margins", script)
        .require_scalars(strings(&["r(N)", "r(predict_label)"]))
        .require_matrices(strings(&["r(b)", "r(V)", "r(table)"]))
        .tolerances(1e-4, 5e-4);
    run_bundle(&case);

    // `mfx` parity after `xtlogit, re` / `xtprobit, re` (default `xb` + explicit `pu0`),
    // `xtlogit, pa`, `xtgee`, `mixed`, `xtpcse`, and `fracreg`.
    let mfx_script = packed_margins_script(
        WAVE2C_M1_FIXTURE,
        &[
            "xtlogit yb x1 x2, re\nmfx",
            "xtlogit yb x1 x2, re\nmfx, predict(pu0)",
            "xtprobit yb x1 x2, re\nmfx",
            "xtprobit yb x1 x2, re\nmfx, predict(pu0)",
            "xtlogit yb x1 x2, pa\nmfx",
            "xtgee yb x1 x2, family(binomial) link(logit) corr(exchangeable)\nmfx",
            "mixed y x1 x2 || id:\nmfx",
            "xtpcse y x1 x2\nmfx",
            "fracreg logit y_frac x1 x2\nmfx",
            "fracreg probit y_frac x1 x2\nmfx",
            "melogit yb x1 x2\nmfx",
        ],
    );
    let mfx_case = DiffCase::workflow("wave2c_m1_mfx_parity", mfx_script)
        .require_scalars(strings(&["e(Xmfx_y)", "e(Xmfx_method)"]))
        .require_matrices(strings(&["e(Xmfx_dydx)", "e(Xmfx_se_dydx)", "e(Xmfx_X)"]))
        .tolerances(1e-4, 5e-4);
    run_bundle(&mfx_case);
}

#[test]
fn wave2c_m1_heckman_converged_basin_no_flip() {
    // Regression test for P1-1: all 4 seeds have `|rho_2s_raw| > 1` (`2s_rho = -1`) and
    // skewed outcomes where an opposite-sign basin exists; verify Heckman ML stays in Stata's
    // converged two-step basin (`rho in [-0.39, -0.11]`) and never flips on converged fits.
    let mut script = String::from("clear all\n");
    for seed in [9001, 9012, 9022, 9027] {
        script.push_str(&format!(
            "clear\n\
             set seed {seed}\n\
             set obs 200\n\
             gen double x1 = rnormal()\n\
             gen double x2 = rnormal()\n\
             gen double u1 = (rnormal()^2 + rnormal()^2 + rnormal()^2 - 3) / sqrt(6)\n\
             gen double u2 = -0.5*u1 + sqrt(1 - 0.25)*rnormal()\n\
             gen byte sel = (0.2 + 0.6*x1 - 0.5*x2 + u2 > 0)\n\
             gen double y = 1000 * (1.0 + 0.5*x1 - 0.3*x2 + u1) if sel\n\
             heckman y x1 x2, select(sel = x1 x2)\n\
             * @OBSERVE\n"
        ));
    }
    let case = DiffCase::workflow("wave2c_m1_heckman_converged_basin_no_flip", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(N_selected)",
            "e(ll)",
            "e(rho)",
            "e(sigma)",
            "e(converged)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)"]))
        .tolerances(1e-3, 2e-3);
    run_bundle(&case);
}

#[test]
fn wave2c_m1_fail_closed_guards() {
    // Offline clean-room check that unsupported edge cases fail closed (`rc == 199`) rather
    // than silently producing wrong estimates, plus scale-invariance of `svy: fracreg` under tiny
    // (`1e-9`) weights.
    let mut sess = rustata_kernel::StataSession::new(std::env::temp_dir());
    sess.run_script(WAVE2C_M1_FIXTURE).expect("fixture setup");
    // `[iweight]` with `margins, vce(unconditional)` fails closed.
    sess.run_script("qui fracreg logit y_frac x1 x2 [iw=iw]")
        .expect("iw fracreg");
    let err = sess
        .run_script("margins, dydx(x1) vce(unconditional)")
        .expect_err("iw unconditional margins must fail closed");
    assert_eq!(err.rc(), 199);

    // `fracreg` `constraints()` / `nocoef` and `svy: fracreg` with TS ops fail closed.
    sess.run_script("constraint 1 x1 = 0.5")
        .expect("constraint define");
    let err = sess
        .run_script("fracreg logit y_frac x1 x2, constraints(1)")
        .expect_err("fracreg constraints() must fail closed");
    assert_eq!(err.rc(), 199);
    let err = sess
        .run_script("fracreg logit y_frac x1 x2, nocoef")
        .expect_err("fracreg nocoef must fail closed");
    assert_eq!(err.rc(), 199);
    sess.run_script("svyset cl [pw=pw]").expect("svyset");
    let err = sess
        .run_script("svy: fracreg logit y_frac L.x1 x2")
        .expect_err("svy: fracreg TS ops must fail closed");
    assert_eq!(err.rc(), 199);

    // `svy: fracreg` weight-scale invariance: `1e-9` weights must match unit-scale weights to 1e-9.
    sess.run_script(
        "gen double pw_tiny = pw * 1e-9\n\
         svyset cl [pw=pw]\n\
         qui svy: fracreg logit y_frac x1 x2 i.grp\n\
         scalar b1_norm = _b[x1]\n\
         scalar se1_norm = _se[x1]\n\
         svyset cl [pw=pw_tiny]\n\
         qui svy: fracreg logit y_frac x1 x2 i.grp\n\
         scalar diff_b = abs(_b[x1] - b1_norm)\n\
         scalar diff_se = abs(_se[x1] - se1_norm)",
    )
    .expect("svy: fracreg tiny-weight invariance");
    let diff_b = match sess.scalars().get("diff_b") {
        Some(rustata_kernel::session::StataScalar::Float(v)) => *v,
        other => panic!("expected finite diff_b, got {other:?}"),
    };
    let diff_se = match sess.scalars().get("diff_se") {
        Some(rustata_kernel::session::StataScalar::Float(v)) => *v,
        other => panic!("expected finite diff_se, got {other:?}"),
    };
    assert!(diff_b < 1e-9, "tiny-weight b1 drift: {diff_b}");
    assert!(diff_se < 1e-9, "tiny-weight se1 drift: {diff_se}");
}
