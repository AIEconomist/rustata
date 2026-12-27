use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, scalar_key};

const OLS_REQUIRED_SCALARS: &[&str] = &[
    "e(N)", "e(df_m)", "e(df_r)", "e(rank)", "e(r2)", "e(r2_a)", "e(F)", "e(rmse)", "e(rss)",
    "e(mss)",
];

fn fixture_preamble() -> &'static str {
    r#"
clear all
set obs 20
gen double x1 = _n + 0.5
gen double x2 = mod(_n, 5) * 1.3 - 2.0
gen byte g = mod(_n - 1, 4) + 1
gen byte h = mod(floor((_n - 1) / 4), 2) + 1
gen str4 cstr = "c" + cond(g == 1, "1", cond(g == 2, "2", cond(g == 3, "3", "4")))
gen double aw = 1.0 + mod(_n, 3) * 0.5
gen int fw = 1 + mod(_n, 3)
gen double y = 2.5 + 1.7*x1 - 0.8*x2 + 1.4*(g==2) - 0.6*(g==3) + 0.5*(g==4) + 0.3*(g==2)*x1 + 0.25*mod(_n*7, 11)
"#
}

#[test]
fn regress_vce_ols_robust_cluster_hc2_and_hc3() {
    let specs: &[(&str, &str, bool)] = &[
        ("regress_vce_ols", "regress y x1 x2", false),
        ("regress_vce_robust", "regress y x1 x2, vce(robust)", false),
        (
            "regress_vce_cluster_num",
            "regress y x1 x2, vce(cluster g)",
            true,
        ),
        (
            "regress_vce_cluster_str",
            "regress y x1 x2, cluster(cstr)",
            true,
        ),
        ("regress_vce_hc2", "regress y x1 x2, vce(hc2)", false),
        ("regress_vce_hc3", "regress y x1 x2, vce(hc3)", false),
    ];

    for &(case_id, cmd, has_clust) in specs {
        let script = format!("{}\n{}\n* @OBSERVE\n", fixture_preamble(), cmd);
        let mut req_scalars: Vec<String> = OLS_REQUIRED_SCALARS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        if has_clust {
            req_scalars.push(scalar_key::e("N_clust"));
        }
        let case = DiffCase::new(case_id, script)
            .require_scalars(req_scalars)
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(1e-6, 1e-6);

        run_case_from_env(&case, &GoldenStore::workspace_default())
            .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
    }
}

#[test]
fn regress_through_origin_noconstant_exact_uncentered() {
    // Explicit verification case: x=(1,2,3), y=(3,6,6) -> b = 33/14 = 2.357142857142857
    let script_exact = r#"
clear all
set obs 3
gen double x = _n
gen double y = cond(_n == 1, 3, 6)
regress y x, noconstant
* @OBSERVE
"#;
    let case_exact = DiffCase::new("regress_noconstant_exact_33_over_14", script_exact)
        .require_scalars(OLS_REQUIRED_SCALARS.iter().copied())
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .tolerances(1e-9, 1e-9);
    run_case_from_env(&case_exact, &GoldenStore::workspace_default())
        .expect("through-origin exact 33/14 must match Stata/SE 19.5");

    // Multi-regressor through-origin with vce(robust).
    let script_rob = format!(
        "{}\nregress y x1 x2, noconstant vce(robust)\n* @OBSERVE\n",
        fixture_preamble()
    );
    let case_rob = DiffCase::new("regress_noconstant_robust", script_rob)
        .require_scalars(OLS_REQUIRED_SCALARS.iter().copied())
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .tolerances(1e-6, 1e-6);
    run_case_from_env(&case_rob, &GoldenStore::workspace_default())
        .expect("through-origin robust must match Stata/SE 19.5");
}

#[test]
fn regress_factor_variables_collinearity_duplicates_and_if_in() {
    let script_fv = format!(
        "{}\nregress y ib2.g##c.x1 i.h#c.x2 if _n > 2 in 1/18\n* @OBSERVE\n",
        fixture_preamble()
    );
    let case_fv = DiffCase::new("regress_factor_vars_if_in", script_fv)
        .require_scalars(OLS_REQUIRED_SCALARS.iter().copied())
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .tolerances(1e-6, 1e-6);
    run_case_from_env(&case_fv, &GoldenStore::workspace_default())
        .expect("factor variables + if/in must match Stata/SE 19.5");

    // Duplicate predictor (`x1 x1`), exact linear combination (`x3 = x1 + x2`), and constant column (`x_const = 5`).
    let script_coll = format!(
        r#"{}
gen double x3 = x1 + x2
gen double x_const = 5
regress y x1 x1 x2 x3 x_const
* @OBSERVE
"#,
        fixture_preamble()
    );
    let case_coll = DiffCase::new("regress_collinear_and_duplicate", script_coll)
        .require_scalars(OLS_REQUIRED_SCALARS.iter().copied())
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .tolerances(1e-6, 1e-6);
    run_case_from_env(&case_coll, &GoldenStore::workspace_default())
        .expect("collinear and duplicate predictors must match Stata/SE 19.5");
}

#[test]
fn regress_weights_fw_aw_pw_and_zero_weight_exclusion() {
    let specs: &[(&str, &str, bool)] = &[
        ("regress_fw_ols", "regress y x1 x2 [fw=fw]", false),
        (
            "regress_fw_robust",
            "regress y x1 x2 [fw=fw], vce(robust)",
            false,
        ),
        (
            "regress_fw_cluster",
            "regress y x1 x2 [fw=fw], vce(cluster g)",
            true,
        ),
        ("regress_aw_ols", "regress y x1 x2 [aw=aw]", false),
        (
            "regress_aw_robust",
            "regress y x1 x2 [aw=aw], vce(robust)",
            false,
        ),
        (
            "regress_pw_default_robust",
            "regress y x1 x2 [pw=aw]",
            false,
        ),
        (
            "regress_pw_cluster",
            "regress y x1 x2 [pw=aw], vce(cluster g)",
            true,
        ),
    ];

    for &(case_id, cmd, has_clust) in specs {
        let script = format!(
            "{}\nreplace aw = 0 in 1\nreplace fw = 0 in 1\n{}\n* @OBSERVE\n",
            fixture_preamble(),
            cmd
        );
        let mut req_scalars: Vec<String> = OLS_REQUIRED_SCALARS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        if has_clust {
            req_scalars.push(scalar_key::e("N_clust"));
        }
        let case = DiffCase::new(case_id, script)
            .require_scalars(req_scalars)
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(1e-6, 1e-6);
        run_case_from_env(&case, &GoldenStore::workspace_default())
            .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
    }
}

#[test]
fn regress_predict_xb_and_residuals_out_of_sample_and_after_sort_and_drop() {
    let script = format!(
        r#"{}
replace y = . in 20
regress y i.g##c.x1 x2 if _n <= 14

* Sort in reverse order and drop two rows (one in-sample, one out-of-sample), then predict!
gen double rev_order = -_n
sort rev_order
drop if rev_order == -3 | rev_order == -16

predict p_default
predict double p_xb_all, xb
predict double p_xb_es if e(sample), xb
predict double p_res_all, residuals
predict double p_res_es if e(sample), residuals
* @OBSERVE
"#,
        fixture_preamble()
    );

    let case = DiffCase::new("regress_predict_after_sort_drop", script)
        .require_scalars(OLS_REQUIRED_SCALARS.iter().copied())
        .require_matrices(["e(b)", "e(V)"])
        .compare_dataset(true)
        .require_sample(true)
        .tolerances(1e-6, 1e-6);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("predict xb and residuals after sort/drop must match Stata/SE 19.5");
}

#[test]
fn regress_milestone3_audit_edge_cases_match_stata() {
    let base = r#"
clear all
set obs 12
gen double x = _n
gen double z = mod(_n, 3)
gen double y = x + mod(_n * 5, 7)
gen double one = 1
gen byte two = mod(_n, 2)
gen double w = 1 + two
gen byte singleton = (_n == 1)
gen byte zero = 0
"#;

    // 1. Shift-invariant `bigx = x + 1e12` & near-collinear `xx = x + 1e-6 * two` & scaled `zs = 1e7 * z`.
    let linear_cases: &[(&str, &str, &[&str])] = &[
        (
            "regress_m3_bigx_shift_invariant",
            "gen double bigx = x + 1e12\nregress y bigx",
            OLS_REQUIRED_SCALARS,
        ),
        (
            "regress_m3_near_collinear_xx",
            "gen double xx = x + 0.000001 * two\nregress y x xx",
            OLS_REQUIRED_SCALARS,
        ),
        (
            "regress_m3_scaled_robust_f",
            "gen double zs = 1e7 * z\nregress y x zs, vce(robust)",
            OLS_REQUIRED_SCALARS,
        ),
        (
            "regress_m3_cluster_rank_deficient_g2",
            "regress y x, vce(cluster two)",
            &[
                "e(N)",
                "e(df_m)",
                "e(df_r)",
                "e(rank)",
                "e(F)",
                "e(N_clust)",
            ],
        ),
        (
            "regress_m3_cluster_single_g1",
            "regress y x, vce(cluster one)",
            &[
                "e(N)",
                "e(df_m)",
                "e(df_r)",
                "e(rank)",
                "e(F)",
                "e(N_clust)",
            ],
        ),
        (
            "regress_m3_hc2_singleton",
            "regress y x singleton, vce(hc2)",
            &["e(N)", "e(df_m)", "e(df_r)", "e(rank)", "e(F)"],
        ),
        (
            "regress_m3_fw_hc2",
            "regress y x [fw=w], vce(hc2)",
            OLS_REQUIRED_SCALARS,
        ),
        (
            "regress_m3_fw_hc3",
            "regress y x [fw=w], vce(hc3)",
            OLS_REQUIRED_SCALARS,
        ),
        (
            "regress_m3_pw_hc2",
            "regress y x [pw=w], vce(hc2)",
            OLS_REQUIRED_SCALARS,
        ),
        (
            "regress_m3_attached_fw",
            "regress y x[fw=w]",
            OLS_REQUIRED_SCALARS,
        ),
        (
            "regress_m3_exact_fit_zero_rss",
            "regress x x",
            &[
                "e(N)", "e(df_m)", "e(df_r)", "e(rank)", "e(F)", "e(r2)", "e(rss)", "e(rmse)",
            ],
        ),
        (
            "regress_m3_zero_nocons_rank0",
            "regress y zero, noconstant",
            &[
                "e(N)", "e(df_m)", "e(df_r)", "e(rank)", "e(F)", "e(r2)", "e(rss)", "e(rmse)",
            ],
        ),
        (
            "regress_m3_intercept_only",
            "regress y",
            &[
                "e(N)", "e(df_m)", "e(df_r)", "e(rank)", "e(F)", "e(r2)", "e(r2_a)", "e(rss)",
            ],
        ),
        (
            "regress_m3_constant_depvar",
            "regress one x",
            &[
                "e(N)", "e(df_m)", "e(df_r)", "e(rank)", "e(F)", "e(r2)", "e(r2_a)", "e(rss)",
            ],
        ),
        (
            "regress_m3_saturated_in_1_2",
            "regress y x in 1/2",
            &[
                "e(N)", "e(df_m)", "e(df_r)", "e(rank)", "e(F)", "e(r2)", "e(r2_a)", "e(rss)",
            ],
        ),
        (
            "regress_m3_factor_ox_x",
            "regress y o.x x",
            OLS_REQUIRED_SCALARS,
        ),
        (
            "regress_m3_factor_1z_iz",
            "regress y 1.z i.z",
            OLS_REQUIRED_SCALARS,
        ),
        (
            "regress_m3_factor_iz_cx_then_x",
            "regress y i.z#c.x x",
            OLS_REQUIRED_SCALARS,
        ),
        (
            "regress_m3_ibfreq_aw",
            "replace w = 100 in 1\nregress y ib(freq).z [aw=w]",
            OLS_REQUIRED_SCALARS,
        ),
        (
            "regress_m3_ibfreq_pw",
            "replace w = 100 in 1\nregress y ib(freq).z [pw=w]",
            OLS_REQUIRED_SCALARS,
        ),
    ];

    for &(case_id, body, req_scalars) in linear_cases {
        let script = format!("{base}\n{body}\n* @OBSERVE\n");
        let tol = if case_id == "regress_m3_bigx_shift_invariant" {
            // `x + 1e12` loses ~5 digits in Stata's uncentered residual accumulation (`1.2e-5`
            // relative drift); Rustata's centered QR matches exact analytical RSS to 15 digits.
            1e-4
        } else {
            1e-5
        };
        let case = DiffCase::new(case_id, script)
            .require_scalars(req_scalars.iter().copied())
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(tol, tol);
        run_case_from_env(&case, &GoldenStore::workspace_default())
            .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
    }

    // Failed refit clears prior estimates -> `predict` returns 301; `predict, pr` / `mu` -> 198;
    // out-of-sample negative & fractional factor values predict base intercept cleanly.
    let script_misc = format!(
        r#"{base}
regress y x
capture predict p_pr, pr
scalar rc_pr = _rc
capture predict p_mu, mu
scalar rc_mu = _rc
capture regress y x if 0
scalar rc_refit = _rc
capture predict p_stale
scalar rc_stale = _rc
capture regress y in 1
scalar rc_n1 = _rc
regress y i.z if _n <= 10
replace z = -1 in 11
replace z = 1.5 in 12
predict double p_oos, xb
* @OBSERVE
"#
    );
    let case_misc = DiffCase::new("regress_m3_error_codes_and_oos_factor_predict", script_misc)
        .require_scalars([
            scalar_key::scalar("rc_pr"),
            scalar_key::scalar("rc_mu"),
            scalar_key::scalar("rc_refit"),
            scalar_key::scalar("rc_stale"),
            scalar_key::scalar("rc_n1"),
        ])
        .compare_dataset(true)
        .tolerances(1e-6, 1e-6);
    run_case_from_env(&case_misc, &GoldenStore::workspace_default())
        .expect("regress error codes and out-of-sample factor predict must match Stata/SE 19.5");
}

#[test]
fn aie164_streaming_gram_tsqr_and_estimators_live_parity() {
    // N = 500 >= GRAM_MIN_ROWS_FAST_PATH (256) so well-conditioned designs execute the streaming
    // Gram fast path while ill-conditioned designs (`kappa > 1e5`) automatically trigger Chunked
    // TSQR fallback. Verified live against StataNow/SE 19.5 across regress (ols/robust/cluster/
    // hc2/hc3/weights/noconstant/beta/shifted/ill-conditioned), logit/poisson (`1e5 + _n` vs
    // `1e7 + _n` boundary), areg, xtreg (`x + 1e8` within steps), rreg, and ivregress.
    let setup = r#"
clear all
set obs 500
gen long g = mod(_n - 1, 25) + 1
gen int t = floor((_n - 1) / 25) + 1
gen double x1 = sin(_n * 0.13) + 0.25 * cos(_n * 0.07)
gen double x2 = cos(_n * 0.17) - 0.15 * sin(_n * 0.09)
gen double x3 = mod(_n * 37, 97) / 97.0 - 0.5
gen double x_shift = x1 + 1e12
gen double x_ill = x1 + 1e-3 * x3
gen double x_keep_bd = 1e5 + _n
gen double x_drop_bd = 1e7 + _n
gen double w = 1 + mod(_n, 5)
gen double y = 1.5 + 2.2 * x1 - 0.8 * x2 + 0.6 * x3 + 0.3 * sin(g) + 0.4 * cos(_n * 0.23)
gen double y_ill = 2.0 + 3.0 * x1 - 1.5 * x_ill + 0.05 * sin(_n * 0.31)
gen byte ybin = (0.2 + 0.9 * x1 - 0.7 * x2 + 0.4 * sin(_n * 0.19)) > 0
gen int ycnt = floor(exp(0.4 + 0.4 * x1 - 0.3 * x2) + 0.5 + 0.3 * abs(sin(_n * 0.27)))
gen double z1 = sin(_n * 0.29) + 0.4 * x2
gen double x_endog = 0.7 * z1 + 0.5 * x1 + 0.3 * cos(_n * 0.37)
gen double y_iv = 1.0 + 1.4 * x_endog - 0.6 * x1 + 0.25 * sin(_n * 0.41)
gen double x_xt = (mod(_n, 3) - 1) * 2^-20 + 1e8
gen double y_xt = 0.5 * g + 2.0 * (mod(_n, 3) - 1) + 0.2 * sin(_n * 0.11)
"#;

    let cases: &[(&str, &str, f64)] = &[
        (
            "aie164_regress_500_gram_ols_beta",
            "regress y x1 x2 x3, beta",
            1e-11,
        ),
        (
            "aie164_regress_500_gram_cluster_aw",
            "regress y x1 x2 x3 [aw=w], vce(cluster g)",
            1e-11,
        ),
        (
            "aie164_regress_500_gram_hc3",
            "regress y x1 x2 x3, vce(hc3)",
            1e-11,
        ),
        (
            "aie164_regress_500_gram_noconstant_pw",
            "regress y x1 x2 x3 [pw=w], noconstant",
            1e-11,
        ),
        (
            "aie164_regress_500_shifted_1e12",
            "regress y x_shift x2 x3",
            1e-4,
        ),
        (
            "aie164_regress_500_tsqr_ill_cond",
            "regress y_ill x1 x_ill",
            1e-7,
        ),
        (
            "aie164_logit_500_collinear_boundary",
            "logit ybin x1 x_keep_bd x_drop_bd",
            1e-7,
        ),
        (
            "aie164_poisson_500_collinear_boundary",
            "poisson ycnt x1 x_keep_bd x_drop_bd",
            1e-7,
        ),
        (
            "aie164_areg_500_robust",
            "areg y x1 x2 x3, absorb(g) vce(robust)",
            1e-11,
        ),
        (
            "aie164_xtreg_500_shift_1e8",
            "xtset g t\nxtreg y_xt x_xt x2, fe",
            1e-6,
        ),
        ("aie164_rreg_500_gram", "rreg y x1 x2 x3", 1e-6),
        (
            "aie164_ivregress_500_gram",
            "ivregress 2sls y_iv x1 (x_endog = z1), vce(robust)",
            1e-11,
        ),
    ];

    for &(case_id, body, tol) in cases {
        let script = format!("{setup}\n{body}\n* @OBSERVE\n");
        let case = DiffCase::new(case_id, script)
            .require_scalars(["e(N)", "e(rank)"])
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(tol, tol);
        run_case_from_env(&case, &GoldenStore::workspace_default())
            .unwrap_or_else(|e| panic!("AIE-164 parity failed for {case_id}: {e:?}"));
    }
}

#[test]
fn aie164_m2_review_regressions_live_parity() {
    let store = GoldenStore::workspace_default();

    // 1. Extreme regressor scale omission (`1e153`/`1e154`/`1e200` and `1e-162`/`1e-200`,
    //    with and without `noconstant`) matching Stata's cross-product overflow/underflow.
    let scale_setup = r#"
clear all
set obs 2000
gen double x1 = mod(_n * 73, 997) / 997.0
gen double x3 = mod(_n * 137, 991) / 991.0
gen double y = 1.5 + 2.0 * x1 - 0.8 * x3 + 0.3 * sin(_n * 0.05)
"#;
    let scale_cases: &[(&str, &str)] = &[
        (
            "aie164_scale_1e153_cons",
            "gen double xb = x1 * 1e153\nregress y xb x3",
        ),
        (
            "aie164_scale_1e154_cons",
            "gen double xb = x1 * 1e154\nregress y xb x3",
        ),
        (
            "aie164_scale_1e153_nocons",
            "gen double xb = x1 * 1e153\nregress y xb x3, noconstant",
        ),
        (
            "aie164_scale_1e200_cons",
            "gen double xb = x1 * 1e200\nregress y xb x3",
        ),
        (
            "aie164_scale_1e_m162_cons",
            "gen double xb = x1 * 1e-162\nregress y xb x3",
        ),
        (
            "aie164_scale_1e_m200_nocons",
            "gen double xb = x1 * 1e-200\nregress y xb x3, noconstant",
        ),
    ];
    for &(case_id, body) in scale_cases {
        let script = format!("{scale_setup}\n{body}\n* @OBSERVE\n");
        let case = DiffCase::new(case_id, script)
            .require_scalars(["e(N)", "e(rank)", "e(rss)"])
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(1e-10, 1e-10);
        run_case_from_env(&case, &store)
            .unwrap_or_else(|e| panic!("scale parity failed for {case_id}: {e:?}"));
    }

    // 2. Weighted OLS with extreme tiny-weight outlier at row 1 (pivot selection invariant to row order).
    let outlier_script = r#"
clear all
set obs 500
gen double x = cond(_n == 1, 1e18, mod(_n, 5))
gen double w = cond(_n == 1, 1e-44, 1)
gen double y = cond(_n == 1, 0, mod(_n, 5))
regress y x [aw=w]
* @OBSERVE
"#;
    let case = DiffCase::new("aie164_weighted_outlier_pivot_row1", outlier_script)
        .require_scalars(["e(N)", "e(rank)", "e(r2)", "e(rss)"])
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .tolerances(1e-10, 1e-10);
    run_case_from_env(&case, &store)
        .unwrap_or_else(|e| panic!("weighted outlier pivot parity failed: {e:?}"));

    // 3. Tiny positive-weight first chunk (`w = 1e-315`, `N = 32768`, 2 chunks).
    let tiny_w_script = r#"
clear all
set obs 32768
gen double x = mod(_n, 5)
gen double y = x + sin(_n)
gen double w = cond(_n <= 16384, 1e-315, 1)
regress y x [aw=w]
* @OBSERVE
"#;
    let case = DiffCase::new("aie164_tiny_weight_chunk_32768", tiny_w_script)
        .require_scalars(["e(N)", "e(rank)", "e(rss)"])
        .require_matrices(["e(b)", "e(V)"])
        .tolerances(1e-11, 1e-11);
    run_case_from_env(&case, &store)
        .unwrap_or_else(|e| panic!("tiny-weight chunk parity failed: {e:?}"));

    // 4. Wide multi-chunk design (`N = 33000`, `p = 28 > SMALL_SYRK_MAX_P = 24`, exercises L2 `faer::tri_matmul` + Chan merge).
    let wide_script = r#"
clear all
set obs 33000
forvalues j = 1/28 {
    gen double x`j' = sin(_n * 0.0013 * `j' + `j') + 0.2 * cos(_n * 0.0029 * (`j' + 1))
}
gen double y = 1.5 + 0.4 * x1 - 0.3 * x7 + 0.5 * x15 - 0.2 * x28 + 0.5 * sin(_n * 0.017)
regress y x1-x28
* @OBSERVE
"#;
    let case = DiffCase::new("aie164_wide_28_multichunk_33k", wide_script)
        .require_scalars(["e(N)", "e(rank)", "e(rss)", "e(r2)"])
        .require_matrices(["e(b)", "e(V)"])
        .tolerances(1e-11, 1e-11);
    run_case_from_env(&case, &store)
        .unwrap_or_else(|e| panic!("wide multi-chunk parity failed: {e:?}"));

    // 5. Multivariate shifted `xtreg, fe` (`1e8 + d * 2^-20`): within `e(rss)`, `e(b)`, `e(V)`,
    //    `e(r2_w)` match Stata 19.5 tightly (`1e-9`); pooled `e(F_f)` rests on 1 ULP of `a_p ~ -2e14`
    //    where Stata itself sits ~5e-3 from exact arithmetic (see `ado_and_postest.rs:2278`),
    //    so check `e(F_f)` within `1e-2`.
    let xtreg_multi_shift = r#"
clear all
set obs 60
gen g = mod(_n - 1, 25) + 1
gen d = mod(_n, 3) - 1
gen double x = 1e8 + d * 2^-20
gen double z = cos(_n * 0.17) - 0.15 * sin(_n * 0.09)
gen double y = g / 2 + 2 * d + 0.2 * sin(_n * 0.11)
xtset g
xtreg y x z, fe
* @OBSERVE
"#;
    let case_within = DiffCase::new("aie164_xtreg_multivar_shift_1e8", xtreg_multi_shift)
        .require_scalars(["e(N)", "e(rank)", "e(rss)", "e(r2_w)"])
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .tolerances(1e-9, 1e-9);
    run_case_from_env(&case_within, &store)
        .unwrap_or_else(|e| panic!("multivariate shifted xtreg within parity failed: {e:?}"));
    let case_ff = DiffCase::new("aie164_xtreg_multivar_shift_1e8_ff", xtreg_multi_shift)
        .require_scalars(["e(F_f)"])
        .tolerances(1e-2, 1e-2);
    run_case_from_env(&case_ff, &store)
        .unwrap_or_else(|e| panic!("multivariate shifted xtreg F_f parity failed: {e:?}"));

    // 6. Ungrouped `egen` abbreviated/shadowing input variable names preserve exact `r()`.
    let egen_abbrev_script = r#"
clear all
set obs 5
gen double price = _n
egen pricemean = mean(pr)
scalar r_min1 = r(min)
scalar r_max1 = r(max)
gen double abcdef = _n
egen abc = mean(abc)
scalar r_min2 = r(min)
scalar r_max2 = r(max)
scalar r_mean2 = r(mean)
* @OBSERVE
"#;
    let case = DiffCase::new("aie166_egen_ungrouped_abbrev_shadow_r", egen_abbrev_script)
        .require_scalars([
            "scalar(r_min1)",
            "scalar(r_max1)",
            "scalar(r_min2)",
            "scalar(r_max2)",
            "scalar(r_mean2)",
        ])
        .tolerances(1e-12, 1e-12);
    run_case_from_env(&case, &store)
        .unwrap_or_else(|e| panic!("egen ungrouped abbrev/shadow parity failed: {e:?}"));

    // 7. Extreme regressor scale omission parity in `rreg` and `xtreg, fe`.
    let ext_setup = r#"
clear all
set obs 400
gen long g = mod(_n - 1, 20) + 1
gen double x1 = mod(_n * 73, 997) / 997.0
gen double x3 = mod(_n * 137, 991) / 991.0
gen double y = 1.5 + 2.0 * x1 - 0.8 * x3 + 0.3 * sin(_n * 0.05) + 0.1 * g
"#;
    let ext_cases: &[(&str, &str, f64)] = &[
        (
            "aie164_rreg_scale_1e154",
            "gen double xb = x1 * 1e154\nrreg y xb x3",
            1e-6,
        ),
        (
            "aie164_rreg_scale_1e200",
            "gen double xb = x1 * 1e200\nrreg y xb x3",
            1e-6,
        ),
        (
            "aie164_rreg_scale_1e_m162",
            "gen double xb = x1 * 1e-162\nrreg y xb x3",
            1e-6,
        ),
        (
            "aie164_rreg_scale_1e_m200",
            "gen double xb = x1 * 1e-200\nrreg y xb x3",
            1e-6,
        ),
        (
            "aie164_xtreg_scale_1e_m155",
            "gen double xb = x1 * 1e-155\nxtset g\nxtreg y xb x3, fe",
            1e-10,
        ),
        (
            "aie164_xtreg_scale_1e_m162",
            "gen double xb = x1 * 1e-162\nxtset g\nxtreg y xb x3, fe",
            1e-10,
        ),
        (
            "aie164_xtreg_scale_1e_m162_robust",
            "gen double xb = x1 * 1e-162\nxtset g\nxtreg y xb x3, fe vce(robust)",
            1e-10,
        ),
        (
            "aie164_xtreg_scale_1e_m200",
            "gen double xb = x1 * 1e-200\nxtset g\nxtreg y xb x3, fe",
            1e-10,
        ),
    ];
    for &(case_id, body, tol) in ext_cases {
        let script = format!("{ext_setup}\n{body}\n* @OBSERVE\n");
        let case = DiffCase::new(case_id, script)
            .require_scalars(["e(N)", "e(rank)"])
            .require_matrices(["e(b)", "e(V)"])
            .tolerances(tol, tol);
        run_case_from_env(&case, &store)
            .unwrap_or_else(|e| panic!("extreme-scale parity failed for {case_id}: {e:?}"));
    }
}

#[test]
fn aie203_high_k_vce_sandwich_live_parity() {
    let store = GoldenStore::workspace_default();

    // Wide-K (`K = 29..30`, above `VCE_SMALL_SYRK_MAX_K = 24`) with `N = 5000` (> 4096 chunk
    // boundary) exercising blocked `faer` GEMM+SYRK, multi-chunk reduction, `aw`/`pw`/`fw`
    // weights with zero-weight exclusion, `noconstant`, collinear column omission, numeric &
    // string clusters, `G == N` clusters, and `h_i == 1` singleton leverage guards.
    let high_k_setup = r#"
clear all
set obs 5000
gen long id = _n
gen int f24 = mod(_n - 1, 24) + 1
gen int g200 = mod(_n - 1, 200) + 1
gen str8 cstr = "cl_" + string(mod(_n - 1, 150) + 1, "%03.0f")
gen byte singleton = (_n == 2)
gen double aw = 1.0 + mod(_n, 5) * 0.25
gen int fw = 1 + mod(_n, 3)
replace aw = 0 in 1
replace fw = 0 in 1
forvalues j = 1/5 {
    gen double x`j' = sin(_n * 0.0017 * `j' + `j') + 0.3 * cos(_n * 0.0031 * (`j' + 1))
}
gen double hi_lev = cond(_n == 2, 20.0, 0.0) + 0.25 * sin(_n * 0.131)
gen double x_coll = 2.0 * x1 - 0.5 * x2
gen double y = 1.2 + 0.8 * x1 - 0.5 * x2 + 0.4 * x3 - 0.2 * x4 + 0.3 * x5 + 0.15 * sin(f24) + 0.5 * cos(_n * 0.019)
"#;

    let high_k_cases: &[(&str, &str, bool, f64)] = &[
        (
            "aie203_wide29_robust_unw_collinear",
            "regress y x1-x5 x_coll i.f24, vce(robust)",
            false,
            1e-9,
        ),
        (
            "aie203_wide29_robust_aw",
            "regress y x1-x5 i.f24 [aw=aw], vce(robust)",
            false,
            1e-9,
        ),
        (
            "aie203_wide29_robust_pw_nocons",
            "regress y x1-x5 i.f24 [pw=aw], noconstant",
            false,
            1e-9,
        ),
        (
            "aie203_wide29_robust_fw",
            "regress y x1-x5 i.f24 [fw=fw], vce(robust)",
            false,
            1e-9,
        ),
        (
            "aie203_wide29_cluster_num_aw_collinear",
            "regress y x1-x5 x_coll i.f24 [aw=aw], vce(cluster g200)",
            true,
            1e-9,
        ),
        (
            "aie203_wide29_cluster_str_pw_nocons",
            "regress y x1-x5 i.f24 [pw=aw], noconstant vce(cluster cstr)",
            true,
            1e-9,
        ),
        (
            "aie203_wide29_cluster_fw_g_eq_n",
            "regress y x1-x5 i.f24 [fw=fw], vce(cluster id)",
            true,
            1e-9,
        ),
        (
            "aie203_wide29_hc2_singleton_unw",
            "regress y x1-x5 i.f24 singleton, vce(hc2)",
            false,
            1e-8,
        ),
        (
            "aie203_wide29_hc2_pw_nocons",
            "regress y x1-x5 i.f24 [pw=aw], noconstant vce(hc2)",
            false,
            1e-9,
        ),
        (
            "aie203_wide29_hc3_hilev_aw",
            "regress y x1-x5 i.f24 hi_lev [aw=aw], vce(hc3)",
            false,
            1e-8,
        ),
        (
            "aie203_wide29_hc3_fw_collinear_nocons",
            "regress y x1-x5 x_coll i.f24 [fw=fw], noconstant vce(hc3)",
            false,
            1e-9,
        ),
    ];

    for &(case_id, body, has_clust, tol) in high_k_cases {
        let script = format!("{high_k_setup}\n{body}\n* @OBSERVE\n");
        let mut req_scalars: Vec<String> = OLS_REQUIRED_SCALARS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        if has_clust {
            req_scalars.push(scalar_key::e("N_clust"));
        }
        let case = DiffCase::new(case_id, script)
            .require_scalars(req_scalars)
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(tol, tol);
        run_case_from_env(&case, &store)
            .unwrap_or_else(|e| panic!("AIE-203 high-K VCE parity failed for {case_id}: {e:?}"));
    }

    // Shift-invariant centered coordinate parity (`x + 1e3`, within Stata's own uncentered cluster
    // VCE rank/conditioning window; extreme `x + 1e12` shift invariance is verified in
    // `ols_direct::tests`), intercept-only (`r_s == 0`) fast paths across all four non-OLS VCEs,
    // and HC3 singleton rank.
    let edge_setup = r#"
clear all
set obs 500
gen int g25 = mod(_n - 1, 25) + 1
gen byte singleton = (_n == 1)
gen double x1 = sin(_n * 0.13) + 0.25 * cos(_n * 0.07)
gen double x2 = cos(_n * 0.17) - 0.15 * sin(_n * 0.09)
gen double x3 = mod(_n * 37, 97) / 97.0 - 0.5
gen double x_shift = x1 + 1e3
gen double y = 1.5 + 2.2 * x1 - 0.8 * x2 + 0.6 * x3 + 0.3 * sin(g25) + 0.4 * cos(_n * 0.23)
"#;

    let edge_cases: &[(&str, &str, &[&str], f64)] = &[
        (
            "aie203_shifted_1e3_robust",
            "regress y x_shift x2 x3, vce(robust)",
            OLS_REQUIRED_SCALARS,
            1e-6,
        ),
        (
            "aie203_shifted_1e3_cluster",
            "regress y x_shift x2 x3, vce(cluster g25)",
            &[
                "e(N)",
                "e(df_m)",
                "e(df_r)",
                "e(rank)",
                "e(F)",
                "e(N_clust)",
            ],
            1e-6,
        ),
        (
            "aie203_shifted_1e3_hc2",
            "regress y x_shift x2 x3, vce(hc2)",
            OLS_REQUIRED_SCALARS,
            1e-6,
        ),
        (
            "aie203_shifted_1e3_hc3",
            "regress y x_shift x2 x3, vce(hc3)",
            OLS_REQUIRED_SCALARS,
            1e-6,
        ),
        (
            "aie203_intercept_only_robust",
            "regress y, vce(robust)",
            &["e(N)", "e(df_m)", "e(df_r)", "e(rank)", "e(F)", "e(rss)"],
            1e-10,
        ),
        (
            "aie203_intercept_only_cluster",
            "regress y, vce(cluster g25)",
            &[
                "e(N)",
                "e(df_m)",
                "e(df_r)",
                "e(rank)",
                "e(F)",
                "e(rss)",
                "e(N_clust)",
            ],
            1e-10,
        ),
        (
            "aie203_intercept_only_hc2",
            "regress y, vce(hc2)",
            &["e(N)", "e(df_m)", "e(df_r)", "e(rank)", "e(F)", "e(rss)"],
            1e-10,
        ),
        (
            "aie203_intercept_only_hc3",
            "regress y, vce(hc3)",
            &["e(N)", "e(df_m)", "e(df_r)", "e(rank)", "e(F)", "e(rss)"],
            1e-10,
        ),
        (
            "aie203_hc2_singleton_rank",
            "regress y x1 singleton, vce(hc2)",
            &["e(N)", "e(df_m)", "e(df_r)", "e(rank)", "e(F)"],
            1e-9,
        ),
        (
            "aie203_hc3_high_leverage_near1",
            "gen double hi_lev = cond(_n == 1, 20.0, 0.0) + 0.05 * x2\nregress y x1 hi_lev, vce(hc3)",
            OLS_REQUIRED_SCALARS,
            1e-8,
        ),
    ];

    for &(case_id, body, req_scalars, tol) in edge_cases {
        let script = format!("{edge_setup}\n{body}\n* @OBSERVE\n");
        let case = DiffCase::new(case_id, script)
            .require_scalars(req_scalars.iter().copied())
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(tol, tol);
        run_case_from_env(&case, &store)
            .unwrap_or_else(|e| panic!("AIE-203 edge-case parity failed for {case_id}: {e:?}"));
    }

    // Near-collinear conditioning regressions (bread must be applied before SYRK so error stays
    // O(eps * kappa) rather than O(eps * kappa^2), preserving exact e(rank), e(df_m), and missing
    // e(F) against StataNow/SE 19.5).
    let near_collinear_cases: &[(&str, &str, &[&str], f64)] = &[
        (
            "aie203_near_collinear_cubic_cluster_g3",
            r#"
clear all
set obs 600
gen int g = ceil(_n/200)
gen double yr = 1970 + mod(_n*37, 51)
gen double yr2 = yr^2
gen double yr3 = yr^3
gen double y2 = 0.02*(yr-1990) + sin(_n*78.233) + 0.4*cos(_n*3.7)
regress y2 yr yr2 yr3, vce(cluster g)
* @OBSERVE
"#,
            &[
                "e(N)",
                "e(df_m)",
                "e(df_r)",
                "e(rank)",
                "e(F)",
                "e(N_clust)",
            ],
            1e-6,
        ),
        (
            "aie203_near_collinear_4dec_logs_robust",
            r#"
clear all
set obs 600
gen double pop = 1000 + mod(_n*97, 9000)
gen double gdp = 50000 + mod(_n*131, 450000)
gen double lpop = round(ln(pop), 0.0001)
gen double lgdp = round(ln(gdp), 0.0001)
gen double lpc = round(ln(gdp / pop), 0.0001)
gen double y = 1.0 + 0.5*lpop + 0.8*lgdp + sin(_n*0.37)
regress y lpop lgdp lpc, vce(robust)
* @OBSERVE
"#,
            &["e(N)", "e(df_m)", "e(df_r)", "e(rank)", "e(F)"],
            1e-6,
        ),
        (
            "aie203_near_collinear_nocons_cluster_g4",
            r#"
clear all
set obs 600
gen int g = ceil(_n/150)
gen double yr = 500 + mod(_n*37, 51)
gen double yr2 = yr^2
gen double z = sin(_n*0.13)
gen double w = cos(_n*0.17)
gen double one = 1.0
gen double y = 1.0 + 0.02*(yr-525) + 0.3*z - 0.2*w + sin(_n*78.233)
regress y yr yr2 z w one, noconstant vce(cluster g)
* @OBSERVE
"#,
            &[
                "e(N)",
                "e(df_m)",
                "e(df_r)",
                "e(rank)",
                "e(F)",
                "e(N_clust)",
            ],
            1e-6,
        ),
    ];

    for &(case_id, script, req_scalars, tol) in near_collinear_cases {
        let case = DiffCase::new(case_id, script)
            .require_scalars(req_scalars.iter().copied())
            .require_sample(true)
            .tolerances(tol, tol);
        run_case_from_env(&case, &store).unwrap_or_else(|e| {
            panic!("AIE-203 near-collinear parity failed for {case_id}: {e:?}")
        });
    }
}
