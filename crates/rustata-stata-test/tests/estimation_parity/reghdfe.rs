use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, scalar_key};

const REGHDFE_REQUIRED_SCALARS: &[&str] = &[
    "e(N)",
    "e(N_full)",
    "e(num_singletons)",
    "e(df_a)",
    "e(df_m)",
    "e(df_r)",
    "e(rank)",
    "e(r2)",
    "e(r2_a)",
    "e(r2_within)",
    "e(r2_a_within)",
    "e(F)",
    "e(rmse)",
    "e(rss)",
    "e(mss)",
];

fn reghdfe_fixture_preamble() -> &'static str {
    r#"
clear all
set obs 36
gen byte firm = floor((_n - 1) / 6) + 1
gen byte year = mod(_n - 1, 6) + 1
gen byte sector = mod(firm - 1, 3) + 1
gen byte region = mod(firm + year, 4) + 1
gen byte grp = mod(_n - 1, 3) + 1
gen double x1 = _n * 0.5 + mod(_n * 3, 7)
gen double x2 = mod(_n * 5, 11) - 5
gen double t = year - 3.5
gen double aw = 1.0 + mod(_n, 3) * 0.5
gen int fw = 1 + mod(_n, 3)
gen double y = 1.5 + 1.8*x1 - 0.7*x2 + 2.0*firm - 0.6*year + 0.4*firm*t + 0.5*(grp==2) + 0.3*mod(_n*7, 13)
* Inject iterative singletons in firm and year to verify reghdfe drops them cleanly.
replace firm = 99 in 35
replace year = 99 in 36
xtset firm year
"#
}

#[test]
fn reghdfe_1way_2way_3way_singletons_and_vces() {
    let specs: &[(&str, &str, &[&str])] = &[
        ("reghdfe_1way_unadj", "reghdfe y x1 x2, absorb(firm)", &[]),
        (
            "reghdfe_2way_unadj_singletons",
            "reghdfe y x1 x2, absorb(firm year)",
            &[],
        ),
        (
            "reghdfe_3way_unadj",
            "reghdfe y x1 x2, absorb(firm year region)",
            &[],
        ),
        (
            "reghdfe_2way_robust",
            "reghdfe y x1 x2, absorb(firm year) vce(robust)",
            &[],
        ),
        (
            "reghdfe_2way_cluster_nested_firm",
            "reghdfe y x1 x2, absorb(firm year) vce(cluster firm)",
            &["e(N_clust)", "e(N_clust1)"],
        ),
        (
            "reghdfe_2way_cluster_nonnested_region",
            "reghdfe y x1 x2, absorb(firm year) vce(cluster region)",
            &["e(N_clust)", "e(N_clust1)"],
        ),
        (
            "reghdfe_2way_dkraay_bw2",
            "reghdfe y x1 x2, absorb(firm year) vce(dkraay 2)",
            &["e(N_clust)", "e(N_clust1)"],
        ),
    ];

    for &(case_id, cmd, extra_scalars) in specs {
        let script = format!("{}\n{}\n* @OBSERVE\n", reghdfe_fixture_preamble(), cmd);
        let mut req: Vec<String> = REGHDFE_REQUIRED_SCALARS
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        req.extend(extra_scalars.iter().map(|s| (*s).to_string()));
        let case = DiffCase::new(case_id, script)
            .require_addons(["reghdfe", "ftools"])
            .require_scalars(req)
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(1e-5, 1e-5);
        run_case_from_env(&case, &GoldenStore::workspace_default())
            .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
    }

    // 2-way cluster VCE (`vce(cluster cl1 cl2)`) on a positive-definite 2-way clustered panel
    // (multiple observations per `(firm, year)` cell so CGM 2-way `e(V)` is strictly non-zero PD).
    let script_twoway = r#"
clear all
set obs 80
gen byte firm = mod(_n - 1, 8) + 1
gen byte year = mod(floor((_n - 1) / 8), 5) + 1
gen double x1 = mod(_n * 7, 19) * 0.4 + 0.2 * firm
gen double x2 = mod(_n * 11, 17) * 0.3 - 0.1 * year
gen double y = 2.0 + 1.5*x1 - 0.9*x2 + 1.2*firm - 0.5*year + 0.8*mod(_n * 13, 23) - 8.0
reghdfe y x1 x2, absorb(firm year) vce(cluster firm year)
* @OBSERVE
"#;
    let mut req_tw: Vec<String> = REGHDFE_REQUIRED_SCALARS
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    req_tw.extend([
        "e(N_clust)".to_string(),
        "e(N_clust1)".to_string(),
        "e(N_clust2)".to_string(),
    ]);
    let case_tw = DiffCase::new("reghdfe_2way_cluster_twoway", script_twoway)
        .require_addons(["reghdfe", "ftools"])
        .require_scalars(req_tw)
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_tw, &GoldenStore::workspace_default())
        .expect("parity failed for reghdfe_2way_cluster_twoway");
}

/// Driscoll-Kraay errors read the time only: the panel may be missing, dropped, or lost by `collapse`.
#[test]
fn reghdfe_dkraay_does_not_read_the_panel() {
    let changes = [
        "collapse y x (count) g, by(h t)",
        "collapse y x s (sd) q = y v = x (max) g, by(h t)",
        "replace g = . in 3/7",
        "drop g",
        "collapse y x (max) t, by(h s)",
    ];
    let mut body = String::new();
    for change in changes {
        body += &format!(
            "use panel, clear\nquietly {change}\n\
             capture reghdfe y x, absorb(h) vce(dkraay 2)\ndisplay _rc\n\
             if !_rc display e(N) %9.5f _b[x] %9.5f _se[x] \" `e(clustvar)'\"\n"
        );
    }
    let show = format!("program show\n{body}end\n");
    let script = "clear all\nquietly set obs 96\ngenerate g = ceil(_n / 6)\nbysort g: generate t = _n\n\
                  generate h = ceil(g / 2)\ngenerate byte s = mod(_n, 2)\n\
                  generate double x = cos(_n * .9)\n\
                  generate double y = 1 + .5 * x + sin(_n * 5.1)\nquietly xtset g t\n\
                  quietly save panel\nrun show.do\nshow\n* @OBSERVE\n";
    let case = DiffCase::new("reghdfe_dkraay_without_panel", script)
        .with_input_file("show.do", show.into_bytes())
        .require_addons(["reghdfe", "ftools"])
        .compare_stdout(true);
    run_case_from_env(&case, &GoldenStore::workspace_default()).expect("parity failed");
}

#[test]
fn reghdfe_interacted_fe_varying_slopes_factors_collinearity_and_weights() {
    let specs: &[(&str, &str)] = &[
        (
            "reghdfe_interacted_fe",
            "reghdfe y x1 x2, absorb(firm#sector year)",
        ),
        (
            "reghdfe_varying_slope_only",
            "reghdfe y x1 x2, absorb(firm#c.t year)",
        ),
        (
            "reghdfe_varying_slope_with_intercept",
            "reghdfe y x1 x2, absorb(firm##c.t year)",
        ),
        (
            "reghdfe_factors_and_absorbed_collinear",
            "gen double firm_copy = firm\nreghdfe y i.grp x1 firm_copy x2, absorb(firm year)",
        ),
        (
            "reghdfe_fw_2way",
            "reghdfe y x1 x2 [fw=fw], absorb(firm year)",
        ),
        (
            "reghdfe_aw_2way",
            "reghdfe y x1 x2 [aw=aw], absorb(firm year)",
        ),
        (
            "reghdfe_pw_2way",
            "reghdfe y x1 x2 [pw=aw], absorb(firm year)",
        ),
        (
            "reghdfe_nocons_2way",
            "reghdfe y x1 x2, absorb(firm year) noconstant",
        ),
    ];

    for &(case_id, cmd) in specs {
        let script = format!("{}\n{}\n* @OBSERVE\n", reghdfe_fixture_preamble(), cmd);
        let case = DiffCase::new(case_id, script)
            .require_addons(["reghdfe", "ftools"])
            .require_scalars(REGHDFE_REQUIRED_SCALARS.iter().copied())
            .require_matrices(["e(b)", "e(V)"])
            .require_sample(true)
            .tolerances(1e-5, 1e-5);
        run_case_from_env(&case, &GoldenStore::workspace_default())
            .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
    }
}

#[test]
fn reghdfe_savefe_resid_and_predict_including_after_sort_and_missing_resid_rc9() {
    // 1. Without `resid`, `predict, d` / `xbd` / `residuals` must return `_rc = 9` (matching reghdfe 6.13.1),
    //    while `predict, xb` succeeds.
    let script_no_resid = format!(
        r#"{}
reghdfe y x1 x2, absorb(firm year)
capture predict double p_d_err, d
scalar rc_d = _rc
capture predict double p_xbd_err, xbd
scalar rc_xbd = _rc
capture predict double p_res_err, residuals
scalar rc_res = _rc
predict double p_xb, xb
capture assert !missing(p_xb)
* @OBSERVE
"#,
        reghdfe_fixture_preamble()
    );
    let case_no_resid = DiffCase::new("reghdfe_predict_without_resid_rc9", script_no_resid)
        .require_addons(["reghdfe", "ftools"])
        .require_scalars([
            scalar_key::scalar("rc_d"),
            scalar_key::scalar("rc_xbd"),
            scalar_key::scalar("rc_res"),
        ])
        .compare_dataset(true)
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_no_resid, &GoldenStore::workspace_default())
        .expect("reghdfe predict without resid must match Stata _rc=9");

    // 2. Named `absorb(fe1=firm fe2=year)` + `resid` + `predict` (`xb`, `d`, `xbd`, `residuals`)
    //    verified both before and after `sort`!
    let script_savefe = format!(
        r#"{}
reghdfe y x1 x2, absorb(fe1=firm fe2=year) resid

* Verify `fe1 + fe2` equals absorbed FE sum `d` and survives `sort`.
gen double rev_ord = -_n
sort rev_ord

predict p_def
predict double p_xb, xb
predict double p_d, d
predict double p_xbd, xbd
predict double p_res, residuals
gen double fe_sum_check = fe1 + fe2
* @OBSERVE
"#,
        reghdfe_fixture_preamble()
    );
    let case_savefe = DiffCase::new("reghdfe_savefe_predict_after_sort", script_savefe)
        .require_addons(["reghdfe", "ftools"])
        .require_scalars(REGHDFE_REQUIRED_SCALARS.iter().copied())
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_savefe, &GoldenStore::workspace_default())
        .expect("reghdfe savefe + resid + predict after sort must match Stata/SE 19.5");

    // 3. Auto-named `absorb(firm year, savefe)` creating `__hdfe1__` and `__hdfe2__`.
    let script_auto_savefe = format!(
        r#"{}
reghdfe y x1 x2, absorb(firm year, savefe) resid(my_res)
predict double p_d, d
* @OBSERVE
"#,
        reghdfe_fixture_preamble()
    );
    let case_auto = DiffCase::new("reghdfe_auto_savefe_and_named_resid", script_auto_savefe)
        .require_addons(["reghdfe", "ftools"])
        .require_scalars(REGHDFE_REQUIRED_SCALARS.iter().copied())
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-5, 1e-5);
    run_case_from_env(&case_auto, &GoldenStore::workspace_default())
        .expect("reghdfe auto savefe + named resid must match Stata/SE 19.5");
}

#[test]
fn reghdfe_repeat_savefe_resid_deleted_var_rc111_and_refit() {
    let script = format!(
        r#"{}
* Failed refit (unknown var 111 & negative weight 402) preserves prior active e().
regress y x1
capture reghdfe y typo, absorb(firm)
scalar rc_unk = _rc
capture predict double _p_unk
scalar rc_p_unk = _rc
gen double wn = 1
replace wn = -1 in 2
capture reghdfe y x1 [aw=wn], absorb(firm)
scalar rc_negw = _rc
capture predict double _p_negw
scalar rc_p_negw = _rc

* Repeating auto-generated savefe / resid overwrites cleanly (rc=0).
reghdfe y x1, absorb(firm, savefe) resid
capture reghdfe y x1, absorb(firm, savefe) resid
scalar rc_repeat_auto = _rc

* Repeating explicitly named fe1=firm / resid(myres) rejects with rc=110.
reghdfe y x1, absorb(fe1=firm) resid(myres)
capture reghdfe y x1, absorb(fe1=firm)
scalar rc_repeat_named_fe = _rc
capture reghdfe y x1, absorb(firm) resid(myres)
scalar rc_repeat_named_res = _rc

* Dropping saved _reghdfe_resid causes dependent predict to return 111 (not 9).
reghdfe y x1, absorb(firm) resid
drop _reghdfe_resid
capture predict double p_xb, xb
scalar rc_drop_xb = _rc
capture predict double p_d, d
scalar rc_drop_d = _rc
capture predict double p_xbd, xbd
scalar rc_drop_xbd = _rc
capture predict double p_res, residuals
scalar rc_drop_res = _rc
* @OBSERVE
"#,
        reghdfe_fixture_preamble()
    );
    let case = DiffCase::new("reghdfe_repeat_and_deleted_resid", script)
        .require_addons(["reghdfe", "ftools"])
        .require_scalars([
            "scalar(rc_unk)",
            "scalar(rc_p_unk)",
            "scalar(rc_negw)",
            "scalar(rc_p_negw)",
            "scalar(rc_repeat_auto)",
            "scalar(rc_repeat_named_fe)",
            "scalar(rc_repeat_named_res)",
            "scalar(rc_drop_xb)",
            "scalar(rc_drop_d)",
            "scalar(rc_drop_xbd)",
            "scalar(rc_drop_res)",
        ]);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for reghdfe_repeat_and_deleted_resid: {e:?}"));
}
