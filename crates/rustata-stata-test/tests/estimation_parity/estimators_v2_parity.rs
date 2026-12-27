//! Parity: core econometric estimators v2 (`ologit` / `oprobit` / `mlogit`,
//! `poisson` / `glm`, `ivregress`, `newey`, `stset` / `stcox`, `_qreg`, `estat`) and their
//! per-estimator `predict` contracts, black-box differential against StataNow/SE 19.5.
//!
//! Deliberate deviations (options Stata supports that Rustata rejects with a named `_rc = 199`)
//! cannot be differential cases; they are pinned against the Rustata kernel alone in
//! `unsupported_options_return_rc_199`.

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, run_workflow_from_env};

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

fn run_bundle(case: &DiffCase) {
    run_workflow_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

fn strings(keys: &[&str]) -> Vec<String> {
    keys.iter().map(|k| (*k).to_string()).collect()
}

/// Pack multiple independent commands sharing one `fixture` into a single multi-checkpoint
/// workflow (`preserve` / `restore` + `estimates clear` around each subcase) so every subcase
/// stays verified as its own `* @OBSERVE` checkpoint with one sandbox spawn and one golden.
fn packed_script(fixture: &str, bodies: &[&str]) -> String {
    let mut script = format!("{fixture}\n");
    for body in bodies {
        script.push_str("estimates clear\npreserve\n");
        script.push_str(body);
        script.push_str("\n* @OBSERVE\nrestore\n");
    }
    script
}

/// A packed multi-checkpoint estimation bundle: `fixture`, then each `cmd` as its own checkpoint.
fn est_bundle(
    id: &str,
    fixture: &str,
    cmds: &[&str],
    required: &[&str],
    optional: &[&str],
    matrices: &[&str],
) -> DiffCase {
    DiffCase::workflow(format!("estimators_v2_{id}"), packed_script(fixture, cmds))
        .require_scalars(strings(required))
        .optional_scalars(strings(optional))
        .require_matrices(strings(matrices))
        .tolerances(1e-7, 1e-6)
}

/// A return-code case: `cmds` (each `capture`d by the caller) with `scalar rcN = _rc` probes.
fn rc_case(id: &str, fixture: &str, cmds: &[&str]) -> DiffCase {
    let mut script = format!("{fixture}\n");
    let mut keys = Vec::new();
    for (i, cmd) in cmds.iter().enumerate() {
        script.push_str(&format!("capture {cmd}\nscalar rc{i} = _rc\n"));
        keys.push(format!("scalar(rc{i})"));
    }
    script.push_str("* @OBSERVE\n");
    DiffCase::new(format!("estimators_v2_{id}"), script).require_scalars(keys)
}

// ---------------------------------------------------------------------------------------------
// Fixtures
// ---------------------------------------------------------------------------------------------

const ORDERED: &str = r#"
clear all
set obs 120
gen int id = _n
gen double x1 = mod(7 * _n, 11) * 0.2 - 1.0
gen double x2 = mod(5 * _n, 9) * 0.25 - 1.0
gen byte g = mod(_n, 3) + 1
gen double u = mod(17 * _n, 23) / 23
gen byte y = 1 + (0.8*x1 - 0.5*x2 + u > 0.2) + (0.8*x1 - 0.5*x2 + u > 0.9) + (0.8*x1 - 0.5*x2 + u > 1.4)
replace y = 5 if y == 4
gen int fw = mod(_n, 3) + 1
gen double pw = 1 + 0.25 * mod(_n, 4)
"#;

const MULTI: &str = r#"
clear all
set obs 150
gen int id = _n
gen double x1 = mod(7 * _n, 11) * 0.2 - 1.0
gen double x2 = mod(5 * _n, 9) * 0.25 - 1.0
gen byte g = mod(_n, 3) + 1
gen double u1 = mod(17 * _n, 23) / 11 - 1
gen double u2 = mod(13 * _n, 29) / 14 - 1
gen byte y = 1 + (0.6*x1 + u1 > 0.1) + (0.5*x2 + u2 > 0.3)
replace y = 4 if y == 3 & mod(_n, 4) == 0
gen int fw = mod(_n, 3) + 1
gen double pw = 1 + 0.25 * mod(_n, 4)
gen byte cl = mod(_n, 12) + 1
"#;

const COUNT: &str = r#"
clear all
set obs 100
gen int id = _n
gen double x1 = mod(7 * _n, 11) * 0.2 - 1.0
gen double x2 = mod(5 * _n, 9) * 0.25 - 1.0
gen byte g = mod(_n, 3) + 1
gen double ex = 1 + mod(_n, 4) * 0.5
gen int cnt = floor(exp(0.4 + 0.5*x1 - 0.3*x2) * (0.5 + mod(13*_n, 7)/6))
gen double ypos = exp(0.3 + 0.4*x1 - 0.2*x2) * (0.6 + mod(11*_n, 9)/10)
gen double yb = (mod(3*_n, 7) + x1 > 3)
gen int fw = mod(_n, 3) + 1
gen double pw = 1 + 0.25 * mod(_n, 4)
"#;

const IV: &str = r#"
clear all
set obs 80
gen int id = _n
gen double z1 = mod(7 * _n, 11) * 0.2 - 1.0
gen double z2 = mod(5 * _n, 9) * 0.25 - 1.0
gen double z3 = mod(3 * _n, 13) * 0.15 - 0.9
gen double x1 = mod(11 * _n, 17) * 0.1 - 0.8
gen double e = mod(19 * _n, 23) / 10 - 1.1
gen double en = 0.5*z1 + 0.4*z2 - 0.3*z3 + 0.2*x1 + 0.5*e + mod(_n,5)/10
gen double y = 1 + 0.8*en - 0.5*x1 + e
gen byte cl = mod(_n, 8) + 1
gen double pw = 1 + 0.25 * mod(_n, 4)
gen double en2 = 0.3*z1 - 0.5*z3 + 0.25*e + mod(_n,3)/10
gen int fw = mod(_n, 3) + 1
gen int t = _n
tsset t
"#;

const SURV: &str = r#"
clear all
set obs 40
gen int id = _n
gen double x1 = mod(7 * _n, 11) * 0.2 - 1.0
gen double x2 = mod(5 * _n, 9) * 0.25 - 1.0
gen byte grp = mod(_n, 2)
gen double time = ceil(10 * exp(-0.5*x1 + 0.3*x2) * (0.3 + mod(13*_n, 11)/10))
gen byte died = mod(_n, 4) != 0
gen int st2 = mod(_n,3)
gen double ent = cond(mod(_n,5)==0, 2, 0)
gen double ftime = time + 0.5
gen id2 = ceil(_n/2)
gen d2 = mod(_n,2)==0 & died
"#;

const QREG: &str = r#"
clear all
set obs 60
gen int id = _n
gen double x1 = mod(7 * _n, 11) * 0.2 - 1.0
gen double x2 = mod(5 * _n, 9) * 0.25 - 1.0
gen double y = 1 + 0.5*x1 - 0.3*x2 + mod(17*_n, 13)/5
"#;

// ---------------------------------------------------------------------------------------------
// ologit / oprobit / mlogit
// ---------------------------------------------------------------------------------------------

const DISCRETE_REQUIRED: &[&str] = &[
    "e(N)",
    "e(ll)",
    "e(ll_0)",
    "e(r2_p)",
    "e(df_m)",
    "e(chi2)",
    "e(p)",
    "e(rank)",
    "e(converged)",
    "e(cmd)",
    "e(depvar)",
    "e(vce)",
    "e(chi2type)",
    "e(predict)",
    "e(title)",
];

const DISCRETE_OPTIONAL: &[&str] = &[
    "e(k)",
    "e(k_eq)",
    "e(k_eq_model)",
    "e(k_aux)",
    "e(k_cat)",
    "e(k_dv)",
    "e(k_out)",
    "e(baseout)",
    "e(ibaseout)",
    "e(N_cd)",
    "e(N_clust)",
    "e(k_autoCns)",
    "e(k_eform)",
    "e(rc)",
    "e(vcetype)",
    "e(crittype)",
    "e(clustvar)",
    "e(wtype)",
    "e(wexp)",
    "e(properties)",
    "e(estat_cmd)",
    "e(marginsprop)",
    "e(eqnames)",
    "e(offset)",
    "e(cmdline)",
];

#[test]
fn ordered_and_multinomial_models() {
    let ordered_cmds: &[&str] = &[
        "ologit y x1 x2",
        "ologit y x1 x2 i.g [fw=fw]",
        "ologit y x1 x2, vce(robust)",
        "oprobit y x1 x2",
        "oprobit y x1 x2 [pw=pw]",
    ];
    run_bundle(
        &est_bundle(
            "ordered_models",
            ORDERED,
            ordered_cmds,
            DISCRETE_REQUIRED,
            DISCRETE_OPTIONAL,
            &["e(b)", "e(V)"],
        )
        .require_sample(true),
    );
    let multi_cmds: &[&str] = &[
        "mlogit y x1 x2 i.g",
        "mlogit y x1 x2 [pw=pw], baseoutcome(1) vce(cluster cl)",
    ];
    run_bundle(
        &est_bundle(
            "multinomial_models",
            MULTI,
            multi_cmds,
            DISCRETE_REQUIRED,
            DISCRETE_OPTIONAL,
            &["e(b)", "e(V)"],
        )
        .require_sample(true),
    );
}

#[test]
fn ordered_and_multinomial_predict() {
    let oprobit = format!(
        "{ORDERED}\noprobit y x1 x2\npredict pa\npredict pb, outcome(2)\npredict pc, outcome(#3)\n\
         predict pd1 pd2 pd3 pd4\npredict double pe*, pr\npredict pxb, xb\npredict pst, stdp\n\
         * @OBSERVE\n"
    );
    run(&DiffCase::new("estimators_v2_oprobit_predict", oprobit)
        .require_matrices(["e(b)"])
        .compare_dataset(true)
        .tolerances(1e-7, 1e-6));
    let ologit = format!(
        "{ORDERED}\nologit y x1 x2 i.g\npredict double p1-p4\npredict double xb, xb\n\
         predict double se, stdp\npredict double p3g if g == 2, outcome(3)\n* @OBSERVE\n"
    );
    run(&DiffCase::new("estimators_v2_ologit_predict", ologit)
        .require_matrices(["e(b)"])
        .compare_dataset(true)
        .tolerances(1e-7, 1e-6));
    let mlogit = format!(
        "{MULTI}\nmlogit y x1 x2\npredict pa\npredict pb, outcome(2)\npredict pc, outcome(#3)\n\
         predict pd1 pd2 pd3 pd4\npredict double pe*, pr\npredict pxb, xb\n\
         predict pxb3, xb outcome(3)\npredict pst, stdp outcome(#1)\n* @OBSERVE\n"
    );
    run(&DiffCase::new("estimators_v2_mlogit_predict", mlogit)
        .require_matrices(["e(b)"])
        .compare_dataset(true)
        .tolerances(1e-7, 1e-6));
    run(&rc_case(
        "discrete_predict_rc",
        ORDERED,
        &[
            "oprobit y x1 x2",
            "predict P*_*, pr",
            "predict pf1 pf2, pr",
            "predict pg, outcome(4)",
            "predict ph, xb outcome(2)",
            "predict pi1 pi2 pi3 pi4, xb",
        ],
    ));
}

// ---------------------------------------------------------------------------------------------
// poisson / glm
// ---------------------------------------------------------------------------------------------

const COUNT_REQUIRED: &[&str] = &[
    "e(N)",
    "e(ll)",
    "e(df_m)",
    "e(rank)",
    "e(converged)",
    "e(cmd)",
    "e(predict)",
    "e(title)",
];

const COUNT_OPTIONAL: &[&str] = &[
    "e(vce)",
    "e(ll_0)",
    "e(r2_p)",
    "e(chi2)",
    "e(p)",
    "e(phi)",
    "e(df)",
    "e(deviance)",
    "e(deviance_p)",
    "e(deviance_s)",
    "e(deviance_ps)",
    "e(dispers)",
    "e(dispers_p)",
    "e(dispers_s)",
    "e(dispers_ps)",
    "e(aic)",
    "e(bic)",
    "e(vf)",
    "e(power)",
    "e(canonical)",
    "e(k)",
    "e(k_eq)",
    "e(k_eq_model)",
    "e(k_dv)",
    "e(k_autoCns)",
    "e(N_clust)",
    "e(rc)",
    "e(vcetype)",
    "e(linkf)",
    "e(linkt)",
    "e(varfunc)",
    "e(varfuncf)",
    "e(varfunct)",
    "e(link)",
    "e(offset)",
    "e(opt1)",
    "e(wtype)",
    "e(wexp)",
    "e(chi2type)",
    "e(crittype)",
    "e(clustvar)",
    "e(depvar)",
    "e(properties)",
    "e(estat_cmd)",
    "e(cmdline)",
];

/// `e(chi2)` / `e(p)` are excluded for `gamma` / `igaussian` (see the `glm_count` module docs).
const SCALE_FAMILY_SKIP: &[&str] = &["e(chi2)", "e(p)"];

#[test]
fn poisson_and_glm_models() {
    let cmds: &[&str] = &[
        "poisson cnt x1 x2, exposure(ex)",
        "poisson cnt x1 x2 [fw=fw], vce(robust)",
        "poisson cnt x1 x2 [pw=pw]",
        "poisson cnt x1 x2 i.g, vce(cluster g)",
        "glm cnt x1 x2, family(poisson)",
        "glm ypos x1 x2, family(gaussian)",
        "glm yb x1 x2, family(binomial)",
        "glm yb x1 x2, family(binomial) link(probit) vce(robust)",
        "gen double lex = ln(ex)\nglm cnt x1 x2 [fw=fw], family(poisson) offset(lex)",
        "glm ypos x1 x2, family(gaussian) link(log) vce(robust)",
        "glm yb x1 x2 [aw=pw], family(binomial) link(cloglog)",
    ];
    run_bundle(
        &est_bundle(
            "poisson_glm_models",
            COUNT,
            cmds,
            COUNT_REQUIRED,
            COUNT_OPTIONAL,
            &["e(b)", "e(V)"],
        )
        .require_sample(true),
    );
    let scale_cmds: &[&str] = &[
        "glm ypos x1 x2, family(gamma) link(log) vce(eim)",
        "glm ypos x1 x2, family(gamma)",
        "glm ypos x1 x2, family(igaussian) link(log)",
        "glm ypos x1 x2 [pw=pw], family(gamma) link(log)",
    ];
    let optional: Vec<&str> = COUNT_OPTIONAL
        .iter()
        .copied()
        .filter(|k| !SCALE_FAMILY_SKIP.contains(k))
        .collect();
    run_bundle(
        &est_bundle(
            "glm_scale_models",
            COUNT,
            scale_cmds,
            COUNT_REQUIRED,
            &optional,
            &["e(b)", "e(V)"],
        )
        .require_sample(true),
    );
}

#[test]
fn poisson_and_glm_predict() {
    let script = format!(
        "{COUNT}\npoisson cnt x1 x2, exposure(ex)\npredict pa\npredict pn, n\npredict pir, ir\n\
         predict pxb, xb\npredict pxbno, xb nooffset\npredict pst, stdp\npredict ppr, pr(1)\n\
         predict ppr2, pr(1,3)\npredict pnno, n nooffset\n\
         glm ypos x1 x2, family(gamma) link(log) exposure(ex) vce(eim)\npredict ga\n\
         predict gmu, mu\n\
         predict gxb, xb\npredict geta, eta\npredict gst, stdp\npredict gre, response\n\
         predict gpe, pearson\npredict gde, deviance\npredict gmuno, mu nooffset\n* @OBSERVE\n"
    );
    run(&DiffCase::new("estimators_v2_count_predict", script)
        .require_matrices(["e(b)"])
        .compare_dataset(true)
        .tolerances(1e-7, 1e-6));
}

// ---------------------------------------------------------------------------------------------
// ivregress / newey
// ---------------------------------------------------------------------------------------------

const IV_REQUIRED: &[&str] = &[
    "e(N)",
    "e(rss)",
    "e(mss)",
    "e(rmse)",
    "e(rank)",
    "e(df_m)",
    "e(k_endog)",
    "e(iterations)",
    "e(cmd)",
    "e(vce)",
    "e(estimator)",
    "e(insts)",
    "e(instd)",
    "e(idtype)",
    "e(marginsnotok)",
    "e(title)",
    "e(depvar)",
    "e(predict)",
    "e(properties)",
    "e(cmdline)",
];

const IV_OPTIONAL: &[&str] = &[
    "e(exogr)",
    "e(kappa)",
    "e(tss)",
    "e(rank_mb)",
    "e(df_r)",
    "e(r2)",
    "e(r2_a)",
    "e(chi2)",
    "e(F)",
    "e(J)",
    "e(N_clust)",
    "e(hac_lag)",
    "e(vcetype)",
    "e(exog)",
    "e(endog)",
    "e(small)",
    "e(_r_z__CL)",
    "e(_r_z_abs__CL)",
    "e(clustvar)",
    "e(wmatrix)",
    "e(hac_kernel)",
    "e(constant)",
    "e(wtype)",
    "e(wexp)",
    "e(estat_cmd)",
    "e(footnote)",
    "e(marginsok)",
    "e(marginsprop)",
];

#[test]
fn ivregress_models() {
    let cmds: &[&str] = &[
        "ivregress 2sls y x1 (en = z1 z2 z3)",
        "ivregress 2sls y x1 (en = z1 z2 z3), small vce(robust)",
        "ivregress 2sls y x1 (en en2 = z1 z2 z3) [pw=pw], vce(cluster cl)",
        "ivregress 2sls y (en = z1 z2 z3), vce(hac bartlett 3)",
        "ivregress 2sls y x1 (en = z1), noconstant",
        "ivregress 2sls y x1 (en = z1 z2 z3) [aw=pw] if t > 5",
        "ivregress liml y x1 (en = z1 z2 z3) [fw=fw]",
        "ivregress liml y x1 (en = z1 z2 z3), vce(robust)",
        "ivregress gmm y x1 (en = z1 z2 z3)",
        "ivregress gmm y x1 (en = z1 z2 z3), wmatrix(cluster cl) small",
        "ivregress gmm y x1 (en = z1 z2 z3), wmatrix(hac parzen 2)",
        "ivregress gmm y x1 (en = z1 z2 z3), vce(unadjusted)",
    ];
    run_bundle(
        &est_bundle(
            "ivregress_models",
            IV,
            cmds,
            IV_REQUIRED,
            IV_OPTIONAL,
            &["e(b)", "e(V)"],
        )
        .optional_matrices(["e(V_modelbased)", "e(S)", "e(W)"])
        .require_sample(true),
    );
}

#[test]
fn newey_models() {
    let required = &[
        "e(N)",
        "e(df_m)",
        "e(df_r)",
        "e(F)",
        "e(lag)",
        "e(rank)",
        "e(cmd)",
        "e(title)",
        "e(vcetype)",
        "e(_r_z__CL)",
        "e(_r_z_abs__CL)",
        "e(estat_cmd)",
        "e(predict)",
        "e(depvar)",
    ];
    let optional = &["e(p)", "e(wtype)", "e(wexp)"];
    let cmds: &[&str] = &[
        "newey y x1 en, lag(2)",
        "newey y x1 en if t > 10, lag(0)",
        "newey y x1 en [aw=pw], lag(3)",
    ];
    run_bundle(
        &est_bundle(
            "newey_models",
            IV,
            cmds,
            required,
            optional,
            &["e(b)", "e(V)"],
        )
        .require_sample(true),
    );
    run(&rc_case(
        "newey_rc",
        IV,
        &[
            "newey y x1 en",
            "newey y x1 en [fw=fw], lag(1)",
            "newey y x1 en [pw=pw], lag(1)",
        ],
    ));
}

#[test]
fn ivregress_and_newey_predict() {
    let script = format!(
        "{IV}\nivregress 2sls y x1 (en = z1 z2 z3) if t > 5, small\npredict double p1\n\
         predict p2, xb\npredict p3 if t < 40, residuals\npredict p4, stdp\npredict p6, pr(0,1)\n\
         predict p7, stdf\npredict p8, e(0,1)\npredict p9, ystar(0,1)\npredict p10, pr(.,1)\n\
         predict p11, e(0,.)\nivregress liml y x1 (en = z1 z2 z3)\npredict p12, stdf\n\
         newey y x1 en, lag(2)\npredict q1\npredict q2, residuals\npredict float q3, stdp\n\
         * @OBSERVE\n"
    );
    run(&DiffCase::new("estimators_v2_iv_newey_predict", script)
        .require_matrices(["e(b)"])
        .compare_dataset(true)
        .tolerances(1e-7, 1e-6));
    run(&rc_case(
        "iv_newey_predict_rc",
        IV,
        &[
            "ivregress 2sls y x1 (en = z1 z2 z3)",
            "predict p8, foo",
            "newey y x1 en, lag(2)",
            "predict q4, stdf",
            "predict q5, scores",
        ],
    ));
}

#[test]
fn ivregress_rc_contracts() {
    run(&rc_case(
        "iv_rc",
        IV,
        &[
            "ivregress 2sls y x1 (en en2 = z1)",
            "ivregress 2sls y x1 (en = z1 z2) [fw=fw], vce(hac bartlett 2)",
            "ivregress foo y x1 (en = z1 z2)",
        ],
    ));
}

// ---------------------------------------------------------------------------------------------
// estat
// ---------------------------------------------------------------------------------------------

const ESTAT_KEYS: &[&str] = &[
    "r(mineig)",
    "r(df)",
    "r(score)",
    "r(p_score)",
    "r(basmann)",
    "r(p_basmann)",
    "r(sargan)",
    "r(p_sargan)",
    "r(basmann_df_d)",
    "r(basmann_df_n)",
    "r(ar_df)",
    "r(ar)",
    "r(p_ar)",
    "r(J_df)",
    "r(HansenJ)",
    "r(p_HansenJ)",
    "r(wudf_r)",
    "r(wu)",
    "r(p_wu)",
    "r(durbin)",
    "r(p_durbin)",
    "r(regFdf_d)",
    "r(regFdf_n)",
    "r(regF)",
    "r(p_regF)",
    "r(r_score)",
    "r(p_r_score)",
    "r(C)",
    "r(p_C)",
];

#[test]
fn estat_iv_diagnostics() {
    let cmds: &[&str] = &[
        "quietly ivregress 2sls y x1 (en = z1 z2 z3)\nestat firststage",
        "quietly ivregress 2sls y x1 (en = z1 z2 z3), vce(robust)\nestat firststage",
        "quietly ivregress 2sls y x1 (en = z1 z2 z3), vce(cluster cl)\nestat firststage",
        "quietly ivregress 2sls y x1 (en en2 = z1 z2 z3)\nestat firststage",
        "quietly ivregress 2sls y x1 (en = z1 z2 z3)\nestat overid",
        "quietly ivregress 2sls y x1 (en = z1 z2 z3), vce(robust)\nestat overid",
        "quietly ivregress liml y x1 (en = z1 z2 z3)\nestat overid",
        "quietly ivregress gmm y x1 (en = z1 z2 z3)\nestat overid",
        "quietly ivregress 2sls y x1 (en = z1 z2 z3)\nestat endogenous",
        "quietly ivregress 2sls y x1 (en = z1 z2 z3), vce(robust)\nestat endogenous",
        "quietly ivregress gmm y x1 (en = z1 z2 z3)\nestat endogenous",
    ];
    run_bundle(
        &DiffCase::workflow("estimators_v2_estat_iv", packed_script(IV, cmds))
            .optional_scalars(strings(ESTAT_KEYS))
            .optional_matrices(["r(singleresults)", "r(multiresults)"])
            .tolerances(1e-7, 1e-6),
    );
}

#[test]
fn estat_ic_vce_summarize() {
    let cmds: &[&str] = &[
        "quietly ologit y x1 x2\nestat ic",
        "quietly oprobit y x1 x2 [fw=fw]\nestat ic, n(50)",
        "quietly ologit y x1 x2 i.g\nestat vce, correlation",
        "quietly oprobit y x1 x2\nestat vce",
        "quietly ologit y x1 x2 i.g\nestat summarize",
        "quietly oprobit y x1 x2 [pw=pw]\nestat summarize",
    ];
    run_bundle(
        &DiffCase::workflow("estimators_v2_estat_general", packed_script(ORDERED, cmds))
            .optional_matrices(["r(S)", "r(V)", "r(stats)"])
            .tolerances(1e-7, 1e-6),
    );
    run(&rc_case(
        "estat_rc",
        IV,
        &[
            "estat ic",
            "ivregress 2sls y x1 (en = z1)",
            "estat overid",
            "estat bogus",
            "ivregress liml y x1 (en = z1 z2 z3)",
            "estat endogenous",
            "ivregress 2sls y x1 (en = z1 z2 z3) [aw=pw]",
            "estat overid",
        ],
    ));
}

// ---------------------------------------------------------------------------------------------
// stset / stcox
// ---------------------------------------------------------------------------------------------

const STSET_KEYS: &[&str] = &["r(N)", "r(sum_w)", "r(sum)", "r(mean)", "r(min)", "r(max)"];

#[test]
fn stset_declarations() {
    let cmds: &[&str] = &[
        "stset time, failure(died)",
        "stset time",
        "stset ftime, failure(died) scale(2)",
        "stset time, failure(st2==1 2)",
        "stset time if x1 > -0.5, failure(died) origin(time 1) enter(time 3) exit(time 20)",
        "stset time, failure(died) enter(ent) id(id)",
        "stset time, failure(d2) id(id2)",
        "stset time, failure(died) id(id2)",
    ];
    run_bundle(
        &DiffCase::workflow(
            "estimators_v2_stset_declarations",
            packed_script(SURV, cmds),
        )
        .require_scalars(strings(STSET_KEYS))
        .compare_dataset(true)
        .tolerances(1e-9, 1e-9),
    );
}

const COX_REQUIRED: &[&str] = &[
    "e(N)",
    "e(ll)",
    "e(ll_0)",
    "e(r2_p)",
    "e(df_m)",
    "e(chi2)",
    "e(rank)",
    "e(converged)",
    "e(N_sub)",
    "e(N_fail)",
    "e(risk)",
    "e(cmd)",
    "e(cmd2)",
    "e(vce)",
    "e(chi2type)",
    "e(crittype)",
    "e(method)",
    "e(ties)",
    "e(t0)",
    "e(depvar)",
    "e(predict)",
    "e(estat_cmd)",
    "e(marginsnotok)",
    "e(marginsfootnote)",
    "e(marginsprop)",
    "e(k_eform)",
    "e(footnote)",
    "e(properties)",
    "e(datasignaturevars)",
    "e(cmdline)",
];

const COX_OPTIONAL: &[&str] = &[
    "e(N_strata)",
    "e(N_clust)",
    "e(vcetype)",
    "e(strata)",
    "e(clustvar)",
];

#[test]
fn stcox_models() {
    let cmds: &[&str] = &[
        "stset time, failure(died)\nstcox x1 x2",
        "stset time, failure(died)\nstcox x1 x2, efron",
        "stset time, failure(died)\nstcox x1 x2, vce(robust)",
        "stset time, failure(died)\nstcox x1 x2, efron vce(cluster grp)",
        "stset time, failure(died)\nstcox x1 x2, strata(grp)",
        "stset time, failure(died)\nstcox x1 i.st2",
        "stset time, failure(died) enter(ent)\nstcox x1 x2, efron",
        "stset time, failure(died) enter(ent)\nstcox x1 x2, vce(robust) efron",
        "stset time, failure(died)\nstcox x1 x2 if x1 > -0.8, efron strata(grp st2) vce(cluster st2)",
        "stset time, failure(d2) id(id2)\nstcox x1 x2, vce(robust)",
        "stset time, failure(d2) id(id2)\nstcox x1 x2, vce(cluster grp)",
        "stset time, failure(died)\nstcox x1 x2, nohr",
    ];
    run_bundle(
        &est_bundle(
            "stcox_models",
            SURV,
            cmds,
            COX_REQUIRED,
            COX_OPTIONAL,
            &["e(b)", "e(V)"],
        )
        .optional_matrices(["e(V_modelbased)"])
        .require_sample(true),
    );
}

#[test]
fn stcox_predict() {
    let cmds: Vec<String> = [
        "stset time, failure(died)\nstcox x1 x2",
        "stset time, failure(died)\nstcox x1 x2, efron",
        "stset time, failure(died) enter(ent)\nstcox x1 x2, efron strata(grp)",
    ]
    .iter()
    .map(|cmd| {
        format!(
            "{cmd}\npredict hr\npredict double hr2 if x1 > 0, hr\npredict double xb, xb\n\
             predict double se, stdp\npredict double h0, basechazard\n\
             predict double s0, basesurv"
        )
    })
    .collect();
    let refs: Vec<&str> = cmds.iter().map(String::as_str).collect();
    run_bundle(
        &DiffCase::workflow("estimators_v2_stcox_predict", packed_script(SURV, &refs))
            .require_matrices(["e(b)"])
            .compare_dataset(true)
            .tolerances(1e-7, 1e-6),
    );
}

#[test]
fn stset_stcox_rc_contracts() {
    run(&rc_case(
        "stcox_rc",
        SURV,
        &[
            "stcox x1 x2",
            "stset time, failure(died)",
            "stcox",
            "stcox x1 x2, bogus",
            "stset time, failure(died) bogus",
        ],
    ));
}

// ---------------------------------------------------------------------------------------------
// _qreg
// ---------------------------------------------------------------------------------------------

#[test]
fn underscore_qreg() {
    let keys = &[
        "r(N)",
        "r(sum_w)",
        "r(df_m)",
        "r(sum_adev)",
        "r(q)",
        "r(q_v)",
        "r(sum_rdev)",
        "r(convcode)",
        "r(tolerance)",
    ];
    let cmds: &[&str] = &[
        "regress y x1\n_qreg y x1 x2",
        "_qreg y x1 x2, quantile(.25)",
        "_qreg y x1 x2 if x1 > 0, quantile(.75) level(90) nolog",
        "_qreg y",
        "_qreg y x1 x1",
    ];
    run_bundle(
        &DiffCase::workflow("estimators_v2_qreg_programmer", packed_script(QREG, cmds))
            .require_scalars(strings(keys))
            .absent_scalars(strings(&["e(cmd)", "e(N)"]))
            .require_matrices(["e(b)"])
            .absent_matrices(["e(V)"])
            .require_sample(true)
            .tolerances(1e-9, 1e-9),
    );
    run(&rc_case(
        "qreg_programmer_rc",
        QREG,
        &[
            "_qreg y x1 x2, quantile(.25) wlsiter(3)",
            "_qreg y x1 x2, vce(robust)",
        ],
    ));
}

// ---------------------------------------------------------------------------------------------
// Deliberate deviations: named `_rc = 199`
// ---------------------------------------------------------------------------------------------

#[test]
fn unsupported_options_return_rc_199() {
    let cases: &[(&str, &str)] = &[
        (COUNT, "glm cnt x1 x2, family(poisson) link(nbinomial)"),
        (COUNT, "glm cnt x1 x2, family(nbinomial 1) vce(unbiased)"),
        (IV, "ivregress gmm y x1 (en = z1 z2 z3), igmm"),
        (IV, "ivregress 2sls y x1 (en = z1 z2 z3), vce(jackknife)"),
        (
            IV,
            "ivregress 2sls y x1 (en = z1 z2 z3)\npredict sc, scores",
        ),
        (
            IV,
            "ivregress 2sls y x1 (en = z1 z2 z3), vce(hac bartlett 2)\nestat overid",
        ),
        (SURV, "stset time, failure(died)\nstcox x1 x2, exactm"),
        (SURV, "stset time, failure(died)\nstcox x1 x2, shared(grp)"),
        (
            SURV,
            "stset time, failure(died)\nstcox x1 x2\npredict dfb*, dfbeta",
        ),
        (QREG, "_qreg y x1 x2, quantile(50)"),
    ];
    for &(fixture, script) in cases {
        let mut session = StataSession::new(".");
        let setup = session.run_script(fixture).expect("fixture runs");
        assert_eq!(setup.rc, 0);
        let mut lines: Vec<&str> = script.lines().collect();
        let last = lines.pop().expect("command");
        for line in lines {
            session
                .eval(line)
                .unwrap_or_else(|e| panic!("setup `{line}` failed: {e}"));
        }
        let err = session
            .eval(last)
            .expect_err(&format!("expected _rc = 199 for `{last}`"));
        assert_eq!(err.rc(), 199, "`{last}` must return _rc = 199, got: {err}");
        assert!(
            err.to_string()
                .to_ascii_lowercase()
                .contains("not implemented"),
            "`{last}` must name the unimplemented feature, got: {err}"
        );
    }
}
