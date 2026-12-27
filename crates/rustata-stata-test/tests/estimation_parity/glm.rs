use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, scalar_key};

const PPML_BASE_SCALARS: &[&str] = &[
    "e(N)",
    "e(N_full)",
    "e(df_a)",
    "e(df_m)",
    "e(rank)",
    "e(ll)",
    "e(ll_0)",
    "e(r2_p)",
    "e(deviance)",
    "e(chi2)",
    "e(num_singletons)",
    "e(num_separated)",
    "e(converged)",
];

const LOGIT_BASE_SCALARS: &[&str] = &[
    "e(N)",
    "e(df_m)",
    "e(rank)",
    "e(ll)",
    "e(ll_0)",
    "e(r2_p)",
    "e(chi2)",
    "e(p)",
    "e(converged)",
];

fn ppml_fixture_preamble() -> &'static str {
    r#"
clear all
set obs 48
gen int id = _n
gen byte firm = mod(_n - 1, 6) + 1
gen byte year = floor((_n - 1) / 6) + 1
gen byte sector = mod(_n - 1, 3) + 1
gen double x1 = mod(7 * _n, 11) * 0.2 - 1.0
gen double x2 = mod(5 * _n, 9) * 0.25 - 1.0
gen double y_pois = floor(exp(0.5 + 0.6 * x1 - 0.4 * x2 + 0.2 * firm - 0.1 * year))
* Inject all-zero FE group (firm == 6) to exercise FE separation drop + e(sample) mapping.
replace y_pois = 0 if firm == 6
gen int fw = mod(_n, 3) + 1
gen double pw = 1.0 + 0.25 * mod(_n, 4)
"#
}

fn logit_fixture_preamble() -> &'static str {
    r#"
clear all
set obs 80
gen int id = _n
gen byte firm = mod(_n - 1, 5) + 1
gen byte sector = mod(_n - 1, 3) + 1
gen double x1 = mod(7 * _n, 11) * 0.2 - 1.0
gen double x2 = mod(5 * _n, 9) * 0.25 - 1.0
gen double noise = mod(17 * _n, 23) * 0.25 - 2.75
gen byte y_bin = (0.3 + 0.9 * x1 - 0.7 * x2 + 0.4 * (firm == 2) - 0.3 * (firm == 3) + noise > 0)
gen int fw = mod(_n, 3) + 1
gen double pw = 1.0 + 0.25 * mod(_n, 4)
"#
}

#[test]
fn ppmlhdfe_1way_2way_separation_weights_and_clusters() {
    let specs: &[(&str, &str, &[&str])] = &[
        (
            "ppmlhdfe_1way_fe_sep",
            "ppmlhdfe y_pois x1 x2, absorb(firm)",
            &[],
        ),
        (
            "ppmlhdfe_2way_fe_sep_robust",
            "ppmlhdfe y_pois x1 x2, absorb(firm year) vce(robust)",
            &[],
        ),
        ("ppmlhdfe_noabsorb", "ppmlhdfe y_pois x1 x2", &[]),
        (
            "ppmlhdfe_2way_fweight",
            "ppmlhdfe y_pois x1 x2 [fw=fw], absorb(firm year)",
            &[],
        ),
        (
            "ppmlhdfe_2way_pweight",
            "ppmlhdfe y_pois x1 x2 [pw=pw], absorb(firm year)",
            &[],
        ),
        (
            "ppmlhdfe_2way_cluster_1way",
            "ppmlhdfe y_pois x1 x2, absorb(firm year) vce(cluster firm)",
            &["e(N_clust)", "e(N_clust1)"],
        ),
    ];

    for &(case_id, cmd, extra) in specs {
        let script = format!("{}\n{}\n* @OBSERVE\n", ppml_fixture_preamble(), cmd);
        let mut req: Vec<String> = PPML_BASE_SCALARS.iter().map(|s| (*s).to_string()).collect();
        req.extend(extra.iter().map(|s| (*s).to_string()));
        let case = DiffCase::new(case_id, script)
            .require_addons(["ppmlhdfe", "reghdfe", "ftools"])
            .require_scalars(req)
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(1e-5, 1e-5);
        run_case_from_env(&case, &GoldenStore::workspace_default())
            .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
    }

    // 2-way cluster on a positive-definite 2-way panel (8 firms × 6 years × 2 reps = 96 obs).
    let script_2way_cl = r#"
clear all
set obs 96
gen int id = _n
gen byte firm = mod(_n - 1, 8) + 1
gen byte year = mod(floor((_n - 1) / 8), 6) + 1
gen byte rep = floor((_n - 1) / 48) + 1
gen double x1 = mod(7 * _n, 13) * 0.15 - 0.9 + 0.1 * rep
gen double x2 = mod(5 * _n, 11) * 0.18 - 0.9 - 0.08 * rep
gen double y_pois = floor(exp(0.6 + 0.5 * x1 - 0.35 * x2 + 0.15 * firm - 0.1 * year + 0.2 * mod(_n * _n, 5)))
ppmlhdfe y_pois x1 x2, absorb(firm year) vce(cluster firm year)
* @OBSERVE
"#;
    let mut req_2cl: Vec<String> = PPML_BASE_SCALARS.iter().map(|s| (*s).to_string()).collect();
    req_2cl.extend([
        "e(N_clust)".to_string(),
        "e(N_clust1)".to_string(),
        "e(N_clust2)".to_string(),
    ]);
    let case_2cl = DiffCase::new("ppmlhdfe_2way_cluster_2way", script_2way_cl)
        .require_addons(["ppmlhdfe", "reghdfe", "ftools"])
        .require_scalars(req_2cl)
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_2cl, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for ppmlhdfe_2way_cluster_2way: {e:?}"));

    // Non-trivial ReLU/simplex separation: binary regressor `sep_x` is 1 ONLY on zero-outcome
    // observations within non-zero FEs, forcing ReLU separation drops beyond FE-only checks.
    let script_relu = format!(
        "{}\ngen byte sep_x = (id == 1 | id == 2)\nreplace y_pois = 0 if sep_x == 1\nppmlhdfe y_pois x1 x2 sep_x, absorb(firm year)\n* @OBSERVE\n",
        ppml_fixture_preamble()
    );
    let case_relu = DiffCase::new("ppmlhdfe_relu_separation", script_relu)
        .require_addons(["ppmlhdfe", "reghdfe", "ftools"])
        .require_scalars(PPML_BASE_SCALARS.iter().copied())
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_relu, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for ppmlhdfe_relu_separation: {e:?}"));
}

#[test]
fn ppmlhdfe_d_and_predict_with_and_without_d() {
    // 1. With `d(fe_sum)`: `predict` succeeds for default (`mu`), `xb`, `mu`, `eta`, `xbd`, `d`, `res`.
    let script_with_d = format!(
        r#"{}
ppmlhdfe y_pois x1 x2 i.sector, absorb(firm year) d(fe_sum)
sort id
predict p_def
predict p_xb, xb
predict p_mu, mu
predict p_eta, eta
predict p_xbd, xbd
predict p_d, d
predict p_res, res
* @OBSERVE
"#,
        ppml_fixture_preamble()
    );
    let case_with_d = DiffCase::new("ppmlhdfe_with_d_and_predict", script_with_d)
        .require_addons(["ppmlhdfe", "reghdfe", "ftools"])
        .require_scalars(PPML_BASE_SCALARS.iter().copied())
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_with_d, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for ppmlhdfe_with_d_and_predict: {e:?}"));

    // 2. Without `d()`: `xb` succeeds (`rc=0`), while `mu`, `eta`, `xbd` fail with `_rc = 9`,
    //    and `residuals` fails with `_rc = 198` (matching installed `ppmlhdfe 2.3.3`).
    let script_without_d = format!(
        r#"{}
ppmlhdfe y_pois x1 x2, absorb(firm year)
capture predict p_xb, xb
scalar rc_xb = _rc
capture predict p_mu, mu
scalar rc_mu = _rc
capture predict p_eta, eta
scalar rc_eta = _rc
capture predict p_xbd, xbd
scalar rc_xbd = _rc
capture predict p_res, residuals
scalar rc_residuals = _rc
* @OBSERVE
"#,
        ppml_fixture_preamble()
    );
    let case_no_d = DiffCase::new("ppmlhdfe_without_d_predict_rules", script_without_d)
        .require_addons(["ppmlhdfe", "reghdfe", "ftools"])
        .require_scalars([
            scalar_key::scalar("rc_xb"),
            scalar_key::scalar("rc_mu"),
            scalar_key::scalar("rc_eta"),
            scalar_key::scalar("rc_xbd"),
            scalar_key::scalar("rc_residuals"),
        ])
        .compare_dataset(true)
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_no_d, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for ppmlhdfe_without_d_predict_rules: {e:?}"));
}

#[test]
fn logit_plain_vces_weights_factors_predict_and_unconditional_fe_logit() {
    // 1. Plain `logit` with `vce(oim)`, `vce(robust)`, `vce(cluster firm)`, `[fw]`, `[pw]`,
    //    and `predict` (`pr` default, `pr`, `xb`, `residuals`).
    let specs: &[(&str, &str, &[&str], bool)] = &[
        (
            "logit_oim_and_predict",
            "logit y_bin x1 x2 i.sector\npredict p_def\npredict p_pr, pr\npredict p_xb, xb\npredict p_res, residuals",
            &[],
            true,
        ),
        ("logit_robust", "logit y_bin x1 x2, vce(robust)", &[], false),
        (
            "logit_cluster_firm",
            "logit y_bin x1 x2, vce(cluster firm)",
            &["e(N_clust)"],
            false,
        ),
        ("logit_fweight", "logit y_bin x1 x2 [fw=fw]", &[], false),
        ("logit_pweight", "logit y_bin x1 x2 [pw=pw]", &[], false),
    ];

    for &(case_id, cmd, extra, cmp_ds) in specs {
        let script = format!("{}\n{}\n* @OBSERVE\n", logit_fixture_preamble(), cmd);
        let mut req: Vec<String> = LOGIT_BASE_SCALARS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        req.extend(extra.iter().map(|s| (*s).to_string()));
        let case = DiffCase::new(case_id, script)
            .require_scalars(req)
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .compare_dataset(cmp_ds)
            .tolerances(1e-5, 1e-5);
        run_case_from_env(&case, &GoldenStore::workspace_default())
            .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
    }

    // 2. `logit ..., noconstant` (no `e(ll_0)` or `e(r2_p)`).
    let script_nocons = format!(
        "{}\nlogit y_bin x1 x2, noconstant\n* @OBSERVE\n",
        logit_fixture_preamble()
    );
    let case_nocons = DiffCase::new("logit_noconstant", script_nocons)
        .require_scalars(["e(N)", "e(df_m)", "e(rank)", "e(ll)", "e(chi2)", "e(p)"])
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_nocons, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for logit_noconstant: {e:?}"));

    // 3. Unconditional FE-`logit` (`logit y_sep x1 x2 i.firm`) with perfect-prediction group
    //    (`firm == 5` all 1s -> `5o.firm` omitted and 16 obs dropped from `e(sample)`).
    let script_fe_logit = format!(
        "{}\ngen byte y_sep = y_bin\nreplace y_sep = 1 if firm == 5\nlogit y_sep x1 x2 i.firm\npredict p_pr, pr\npredict p_xb, xb\n* @OBSERVE\n",
        logit_fixture_preamble()
    );
    let case_fe = DiffCase::new("logit_unconditional_fe_and_separation", script_fe_logit)
        .require_scalars(LOGIT_BASE_SCALARS.iter().copied())
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_fe, &GoldenStore::workspace_default()).unwrap_or_else(|e| {
        panic!("parity failed for logit_unconditional_fe_and_separation: {e:?}")
    });
}

#[test]
fn ppmlhdfe_and_logit_reject_aweights_with_rc_101() {
    // Same-command `[aw]` rejection parity (`expected_rc = 101`) for BOTH `ppmlhdfe` and `logit`.
    let script_ppml_aw = format!(
        "{}\ncapture ppmlhdfe y_pois x1 x2 [aw=pw], absorb(firm)\n* @OBSERVE\n",
        ppml_fixture_preamble()
    );
    let case_ppml_aw = DiffCase::new("ppmlhdfe_rejects_aweight_rc_101", script_ppml_aw)
        .require_addons(["ppmlhdfe", "reghdfe", "ftools"])
        .expected_rc(101);
    run_case_from_env(&case_ppml_aw, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for ppmlhdfe_rejects_aweight_rc_101: {e:?}"));

    let script_logit_aw = format!(
        "{}\ncapture logit y_bin x1 x2 [aw=pw]\n* @OBSERVE\n",
        logit_fixture_preamble()
    );
    let case_logit_aw =
        DiffCase::new("logit_rejects_aweight_rc_101", script_logit_aw).expected_rc(101);
    run_case_from_env(&case_logit_aw, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for logit_rejects_aweight_rc_101: {e:?}"));
}

#[test]
fn logit_separation_rules_grouped_residuals_and_refit_match_stata() {
    // 1. Continuous complete separation (`bin = x > 4`) returns 2000 and clears prior `e()`.
    let script_cont_sep = r#"
clear
set obs 40
gen double x = mod(7*_n, 11)
gen double y = 1.5 + 2*x + mod(11*_n, 7)
gen double bin = (x > 4)
regress y x
capture logit bin x
scalar rc_sep = _rc
capture predict double _p_after_sep
scalar rc_pred = _rc
* @OBSERVE
"#;
    let case_cont = DiffCase::new("logit_continuous_separation_rc2000", script_cont_sep)
        .require_scalars(["scalar(rc_sep)", "scalar(rc_pred)"]);
    run_case_from_env(&case_cont, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for logit_continuous_separation_rc2000: {e:?}"));

    // 2. Factor base-level perfect prediction (`replace bin = 1 if g == 1`): drops 8 obs, posts 2x4 `e(rules)`.
    let script_base_sep = r#"
clear
set obs 40
gen int id = _n
gen byte g = mod(_n-1, 5) + 1
gen double x = mod(7*_n, 11)
gen double bin = mod(_n, 3) == 1
replace bin = 1 if g == 1
logit bin x i.g
predict double p_pr, pr
predict double p_res, residuals
* @OBSERVE
"#;
    let case_base = DiffCase::new("logit_base_level_separation_rules", script_base_sep)
        .require_scalars(["e(N)", "e(ll)", "e(converged)", "e(df_m)"])
        .require_matrices(["e(b)", "e(V)", "e(rules)"])
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_base, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for logit_base_level_separation_rules: {e:?}"));

    // 3. Covariate-pattern grouped Pearson residuals (plain, out-of-sample, `[fw]`, `[pw]` -> 135).
    let script_res = r#"
clear
set obs 40
gen int id = _n
gen double x = mod(7*_n, 11)
gen double bin = mod(_n, 3) == 1
gen int fw = 1 + mod(_n, 3)

logit bin x
predict double r_all, residuals

logit bin x if _n <= 30
predict double r_sub, residuals

logit bin x [fw=fw]
predict double r_fw, residuals

logit bin x [pw=fw]
capture predict double r_pw, residuals
scalar rc_pw_res = _rc
* @OBSERVE
"#;
    let case_res = DiffCase::new("logit_grouped_pearson_residuals", script_res)
        .require_scalars(["scalar(rc_pw_res)"])
        .compare_dataset(true)
        .tolerances(1e-6, 1e-6);
    run_case_from_env(&case_res, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for logit_grouped_pearson_residuals: {e:?}"));

    // 4. Failed refit `e()` boundary (`ppmlhdfe [aw]` clears `e()` -> 301; `logit` errors keep `e()` -> 0;
    //    dropped `ppmlhdfe` `d()` variable -> `predict ..., mu` returns 111).
    let script_refit = format!(
        r#"{}
regress y_pois x1
capture ppmlhdfe y_pois x1 [aw=pw], absorb(firm)
scalar rc_pp_aw = _rc
capture predict double _p_pp
scalar rc_p_pp = _rc

regress y_pois x1
capture logit y_pois typo
scalar rc_lg_unk = _rc
capture predict double _p_lg1
scalar rc_p_lg1 = _rc

ppmlhdfe y_pois x1, absorb(firm) d(fe_sum)
drop fe_sum
capture predict double p_mu, mu
scalar rc_drop_d = _rc
* @OBSERVE
"#,
        ppml_fixture_preamble()
    );
    let case_refit = DiffCase::new("glm_refit_clear_and_dropped_d_rc111", script_refit)
        .require_addons(["ppmlhdfe", "reghdfe", "ftools"])
        .require_scalars([
            "scalar(rc_pp_aw)",
            "scalar(rc_p_pp)",
            "scalar(rc_lg_unk)",
            "scalar(rc_p_lg1)",
            "scalar(rc_drop_d)",
        ]);
    run_case_from_env(&case_refit, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for glm_refit_clear_and_dropped_d_rc111: {e:?}"));
}
