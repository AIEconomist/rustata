use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, scalar_key};

const AREG_REQUIRED_SCALARS: &[&str] = &[
    "e(N)", "e(df_a)", "e(df_m)", "e(df_r)", "e(rank)", "e(r2)", "e(r2_a)", "e(F)", "e(rmse)",
    "e(rss)", "e(mss)",
];

fn areg_fixture_preamble() -> &'static str {
    r#"
clear all
set obs 20
gen double x1 = _n + 0.5
gen double x2 = mod(_n, 5) * 1.3 - 2.0
* Group `g` includes a singleton group (`g == 99` at obs 20) to verify `areg` retains singletons.
gen byte g = cond(_n == 20, 99, mod(_n - 1, 4) + 1)
gen byte h = mod(_n - 1, 5) + 1
gen byte f = mod(floor((_n - 1) / 4), 3) + 1
gen double aw = 1.0 + mod(_n, 3) * 0.5
gen int fw = 1 + mod(_n, 3)
gen double y = 2.5 + 1.7*x1 - 0.8*x2 + 2.0*(g==2) - 1.5*(g==3) + 3.0*(g==99) + 0.7*(f==2) + 0.3*mod(_n*7, 11)
"#
}

#[test]
fn areg_vce_ols_robust_nested_and_nonnested_cluster_with_singleton_group() {
    let specs: &[(&str, &str, bool)] = &[
        ("areg_vce_ols_singleton", "areg y x1 x2, absorb(g)", false),
        (
            "areg_vce_robust_singleton",
            "areg y x1 x2, absorb(g) vce(robust)",
            false,
        ),
        (
            "areg_vce_cluster_nested_g",
            "areg y x1 x2, absorb(g) vce(cluster g)",
            true,
        ),
        (
            "areg_vce_cluster_nonnested_h",
            "areg y x1 x2, absorb(g) vce(cluster h)",
            true,
        ),
    ];

    for &(case_id, cmd, has_clust) in specs {
        let script = format!("{}\n{}\n* @OBSERVE\n", areg_fixture_preamble(), cmd);
        let mut req: Vec<String> = AREG_REQUIRED_SCALARS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        if has_clust {
            req.push(scalar_key::e("N_clust"));
        }
        let case = DiffCase::new(case_id, script)
            .require_scalars(req)
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(1e-5, 1e-5);
        run_case_from_env(&case, &GoldenStore::workspace_default())
            .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
    }
}

#[test]
fn areg_factor_vars_weights_and_if_in_subsets() {
    let specs: &[(&str, &str, bool)] = &[
        (
            "areg_factors_if_in",
            "areg y ib2.f##c.x1 x2 if _n > 1 in 1/19, absorb(g)",
            false,
        ),
        ("areg_fw_ols", "areg y x1 x2 [fw=fw], absorb(g)", false),
        ("areg_aw_ols", "areg y x1 x2 [aw=aw], absorb(g)", false),
        (
            "areg_pw_default_robust",
            "areg y x1 x2 [pw=aw], absorb(g)",
            false,
        ),
        (
            "areg_pw_cluster_nested",
            "areg y x1 x2 [pw=aw], absorb(g) vce(cluster g)",
            true,
        ),
        (
            "areg_pw_cluster_nonnested",
            "areg y x1 x2 [pw=aw], absorb(g) vce(cluster h)",
            true,
        ),
    ];

    for &(case_id, cmd, has_clust) in specs {
        let script = format!("{}\n{}\n* @OBSERVE\n", areg_fixture_preamble(), cmd);
        let mut req: Vec<String> = AREG_REQUIRED_SCALARS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        if has_clust {
            req.push(scalar_key::e("N_clust"));
        }
        let case = DiffCase::new(case_id, script)
            .require_scalars(req)
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(1e-5, 1e-5);
        run_case_from_env(&case, &GoldenStore::workspace_default())
            .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
    }
}

#[test]
fn areg_predict_xb_d_xbd_residuals_including_after_sort() {
    let script = format!(
        r#"{}
areg y i.f x1 x2 if _n <= 18, absorb(g)

* Permute rows with `sort` before running `predict` to verify observation-aligned `e(sample)` and FE map.
gen double rev_ord = -_n
sort rev_ord

predict p_def
predict double p_xb, xb
predict double p_d, d
predict double p_xbd, xbd
predict double p_res, residuals
capture assert !missing(p_xb)
* @OBSERVE
"#,
        areg_fixture_preamble()
    );

    let case = DiffCase::new("areg_predict_after_sort", script)
        .require_scalars(AREG_REQUIRED_SCALARS.iter().copied())
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-5, 1e-5);

    run_case_from_env(&case, &GoldenStore::workspace_default())
        .expect("areg predict xb/d/xbd/residuals after sort must match Stata/SE 19.5");
}

#[test]
fn areg_postestimation_data_change_rc459_and_refit_preserves_e() {
    let script = format!(
        r#"{}
* Failed refit (unknown var 111 & negative weight 402) preserves prior active e().
regress y x1
capture areg y typo, absorb(g)
scalar rc_unk = _rc
capture predict double _p_after_unk
scalar rc_p_unk = _rc
gen double wn = 1
replace wn = -1 in 2
capture areg y x1 [aw=wn], absorb(g)
scalar rc_negw = _rc
capture predict double _p_after_negw
scalar rc_p_negw = _rc

* In-sample drop causes areg predict d/xbd/residuals to return 459 while xb still succeeds.
areg y x1 if _n <= 18, absorb(g)
drop in 20
capture predict double p_oos_d, d
scalar rc_oos_d = _rc
drop in 1
capture predict double p_in_xb, xb
scalar rc_in_xb = _rc
capture predict double p_in_d, d
scalar rc_in_d = _rc
capture predict double p_in_xbd, xbd
scalar rc_in_xbd = _rc
capture predict double p_in_res, residuals
scalar rc_in_res = _rc

* Modifying in-sample y also triggers 459 on d/xbd/residuals.
areg y x1 if _n <= 15, absorb(g)
replace y = y + 10 in 1
capture predict double p_mod_xb, xb
scalar rc_mod_xb = _rc
capture predict double p_mod_d, d
scalar rc_mod_d = _rc
* @OBSERVE
"#,
        areg_fixture_preamble()
    );
    let case = DiffCase::new("areg_data_change_rc459_and_refit", script).require_scalars([
        "scalar(rc_unk)",
        "scalar(rc_p_unk)",
        "scalar(rc_negw)",
        "scalar(rc_p_negw)",
        "scalar(rc_oos_d)",
        "scalar(rc_in_xb)",
        "scalar(rc_in_d)",
        "scalar(rc_in_xbd)",
        "scalar(rc_in_res)",
        "scalar(rc_mod_xb)",
        "scalar(rc_mod_d)",
    ]);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for areg_data_change_rc459_and_refit: {e:?}"));
}
