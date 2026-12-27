use rustata_kernel::commands::{InBound, InRange};
use rustata_kernel::estimation::{
    SampleRoleSpec, UnseenLevelPolicy, WeightKind, WeightSpec, build_estimation_sample,
    expand_design_matrix, extract_weight_clause, parse_factor_varlist,
};
use rustata_kernel::session::StataSession;

fn make_panel_session() -> StataSession {
    let mut session = StataSession::new(".");
    let res = session
        .run_script(
            r#"
clear all
set obs 12
gen double x = _n + 0.5
gen double z = mod(_n, 5) + 0.1
gen byte g = cond(_n <= 4, 1, cond(_n <= 10, 2, 3))
gen byte h = mod(_n - 1, 2) + 1
gen double y = 1 + 2*x - 0.5*z + 3*(g==2) - (g==3)
"#,
        )
        .expect("fixture setup");
    assert_eq!(res.rc, 0);
    session
}

#[test]
fn factor_forms_and_canonical_stata_stripes_match_stata_rules() {
    let session = make_panel_session();
    let sample = build_estimation_sample(
        &session,
        &SampleRoleSpec {
            required_numeric_vars: vec![
                "y".to_string(),
                "x".to_string(),
                "z".to_string(),
                "g".to_string(),
                "h".to_string(),
            ],
            ..SampleRoleSpec::default()
        },
    )
    .expect("sample build");
    assert_eq!(sample.n_kept(), 12);

    let cases: &[(&str, bool, &[&str], &[usize])] = &[
        ("c.x", true, &["x", "_cons"], &[0, 1]),
        ("i.g", true, &["1b.g", "2.g", "3.g", "_cons"], &[1, 2, 3]),
        ("ib2.g", true, &["1.g", "2b.g", "3.g", "_cons"], &[0, 2, 3]),
        ("ibn.g", false, &["1bn.g", "2.g", "3.g"], &[0, 1, 2]),
        (
            "ib(first).g",
            true,
            &["1b.g", "2.g", "3.g", "_cons"],
            &[1, 2, 3],
        ),
        (
            "ib(last).g",
            true,
            &["1.g", "2.g", "3b.g", "_cons"],
            &[0, 1, 3],
        ),
        // Level 2 appears 6 times (obs 5..10) vs 4 times for 1 and 2 times for 3 -> base = 2b.g.
        (
            "ib(freq).g",
            true,
            &["1.g", "2b.g", "3.g", "_cons"],
            &[0, 2, 3],
        ),
        // `i.g#c.x` WITHOUT main `x`: `1b.g#c.x` is active (NOT omitted)!
        (
            "i.g#c.x",
            true,
            &["1b.g#c.x", "2.g#c.x", "3.g#c.x", "_cons"],
            &[0, 1, 2, 3],
        ),
        // `i.g##c.x` WITH main `x`: `1b.g#co.x` is structurally omitted!
        (
            "i.g##c.x",
            true,
            &[
                "1b.g",
                "2.g",
                "3.g",
                "x",
                "1b.g#co.x",
                "2.g#c.x",
                "3.g#c.x",
                "_cons",
            ],
            &[1, 2, 3, 5, 6, 7],
        ),
        ("c.x#c.z", true, &["c.x#c.z", "_cons"], &[0, 1]),
        (
            "c.x##c.z",
            true,
            &["x", "z", "c.x#c.z", "_cons"],
            &[0, 1, 2, 3],
        ),
        ("c.x#c.x", true, &["c.x#c.x", "_cons"], &[0, 1]),
        // `i.g#i.h` WITHOUT main effects: only `1b.g#1b.h` is base-omitted.
        (
            "i.g#i.h",
            true,
            &[
                "1b.g#1b.h",
                "1b.g#2.h",
                "2.g#1b.h",
                "2.g#2.h",
                "3.g#1b.h",
                "3.g#2.h",
                "_cons",
            ],
            &[1, 2, 3, 4, 5, 6],
        ),
        // `i.g##i.h` WITH main effects: `1b.g#2o.h`, `2o.g#1b.h`, `3o.g#1b.h` structurally omitted.
        (
            "i.g##i.h",
            true,
            &[
                "1b.g",
                "2.g",
                "3.g",
                "1b.h",
                "2.h",
                "1b.g#1b.h",
                "1b.g#2o.h",
                "2o.g#1b.h",
                "2.g#2.h",
                "3o.g#1b.h",
                "3.g#2.h",
                "_cons",
            ],
            &[1, 2, 4, 8, 10, 11],
        ),
        // 3-way factorial matches Stata's left-associative expansion order verbatim.
        (
            "i.g##i.h##c.x",
            true,
            &[
                "1b.g",
                "2.g",
                "3.g",
                "1b.h",
                "2.h",
                "1b.g#1b.h",
                "1b.g#2o.h",
                "2o.g#1b.h",
                "2.g#2.h",
                "3o.g#1b.h",
                "3.g#2.h",
                "x",
                "1b.g#co.x",
                "2.g#c.x",
                "3.g#c.x",
                "1b.h#co.x",
                "2.h#c.x",
                "1b.g#1b.h#co.x",
                "1b.g#2o.h#co.x",
                "2o.g#1b.h#co.x",
                "2.g#2.h#c.x",
                "3o.g#1b.h#co.x",
                "3.g#2.h#c.x",
                "_cons",
            ],
            &[1, 2, 4, 8, 10, 11, 13, 14, 16, 20, 22, 23],
        ),
    ];

    for (varlist, include_cons, expected_terms, expected_active) in cases {
        let parsed = parse_factor_varlist(varlist).expect("parse factor varlist");
        let expanded = expand_design_matrix(session.dataset(), &sample, &parsed, "", *include_cons)
            .expect("expand design matrix");
        let actual_terms: Vec<&str> = expanded
            .spec
            .columns
            .iter()
            .map(|c| c.stripe.1.as_str())
            .collect();
        assert_eq!(
            actual_terms.as_slice(),
            *expected_terms,
            "stripe mismatch for `{varlist}`"
        );
        assert_eq!(
            expanded.spec.active_col_indices().as_slice(),
            *expected_active,
            "active column indices mismatch for `{varlist}`"
        );
    }

    // Spot-check numerical values of `i.g##c.x` on row 4 (0-based, obs 5: g=2, x=5.5).
    let parsed = parse_factor_varlist("i.g##c.x").unwrap();
    let expanded = expand_design_matrix(session.dataset(), &sample, &parsed, "", true).unwrap();
    let row4: Vec<f64> = expanded.full_columns.iter().map(|c| c[4]).collect();
    assert_eq!(row4, vec![0.0, 1.0, 0.0, 5.5, 0.0, 5.5, 0.0, 1.0]);
}

#[test]
fn duplicate_terms_empty_cells_validation_errors_and_out_of_sample_fitted_design_after_sort() {
    let mut session = make_panel_session();

    // 1. Duplicate continuous (`x x`, `x c.x`) emit `o.x`; duplicate factor `i.g i.g` deduplicates.
    let full_sample = build_estimation_sample(
        &session,
        &SampleRoleSpec {
            required_numeric_vars: vec!["x".to_string(), "g".to_string(), "h".to_string()],
            ..SampleRoleSpec::default()
        },
    )
    .unwrap();

    let dup_x = expand_design_matrix(
        session.dataset(),
        &full_sample,
        &parse_factor_varlist("x x").unwrap(),
        "",
        true,
    )
    .unwrap();
    assert_eq!(
        dup_x.spec.stripes(),
        vec![
            ("".to_string(), "x".to_string()),
            ("".to_string(), "o.x".to_string()),
            ("".to_string(), "_cons".to_string()),
        ]
    );
    assert!(dup_x.spec.columns[1].is_duplicate);
    assert!(dup_x.spec.columns[1].is_omitted);
    assert!(dup_x.full_columns[1].iter().all(|&v| v == 0.0));

    let dup_g = expand_design_matrix(
        session.dataset(),
        &full_sample,
        &parse_factor_varlist("i.g i.g").unwrap(),
        "",
        true,
    )
    .unwrap();
    assert_eq!(
        dup_g.spec.stripes(),
        vec![
            ("".to_string(), "1b.g".to_string()),
            ("".to_string(), "2.g".to_string()),
            ("".to_string(), "3.g".to_string()),
            ("".to_string(), "_cons".to_string()),
        ]
    );

    // 2. Empty interaction cell `(g == 3, h == 2)` gets `3o.g#2o.h` and `is_empty == true`.
    let no_g3h2_sample = build_estimation_sample(
        &session,
        &SampleRoleSpec {
            if_expr: Some("!(g == 3 & h == 2)".to_string()),
            required_numeric_vars: vec!["g".to_string(), "h".to_string()],
            ..SampleRoleSpec::default()
        },
    )
    .unwrap();
    let empty_cell = expand_design_matrix(
        session.dataset(),
        &no_g3h2_sample,
        &parse_factor_varlist("i.g#i.h").unwrap(),
        "",
        true,
    )
    .unwrap();
    assert_eq!(empty_cell.spec.columns[5].stripe.1, "3o.g#2o.h");
    assert!(empty_cell.spec.columns[5].is_empty);
    assert!(empty_cell.spec.columns[5].is_omitted);

    // 3. Fit `i.g##c.x` on `g < 3` only, then sort the dataset in reverse order and evaluate
    //    both in-sample and out-of-sample rows (including unseen level `g == 3` and missing `g`).
    let fit_sample = build_estimation_sample(
        &session,
        &SampleRoleSpec {
            if_expr: Some("g < 3".to_string()),
            required_numeric_vars: vec!["g".to_string(), "x".to_string()],
            ..SampleRoleSpec::default()
        },
    )
    .unwrap();
    let fitted = expand_design_matrix(
        session.dataset(),
        &fit_sample,
        &parse_factor_varlist("i.g##c.x").unwrap(),
        "",
        true,
    )
    .unwrap()
    .spec;
    // Fitted stripes have levels 1 and 2 only: 1b.g, 2.g, x, 1b.g#co.x, 2.g#c.x, _cons.
    assert_eq!(fitted.columns.len(), 6);
    let beta = [0.0, 3.0, 2.0, 0.0, 0.5, 1.0];

    // Add a missing row and sort dataset in reverse x order to prove row-permutation invariance.
    let res = session
        .run_script(
            r#"
replace g = . in 12
gen double neg_x = -x
sort neg_x
"#,
        )
        .expect("sort script");
    assert_eq!(res.rc, 0);

    // After reverse sort by x:
    // - row 0 was obs 12 (g = ., x = 12.5) -> missing under BOTH policies.
    assert_eq!(
        fitted
            .evaluate_xb(session.dataset(), 0, &beta, UnseenLevelPolicy::Zero)
            .unwrap(),
        None
    );
    assert_eq!(
        fitted
            .evaluate_xb(session.dataset(), 0, &beta, UnseenLevelPolicy::Missing)
            .unwrap(),
        None
    );

    // - row 1 was obs 11 (g = 3 [unseen], x = 11.5):
    //   * UnseenLevelPolicy::Missing -> None (missing)
    //   * UnseenLevelPolicy::Zero -> 1.0 + 2.0 * 11.5 = 24.0 (Stata predict, xb semantics)
    assert_eq!(
        fitted
            .evaluate_xb(session.dataset(), 1, &beta, UnseenLevelPolicy::Missing)
            .unwrap(),
        None
    );
    assert_eq!(
        fitted
            .evaluate_xb(session.dataset(), 1, &beta, UnseenLevelPolicy::Zero)
            .unwrap(),
        Some(24.0)
    );

    // - row 2 was obs 10 (g = 2 [fitted], x = 10.5):
    //   1.0 + 3.0*(g==2) + 2.0*10.5 + 0.5*(g==2)*10.5 = 1 + 3 + 21 + 5.25 = 30.25.
    assert_eq!(
        fitted
            .evaluate_xb(session.dataset(), 2, &beta, UnseenLevelPolicy::Missing)
            .unwrap(),
        Some(30.25)
    );

    // 4. Invalid factor variables: negative -> 452, non-integer -> 452, string -> 109.
    let res = session
        .run_script(
            r#"
clear all
set obs 4
gen byte g_neg = _n - 2
gen double g_frac = _n + 0.5
gen str4 g_str = "a"
"#,
        )
        .expect("invalid factor fixture");
    assert_eq!(res.rc, 0);

    let s_neg = build_estimation_sample(
        &session,
        &SampleRoleSpec {
            required_numeric_vars: vec!["g_neg".to_string()],
            ..SampleRoleSpec::default()
        },
    )
    .unwrap();
    let err_neg = expand_design_matrix(
        session.dataset(),
        &s_neg,
        &parse_factor_varlist("i.g_neg").unwrap(),
        "",
        true,
    )
    .unwrap_err();
    assert_eq!(err_neg.rc(), 452);

    let s_frac = build_estimation_sample(
        &session,
        &SampleRoleSpec {
            required_numeric_vars: vec!["g_frac".to_string()],
            ..SampleRoleSpec::default()
        },
    )
    .unwrap();
    let err_frac = expand_design_matrix(
        session.dataset(),
        &s_frac,
        &parse_factor_varlist("i.g_frac").unwrap(),
        "",
        true,
    )
    .unwrap_err();
    assert_eq!(err_frac.rc(), 452);

    let err_str = build_estimation_sample(
        &session,
        &SampleRoleSpec {
            required_numeric_vars: vec!["g_str".to_string()],
            ..SampleRoleSpec::default()
        },
    )
    .unwrap_err();
    assert_eq!(err_str.rc(), 109);
}

#[test]
fn sample_builder_if_in_extended_missings_and_solver_drop_projection_round_trip() {
    let mut session = StataSession::new(".");
    let res = session
        .run_script(
            r#"
clear all
set obs 10
gen double y = _n
gen double x = _n * 2
gen str4 fe = "a"
replace y = . in 3
replace x = .a in 5
replace y = .z in 7
replace fe = "" in 8
"#,
        )
        .expect("sample fixture");
    assert_eq!(res.rc, 0);

    // Active `in 2/9` and `if x > 0` (remember: in Stata `.a > 0` is true, so listwise
    // exclusion must drop row 4 [obs 5, x=.a], row 2 [obs 3, y=.], row 6 [obs 7, y=.z],
    // and row 7 [obs 8, fe=""]).
    let sample = build_estimation_sample(
        &session,
        &SampleRoleSpec {
            if_expr: Some("x > 0".to_string()),
            in_range: Some(InRange {
                start: InBound::Index(2),
                end: InBound::Index(9),
            }),
            required_numeric_vars: vec!["y".to_string(), "x".to_string()],
            required_any_type_vars: vec!["fe".to_string()],
            weight: None,
        },
    )
    .unwrap();

    // 1-based obs kept: 2, 4, 6, 9 -> 0-based rows: [1, 3, 5, 8].
    assert_eq!(sample.kept_rows(), &[1, 3, 5, 8]);
    assert_eq!(sample.n_kept(), 4);

    // Simulate fixreg-core dropping kept indices 1 (orig row 3) and 3 (orig row 8) as singletons/separated.
    let solver_map = sample.project_solver_drops(&[1, 3]).unwrap();
    assert_eq!(solver_map.n_kept(), 4);
    assert_eq!(solver_map.n_solver(), 2);
    assert_eq!(solver_map.solver_to_kept(), &[0, 2]);
    assert_eq!(solver_map.solver_to_original(), &[1, 5]);
    assert_eq!(solver_map.kept_to_solver(0), Some(0));
    assert_eq!(solver_map.kept_to_solver(1), None);
    assert_eq!(solver_map.kept_to_solver(2), Some(1));
    assert_eq!(solver_map.kept_to_solver(3), None);

    // Exact original-row e(sample) mask has `true` ONLY at rows 1 and 5.
    let expected_mask = vec![
        false, true, false, false, false, true, false, false, false, false,
    ];
    assert_eq!(solver_map.esample_mask(), expected_mask);

    // Project a solver-aligned residual vector back to original dataset rows.
    let projected = solver_map
        .project_vector_to_original(&[10.5, -2.25])
        .unwrap();
    assert_eq!(
        projected,
        vec![
            None,
            Some(10.5),
            None,
            None,
            None,
            Some(-2.25),
            None,
            None,
            None,
            None
        ]
    );
}

#[test]
fn weight_validation_excludes_zero_rejects_negative_402_and_nonint_fw_401() {
    let mut session = StataSession::new(".");
    let res = session
        .run_script(
            r#"
clear all
set obs 5
gen double y = _n
gen double x = _n * 2
gen double w_zero = 1
replace w_zero = 0 in 2
replace w_zero = 3 in 4
gen double w_neg = 1
replace w_neg = -0.5 in 3
gen double w_frac = 2
replace w_frac = 2.5 in 4
"#,
        )
        .expect("weight fixture");
    assert_eq!(res.rc, 0);

    // 1. Zero weight (w == 0) is cleanly excluded from kept sample and e(sample).
    let (body, parsed_w) = extract_weight_clause("y x [aw=w_zero] if _n >= 1").unwrap();
    assert_eq!(body, "y x if _n >= 1");
    let w_spec = parsed_w.expect("weight parsed");
    assert_eq!(w_spec.kind, WeightKind::Analytic);
    assert_eq!(w_spec.stata_wexp(), "= w_zero");

    let zero_sample = build_estimation_sample(
        &session,
        &SampleRoleSpec {
            required_numeric_vars: vec!["y".to_string(), "x".to_string()],
            weight: Some(w_spec),
            ..SampleRoleSpec::default()
        },
    )
    .unwrap();
    assert_eq!(zero_sample.kept_rows(), &[0, 2, 3, 4]);
    assert_eq!(zero_sample.weights(), Some(&[1.0, 1.0, 3.0, 1.0][..]));
    assert_eq!(zero_sample.kept_mask(), vec![true, false, true, true, true]);

    // 2. Negative weight (w < 0) in active sample MUST fail with _rc = 402 (never silently dropped).
    for kind in [
        WeightKind::Analytic,
        WeightKind::Probability,
        WeightKind::Frequency,
    ] {
        let err = build_estimation_sample(
            &session,
            &SampleRoleSpec {
                required_numeric_vars: vec!["y".to_string(), "x".to_string()],
                weight: Some(WeightSpec {
                    kind,
                    expr: "w_neg".to_string(),
                }),
                ..SampleRoleSpec::default()
            },
        )
        .unwrap_err();
        assert_eq!(
            err.rc(),
            402,
            "negative weight for {kind:?} must fail with _rc = 402"
        );
        assert!(
            err.to_string().contains("negative weights encountered"),
            "unexpected error message: {err}"
        );
    }

    // Negative weight OUTSIDE active `if` qualifier does NOT trigger 402.
    let excluded_neg = build_estimation_sample(
        &session,
        &SampleRoleSpec {
            if_expr: Some("_n != 3".to_string()),
            required_numeric_vars: vec!["y".to_string(), "x".to_string()],
            weight: Some(WeightSpec {
                kind: WeightKind::Analytic,
                expr: "w_neg".to_string(),
            }),
            ..SampleRoleSpec::default()
        },
    )
    .unwrap();
    assert_eq!(excluded_neg.kept_rows(), &[0, 1, 3, 4]);

    // 3. Non-integer [fw] MUST fail with _rc = 401 (while [aw]/[pw] accept fractional weights).
    let err_fw = build_estimation_sample(
        &session,
        &SampleRoleSpec {
            required_numeric_vars: vec!["y".to_string(), "x".to_string()],
            weight: Some(WeightSpec {
                kind: WeightKind::Frequency,
                expr: "w_frac".to_string(),
            }),
            ..SampleRoleSpec::default()
        },
    )
    .unwrap_err();
    assert_eq!(err_fw.rc(), 401);

    let ok_aw = build_estimation_sample(
        &session,
        &SampleRoleSpec {
            required_numeric_vars: vec!["y".to_string(), "x".to_string()],
            weight: Some(WeightSpec {
                kind: WeightKind::Analytic,
                expr: "w_frac".to_string(),
            }),
            ..SampleRoleSpec::default()
        },
    )
    .unwrap();
    assert_eq!(ok_aw.n_kept(), 5);
}

#[test]
fn timeseries_operators_parse_to_canonical_terms() {
    for (expr, expected) in [
        ("L.x", vec!["L.x"]),
        ("l.x", vec!["L.x"]),
        ("L2.x", vec!["L2.x"]),
        ("F.x", vec!["F.x"]),
        ("F1.x", vec!["F.x"]),
        ("D.x", vec!["D.x"]),
        ("D2.x", vec!["D2.x"]),
        ("S.x", vec!["S.x"]),
        ("i.g#c.L.x", vec!["g", "L.x"]),
        ("D.L.x", vec!["LD.x"]),
        ("L(1/2).x", vec!["L.x", "L2.x"]),
    ] {
        let parsed = parse_factor_varlist(expr)
            .unwrap_or_else(|e| panic!("time-series term `{expr}` must parse, got {e}"));
        assert_eq!(
            parsed.referenced_variables(),
            expected,
            "time-series term `{expr}` must expand to canonical operator names"
        );
    }
    let interaction = parse_factor_varlist("i.g#c.L.x").unwrap();
    assert_eq!(interaction.terms.len(), 1);
    assert_eq!(interaction.terms[0].atoms.len(), 2);
    assert_eq!(parse_factor_varlist("L(1/2).x").unwrap().terms.len(), 2);
}
