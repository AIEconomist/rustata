use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, scalar_key};

const IVREG2_BASE_SCALARS: &[&str] = &[
    "e(N)",
    "e(df_m)",
    "e(inexog_ct)",
    "e(exexog_ct)",
    "e(endog_ct)",
    "e(r2)",
    "e(r2_a)",
    "e(rmse)",
    "e(rss)",
    "e(mss)",
    "e(F)",
    "e(widstat)",
    "e(idstat)",
    "e(idp)",
    "e(j)",
    "e(jdf)",
];

const IVREGHDFE_BASE_SCALARS: &[&str] = &[
    "e(N)",
    "e(N_full)",
    "e(num_singletons)",
    "e(df_a)",
    "e(df_m)",
    "e(df_r)",
    "e(inexog_ct)",
    "e(exexog_ct)",
    "e(endog_ct)",
    "e(r2)",
    "e(r2_a)",
    "e(rmse)",
    "e(rss)",
    "e(mss)",
    "e(F)",
    "e(widstat)",
    "e(idstat)",
    "e(idp)",
    "e(j)",
    "e(jdf)",
];

fn iv_panel_preamble() -> &'static str {
    r#"
clear all
set obs 40
gen int id = _n
gen byte firm = mod(_n - 1, 5) + 1
gen byte year = floor((_n - 1) / 5) + 1
gen byte sector = mod(_n - 1, 3) + 1
gen double x1 = mod(7 * _n, 11) + 0.5 * year
gen double z1 = mod(3 * _n, 13) + 0.3 * firm
gen double z2 = mod(5 * _n, 17) - 0.2 * year
gen double x_endog = 0.7 * z1 + 0.4 * z2 + 0.2 * x1 + 0.1 * mod(_n, 4)
gen double y = 1.5 + 2.0 * x_endog - 0.8 * x1 + 0.5 * firm - 0.3 * year + 0.4 * (sector == 2) + 0.2 * mod(11 * _n, 7)
gen int fw = mod(_n, 3) + 1
gen double aw = 1 + 0.25 * mod(_n, 4)
xtset firm year
"#
}

fn iv_twoway_cluster_preamble() -> &'static str {
    r#"
clear all
set obs 240
gen int id = _n
gen byte firm = mod(_n - 1, 12) + 1
gen byte year = mod(floor((_n - 1) / 12), 10) + 1
gen byte rep = floor((_n - 1) / 120) + 1
gen double x1 = mod(7 * _n, 13) + 0.3 * rep + 0.15 * year + 0.07 * mod(_n * _n, 17)
gen double z1 = mod(3 * _n, 17) + 0.4 * rep - 0.2 * firm + 0.11 * mod(_n * _n + 3 * _n, 19)
gen double z2 = mod(5 * _n, 19) - 0.25 * rep + 0.1 * year + 0.13 * mod(2 * _n * _n + 5, 23)
gen double x_endog = 0.6 * z1 + 0.5 * z2 + 0.15 * x1 + 0.35 * mod(11 * _n, 7) + 0.2 * mod(_n * _n, 11)
gen double y = 1.2 + 1.9 * x_endog - 0.7 * x1 + 0.6 * firm - 0.4 * year + 0.5 * mod(13 * _n, 9) + 0.3 * rep + 0.4 * mod(3 * _n * _n + _n, 29)
"#
}

#[test]
fn ivreg2_just_id_over_id_small_nocons_robust_and_clusters() {
    let specs: &[(&str, &str, &[&str])] = &[
        ("ivreg2_just_id_default", "ivreg2 y x1 (x_endog = z1)", &[]),
        (
            "ivreg2_over_id_default",
            "ivreg2 y x1 (x_endog = z1 z2)",
            &["e(jp)", "e(sargan)", "e(sarganp)"],
        ),
        (
            "ivreg2_over_id_small",
            "ivreg2 y x1 (x_endog = z1 z2), small",
            &["e(df_r)", "e(jp)", "e(sargan)", "e(sarganp)"],
        ),
        (
            "ivreg2_nocons_robust",
            "ivreg2 y x1 (x_endog = z1 z2), noconstant robust",
            &["e(rkf)", "e(jp)"],
        ),
        (
            "ivreg2_cluster_1way_small",
            "ivreg2 y x1 (x_endog = z1 z2), cluster(firm) small",
            &["e(df_r)", "e(N_clust)", "e(rkf)", "e(jp)"],
        ),
    ];

    for &(case_id, cmd, extra_scalars) in specs {
        let script = format!("{}\n{}\n* @OBSERVE\n", iv_panel_preamble(), cmd);
        let mut req: Vec<String> = IVREG2_BASE_SCALARS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        req.extend(extra_scalars.iter().map(|s| (*s).to_string()));
        let case = DiffCase::new(case_id, script)
            .require_addons(["ivreg2", "ranktest"])
            .require_scalars(req)
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(1e-5, 1e-5);
        run_case_from_env(&case, &GoldenStore::workspace_default())
            .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
    }

    // 2-way cluster on a strictly positive-definite panel (10 firms × 8 years × 2 reps = 160 obs).
    let script_2way = format!(
        "{}\nivreg2 y x1 (x_endog = z1 z2), cluster(firm year)\n* @OBSERVE\n",
        iv_twoway_cluster_preamble()
    );
    let mut req_2way: Vec<String> = IVREG2_BASE_SCALARS
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    req_2way.extend([
        "e(N_clust)".to_string(),
        "e(N_clust1)".to_string(),
        "e(N_clust2)".to_string(),
        "e(rkf)".to_string(),
        "e(jp)".to_string(),
    ]);
    let case_2way = DiffCase::new("ivreg2_cluster_2way", script_2way)
        .require_addons(["ivreg2", "ranktest"])
        .require_scalars(req_2way)
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_2way, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for ivreg2_cluster_2way: {e:?}"));
}

#[test]
fn ivreghdfe_1way_2way_singletons_robust_and_clusters() {
    // 1-way and 2-way absorbed FE + iterative singleton drops (firm=99 in obs 41, year=99 in obs 42).
    let singleton_preamble = format!(
        "{}\nset obs 42\nreplace id = 41 in 41\nreplace firm = 99 in 41\nreplace year = 1 in 41\nreplace sector = 1 in 41\nreplace x1 = 2.0 in 41\nreplace z1 = 3.0 in 41\nreplace z2 = 4.0 in 41\nreplace x_endog = 5.0 in 41\nreplace y = 10.0 in 41\nreplace fw = 1 in 41\nreplace aw = 1.0 in 41\nreplace id = 42 in 42\nreplace firm = 1 in 42\nreplace year = 99 in 42\nreplace sector = 2 in 42\nreplace x1 = 1.5 in 42\nreplace z1 = 2.5 in 42\nreplace z2 = 3.5 in 42\nreplace x_endog = 4.5 in 42\nreplace y = 9.0 in 42\nreplace fw = 1 in 42\nreplace aw = 1.0 in 42\n",
        iv_panel_preamble()
    );

    let specs: &[(&str, &str, &[&str])] = &[
        (
            "ivreghdfe_1way_default",
            "ivreghdfe y x1 (x_endog = z1 z2), absorb(firm)",
            &["e(jp)", "e(sargan)", "e(sarganp)"],
        ),
        (
            "ivreghdfe_2way_singletons_robust",
            "ivreghdfe y x1 (x_endog = z1 z2), absorb(firm year) robust",
            &["e(rkf)", "e(jp)"],
        ),
        (
            "ivreghdfe_1way_cluster_firm",
            "ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) cluster(firm)",
            &["e(N_clust)", "e(rkf)", "e(jp)"],
        ),
    ];

    for &(case_id, cmd, extra_scalars) in specs {
        let script = format!("{}\n{}\n* @OBSERVE\n", singleton_preamble, cmd);
        let mut req: Vec<String> = IVREGHDFE_BASE_SCALARS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        req.extend(extra_scalars.iter().map(|s| (*s).to_string()));
        let case = DiffCase::new(case_id, script)
            .require_addons(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"])
            .require_scalars(req)
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(1e-5, 1e-5);
        run_case_from_env(&case, &GoldenStore::workspace_default())
            .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
    }

    // 2-way cluster + 2-way FE on the 160-obs positive-definite panel.
    let script_2way = format!(
        "{}\nivreghdfe y x1 (x_endog = z1 z2), absorb(firm year) cluster(firm year)\n* @OBSERVE\n",
        iv_twoway_cluster_preamble()
    );
    let mut req_2way: Vec<String> = IVREGHDFE_BASE_SCALARS
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    req_2way.extend([
        "e(N_clust)".to_string(),
        "e(N_clust1)".to_string(),
        "e(N_clust2)".to_string(),
        "e(rkf)".to_string(),
        "e(jp)".to_string(),
    ]);
    let case_2way = DiffCase::new("ivreghdfe_2way_cluster", script_2way)
        .require_addons(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"])
        .require_scalars(req_2way)
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_2way, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for ivreghdfe_2way_cluster: {e:?}"));
}

#[test]
fn iv_newey_west_hac_ac_and_dkraay_on_time_declared_data() {
    // 1. Single time series (`tsset t`) Newey-West HAC (`robust bw(2)`) for `ivreg2`.
    let script_ts = r#"
clear all
set obs 30
gen int t = _n
tsset t
gen double x1 = mod(5 * _n, 7) + 0.1 * _n
gen double z1 = mod(3 * _n, 11) + 0.2 * _n
gen double z2 = mod(7 * _n, 13) - 0.1 * _n
gen double xe = 0.6 * z1 + 0.5 * z2 + 0.1 * mod(_n, 5)
gen double y = 1.0 + 1.5 * xe - 0.4 * x1 + 0.3 * mod(11 * _n, 9)
ivreg2 y x1 (xe = z1 z2), robust bw(2)
* @OBSERVE
"#;
    let mut req_ts: Vec<String> = IVREG2_BASE_SCALARS
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    req_ts.extend([
        "e(bw)".to_string(),
        "e(rkf)".to_string(),
        "e(jp)".to_string(),
    ]);
    let case_ts = DiffCase::new("ivreg2_tsset_newey_west_hac_bw2", script_ts)
        .require_addons(["ivreg2", "ranktest"])
        .require_scalars(req_ts)
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_ts, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for ivreg2_tsset_newey_west_hac_bw2: {e:?}"));

    // 2. Panel (`xtset firm year`): Newey-West HAC (`robust bw(2)`), AC (`bw(2)`),
    //    Parzen HAC (`robust bw(2) kernel(parzen)`), and Driscoll-Kraay (`dkraay(2)`)
    //    for both `ivreg2` and `ivreghdfe`.
    let panel_ivreg2_specs: &[(&str, &str, &[&str])] = &[
        (
            "ivreg2_xtset_hac_bw2",
            "ivreg2 y x1 (x_endog = z1 z2), robust bw(2)",
            &["e(bw)", "e(rkf)", "e(jp)"],
        ),
        (
            "ivreg2_xtset_ac_bw2",
            "ivreg2 y x1 (x_endog = z1 z2), bw(2)",
            &["e(bw)", "e(rkf)", "e(jp)", "e(sargan)", "e(sarganp)"],
        ),
        (
            "ivreg2_xtset_dkraay_bw2",
            "ivreg2 y x1 (x_endog = z1 z2), dkraay(2)",
            &["e(bw)", "e(N_clust)", "e(rkf)", "e(jp)"],
        ),
    ];
    for &(case_id, cmd, extra) in panel_ivreg2_specs {
        let script = format!("{}\n{}\n* @OBSERVE\n", iv_panel_preamble(), cmd);
        let mut req: Vec<String> = IVREG2_BASE_SCALARS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        req.extend(extra.iter().map(|s| (*s).to_string()));
        let case = DiffCase::new(case_id, script)
            .require_addons(["ivreg2", "ranktest"])
            .require_scalars(req)
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(1e-5, 1e-5);
        run_case_from_env(&case, &GoldenStore::workspace_default())
            .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
    }

    let panel_ivreghdfe_specs: &[(&str, &str, &[&str])] = &[
        (
            "ivreghdfe_xtset_hac_bw2",
            "ivreghdfe y x1 (x_endog = z1 z2), absorb(firm year) robust bw(2)",
            &["e(bw)", "e(rkf)", "e(jp)"],
        ),
        (
            "ivreghdfe_xtset_hac_parzen_bw2",
            "ivreghdfe y x1 (x_endog = z1 z2), absorb(firm) robust bw(2) kernel(parzen)",
            &["e(bw)", "e(rkf)", "e(jp)"],
        ),
        (
            "ivreghdfe_xtset_dkraay_bw2",
            "ivreghdfe y x1 (x_endog = z1 z2), absorb(firm year) dkraay(2)",
            &["e(bw)", "e(N_clust)", "e(rkf)", "e(jp)"],
        ),
    ];
    for &(case_id, cmd, extra) in panel_ivreghdfe_specs {
        let script = format!("{}\n{}\n* @OBSERVE\n", iv_panel_preamble(), cmd);
        let mut req: Vec<String> = IVREGHDFE_BASE_SCALARS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        req.extend(extra.iter().map(|s| (*s).to_string()));
        let case = DiffCase::new(case_id, script)
            .require_addons(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"])
            .require_scalars(req)
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(1e-5, 1e-5);
        run_case_from_env(&case, &GoldenStore::workspace_default())
            .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
    }
}

#[test]
fn iv_factors_weights_savefe_and_predict() {
    // 1. `ivreg2` with factor variable + `predict` (`xb`, `residuals`).
    let script_ivreg2_fac = format!(
        "{}\nivreg2 y x1 i.sector (x_endog = z1 z2)\npredict p_def\npredict p_xb, xb\npredict p_res, residuals\n* @OBSERVE\n",
        iv_panel_preamble()
    );
    let case_fac = DiffCase::new("ivreg2_factors_and_predict", script_ivreg2_fac)
        .require_addons(["ivreg2", "ranktest"])
        .require_scalars(IVREG2_BASE_SCALARS.iter().chain(["e(jp)"].iter()).copied())
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_fac, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for ivreg2_factors_and_predict: {e:?}"));

    // 2. `ivreg2` weights (`[fw]`, `[aw]`, `[pw]`).
    let weight_specs: &[(&str, &str, &[&str])] = &[
        (
            "ivreg2_fweight",
            "ivreg2 y x1 (x_endog = z1 z2) [fw=fw]",
            &["e(jp)", "e(sargan)"],
        ),
        (
            "ivreg2_aweight",
            "ivreg2 y x1 (x_endog = z1 z2) [aw=aw]",
            &["e(jp)", "e(sargan)"],
        ),
        (
            "ivreg2_pweight",
            "ivreg2 y x1 (x_endog = z1 z2) [pw=aw]",
            &["e(rkf)", "e(jp)"],
        ),
    ];
    for &(case_id, cmd, extra) in weight_specs {
        let script = format!("{}\n{}\n* @OBSERVE\n", iv_panel_preamble(), cmd);
        let mut req: Vec<String> = IVREG2_BASE_SCALARS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        req.extend(extra.iter().map(|s| (*s).to_string()));
        let case = DiffCase::new(case_id, script)
            .require_addons(["ivreg2", "ranktest"])
            .require_scalars(req)
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(1e-5, 1e-5);
        run_case_from_env(&case, &GoldenStore::workspace_default())
            .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
    }

    // 3a. `ivreghdfe` 1-way named `absorb(fe1=firm)` + `resid` + `predict` (uniquely identified FE).
    let script_ivreghdfe_1way_fe = format!(
        "{}\nivreghdfe y x1 i.sector (x_endog = z1 z2), absorb(fe1=firm) resid\nsort id\npredict p_xb, xb\npredict p_d, d\npredict p_xbd, xbd\npredict p_res, residuals\n* @OBSERVE\n",
        iv_panel_preamble()
    );
    let case_1way_fe = DiffCase::new("ivreghdfe_1way_named_fe_predict", script_ivreghdfe_1way_fe)
        .require_addons(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"])
        .require_scalars(
            IVREGHDFE_BASE_SCALARS
                .iter()
                .chain(["e(jp)"].iter())
                .copied(),
        )
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_1way_fe, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for ivreghdfe_1way_named_fe_predict: {e:?}"));

    // 3b. `ivreghdfe` 2-way with factor variables, `[aw]` weights, `savefe` + `resid` + `predict`
    // (`xb`, `d`, `xbd`, `residuals`) after `sort`. Individual 2-way FEs are identified only up to
    // a gauge constant `c` (`__hdfe1__ + c`, `__hdfe2__ - c`), so verify their uniquely identified
    // sum `fe_sum = __hdfe1__ + __hdfe2__` plus `p_xb`, `p_d`, `p_xbd`, `p_res`.
    let script_ivreghdfe_pred = format!(
        "{}\nivreghdfe y x1 i.sector (x_endog = z1 z2) [aw=aw], absorb(firm year, savefe) resid\ngen double fe_sum = __hdfe1__ + __hdfe2__\ndrop __hdfe1__ __hdfe2__\nsort id\npredict p_xb, xb\npredict p_d, d\npredict p_xbd, xbd\npredict p_res, residuals\n* @OBSERVE\n",
        iv_panel_preamble()
    );
    let case_pred = DiffCase::new("ivreghdfe_factors_aw_savefe_predict", script_ivreghdfe_pred)
        .require_addons(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"])
        .require_scalars(
            IVREGHDFE_BASE_SCALARS
                .iter()
                .chain(["e(jp)"].iter())
                .copied(),
        )
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_pred, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for ivreghdfe_factors_aw_savefe_predict: {e:?}"));

    // 4. `ivreghdfe` without `resid` rejects `predict ..., residuals` with `_rc = 9`.
    let script_no_resid = format!(
        "{}\nivreghdfe y x1 (x_endog = z1 z2), absorb(firm year)\ncapture predict p_res, residuals\nscalar rc_res = _rc\n* @OBSERVE\n",
        iv_panel_preamble()
    );
    let case_no_resid = DiffCase::new("ivreghdfe_predict_requires_resid", script_no_resid)
        .require_addons(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"])
        .require_scalars([scalar_key::scalar("rc_res")])
        .tolerances(1e-6, 1e-6);
    run_case_from_env(&case_no_resid, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for ivreghdfe_predict_requires_resid: {e:?}"));
}

#[test]
fn iv_reclassified_endog_and_repeat_hdfe_match_stata() {
    // 1. Endogenous regressor perfectly explained by excluded instrument (`xe = z`):
    //    Stata `ivreg2` reclassifies `xe` to exogenous (`endog_ct = 0`, `inexog_ct = 2`,
    //    `exexog_ct = 1`) and omits `widstat` / `cdf` / `idstat`.
    let script_reclass = r#"
clear
set obs 40
gen byte g = mod(_n-1,5)+1
gen double x = mod(7*_n,11)
gen double z = mod(3*_n,13)
gen double z2 = mod(5*_n,17)
gen double xe = z
gen double y = 1.5 + 2*xe - .8*x + .5*g + .2*mod(11*_n,7)
ivreg2 y x (xe = z z2)
scalar has_wid = !missing(e(widstat))
scalar has_cdf = !missing(e(cdf))
scalar has_id = !missing(e(idstat))
* @OBSERVE
"#;
    let case_reclass = DiffCase::new("ivreg2_perfect_endog_reclassified", script_reclass)
        .require_addons(["ivreg2", "ranktest"])
        .require_scalars([
            "e(N)",
            "e(endog_ct)",
            "e(inexog_ct)",
            "e(exexog_ct)",
            "e(sargan)",
            "e(sarganp)",
            "scalar(has_wid)",
            "scalar(has_cdf)",
            "scalar(has_id)",
        ])
        .require_matrices(["e(b)", "e(V)"])
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_reclass, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for ivreg2_perfect_endog_reclassified: {e:?}"));

    // 2. Partial reclassification (`xe = z` + genuine `xe2`): `endog_ct = 1`, `inexog_ct = 2`, `exexog_ct = 1`.
    let script_partial = r#"
clear
set obs 40
gen byte g = mod(_n-1,5)+1
gen double x = mod(7*_n,11)
gen double z = mod(3*_n,13)
gen double z2 = mod(5*_n,17)
gen double xe = z
gen double xe2 = .7*z + .4*z2 + .2*x + .1*mod(_n,4)
gen double y = 1.5 + 2*xe + 1.2*xe2 - .8*x + .5*g + .2*mod(11*_n,7)
ivreg2 y x (xe xe2 = z z2)
* @OBSERVE
"#;
    let case_partial = DiffCase::new("ivreg2_partial_endog_reclassified", script_partial)
        .require_addons(["ivreg2", "ranktest"])
        .require_scalars([
            "e(N)",
            "e(endog_ct)",
            "e(inexog_ct)",
            "e(exexog_ct)",
            "e(widstat)",
            "e(cdf)",
            "e(idstat)",
            "e(sargan)",
        ])
        .require_matrices(["e(b)", "e(V)"])
        .tolerances(1e-4, 1e-4);
    run_case_from_env(&case_partial, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for ivreg2_partial_endog_reclassified: {e:?}"));

    // 3. Repeat `ivreghdfe` with auto `savefe`/`resid`, deleted `_reghdfe_resid` -> 111, and refit e() preservation.
    let script_repeat = format!(
        r#"{}
regress y x1
capture ivreg2 y typo (x_endog = z1)
scalar rc_iv_unk = _rc
capture predict double _p1
scalar rc_p1 = _rc
capture ivreghdfe y typo (x_endog = z1), absorb(firm)
scalar rc_ivhd_unk = _rc
capture predict double _p2
scalar rc_p2 = _rc

ivreghdfe y x1 (x_endog = z1 z2), absorb(firm, savefe) resid
capture ivreghdfe y x1 (x_endog = z1 z2), absorb(firm, savefe) resid
scalar rc_repeat_auto = _rc
drop _reghdfe_resid
capture predict double p_res, residuals
scalar rc_drop_res = _rc
* @OBSERVE
"#,
        iv_panel_preamble()
    );
    let case_repeat = DiffCase::new("ivreghdfe_repeat_and_deleted_resid", script_repeat)
        .require_addons(["ivreghdfe", "reghdfe", "ftools", "ivreg2", "ranktest"])
        .require_scalars([
            "scalar(rc_iv_unk)",
            "scalar(rc_p1)",
            "scalar(rc_ivhd_unk)",
            "scalar(rc_p2)",
            "scalar(rc_repeat_auto)",
            "scalar(rc_drop_res)",
        ]);
    run_case_from_env(&case_repeat, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for ivreghdfe_repeat_and_deleted_resid: {e:?}"));
}

const LAG_DATA: &str = "clear all\nset linesize 80\nset seed 11\nquietly set obs 120\n\
    generate g = ceil(_n / 10)\nbysort g: generate t = _n\ngenerate s = _n\n\
    generate k = mod(_n, 7)\n\
    foreach v in z z2 w x y {\ngenerate double `v' = rnormal()\n}\n\
    quietly replace x = x + z + .5 * z2 + .4 * y\n\
    quietly replace y = y + .6 * y[_n-1] if _n > 1\nquietly replace y = y + x + w\n\
    quietly xtset g t\nquietly save lags\n";

#[track_caller]
fn check_lags(name: &str, body: &str) {
    let show = format!("program show\n{body}end\n");
    let case = DiffCase::new(name, format!("{LAG_DATA}run show.do\nshow\n* @OBSERVE\n"))
        .with_input_file("show.do", show.into_bytes())
        .require_addons(["ivreg2", "ranktest", "ivreghdfe", "reghdfe", "ftools"])
        .compare_stdout(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{name} failed: {e}"));
}

/// Rows without a panel stay in the sample, and with `bw()` alone also those without a time.
#[test]
fn ivreg2_lags_with_missing_panels_parity() {
    let changes = [
        "replace g = . in 3/10",
        "replace g = cond(_n < 21, .a, .b) in 11/30",
        "replace g = . in 11/20\nreplace t = . in 15",
        "replace g = . in 11/25",
        "generate g2 = g\ndrop g",
        "generate g2 = string(g)\ndrop g",
        "drop if g > 1\nreplace t = _n\ntsset t",
        "replace t = . in 15",
        "replace t = t + (g == 2)\nreplace t = . in 15",
        "replace t = 21915 + 30 * t",
    ];
    let options = [
        "dkraay(3)",
        "bw(3)",
        "bw(3) robust gmm2s",
        "cluster(t) bw(3)",
        "bw(3) kernel(qs) robust",
    ];
    let mut body = String::new();
    for change in changes {
        body += &format!(
            "use lags, clear\nquietly {}\n",
            change.replace('\n', "\nquietly ")
        );
        for option in options {
            body += &format!(
                "capture ivreg2 y w (x = z z2), {option}\ndisplay _rc\n\
                 if !_rc display e(N) %10.5f _se[x] %10.4f e(widstat) %9.4f e(j)\n"
            );
        }
        for option in ["k) dkraay(2)", "k) bw(2)", "g) bw(2) robust", "k#g) bw(2)"] {
            body += &format!(
                "capture ivreghdfe y (x = z z2), absorb({option}\ndisplay _rc\n\
                 if !_rc display e(N) %10.5f _se[x] %10.4f e(widstat)\n"
            );
        }
        for option in [
            "bw(3)",
            "bw(3) robust",
            "bw(3) cluster(t)",
            "bw(150) robust",
            "bw(9) kernel(qs) robust",
        ] {
            body += &format!(
                "capture ranktest (x) (z z2), partial(w) {option}\ndisplay _rc\n\
                 if !_rc display r(N) %10.4f r(chi2)\n"
            );
        }
    }
    body += "use lags, clear\nquietly replace k = 900 + _n in 15/16\nquietly replace t = . in 15/16\n\
             capture ivreghdfe y (x = z z2), absorb(k) bw(2) robust\ndisplay _rc\n\
             display e(N) %10.5f _se[x] %10.4f e(widstat)\n\
             quietly keep if g == 1 | k > 900\nquietly tsset t\n\
             capture ivreghdfe y (x = z z2), absorb(k) bw(auto) robust\ndisplay _rc\n\
             display e(N) \" \" e(bw) %10.5f _se[x] %10.4f e(widstat)\n";
    check_lags("ivreg2_lags_with_missing_panels", &body);
}

/// The instruments that select the bandwidth are added up without the constant.
#[test]
fn ivreg2_automatic_bandwidth_parity() {
    let models = [
        "ivreg2 y w (x = z z2), ",
        "ivreg2 y (x = z), ",
        "ivreg2 y x w, ",
        "ivreg2 y w (x = z), noconstant ",
        "ivreghdfe y w (x = z z2), noabsorb ",
    ];
    let mut body = String::from("quietly tsset s\n");
    for model in models {
        for kernel in ["", "kernel(qs)", "kernel(parzen) robust"] {
            for rows in [24, 60, 120] {
                let call = model.replacen(", ", &format!(" if s <= {rows}, "), 1);
                body += &format!(
                    "capture {call}bw(auto) {kernel}\ndisplay _rc\n\
                     if !_rc display e(N) \" \" e(bw) %10.5f _se[x]\n"
                );
            }
        }
    }
    check_lags("ivreg2_automatic_bandwidth", &body);
}

/// Which of the rows with the same missing time are neighbours depends on how Stata breaks ties.
#[test]
fn ivreg2_lags_among_missing_times_are_refused() {
    let data = "set obs 40\ngenerate g = ceil(_n / 20)\nbysort g: generate t = _n\n\
        generate x = rnormal()\ngenerate z = x + rnormal()\ngenerate y = x + rnormal()\n\
        xtset g t\n";
    let commands = [
        "ivreg2 y (x = z), bw(2)",
        "ivreghdfe y (x = z), absorb(g) bw(2) robust",
        "ranktest (x) (z), bw(2)",
        "ivreg2 y (x = z) if _n != 7, bw(2)",
    ];
    for command in commands {
        for (missing, rc) in [
            ("replace t = . in 7/8", 199),
            (
                "replace t = . in 7\nreplace t = .a in 8\nreplace t = . in 33",
                0,
            ),
        ] {
            let mut session = rustata_kernel::session::StataSession::new(".");
            let script = format!("{data}{missing}\ncapture {command}\nscalar code = _rc\n");
            session.run_script(&script).expect("the script runs");
            session
                .eval(&format!("assert code == {rc}"))
                .unwrap_or_else(|e| panic!("`{command}` after `{missing}`: {e}"));
        }
    }
}
