//! Fast offline unit & contract tests for the clean-room docs-grounded Tier-2 fuzz harness. The
//! live fuzz run is the `rustata-doc-fuzz` binary.
//!
//! All tests execute offline in < 2 seconds during `.githooks/pre-push` without
//! invoking `stata-se`.

use std::collections::{BTreeMap, BTreeSet};

use rustata_stata_test::doc_fuzz::{
    CaseObservation, CaseOutcome, ColumnOracle, CompareOptions, DEFAULT_SEED, DatasetOracleSummary,
    FuzzBatch, FuzzConfig, FuzzMode, FuzzReport, OracleCell, OraclePlan, SpecCatalog, SpecError,
    StressAxis, Suite, SuiteSelector, compare_case_observations, generate_cases,
    parse_and_validate_spec, run_fuzz,
};
use rustata_stata_test::rustata_adapter::RustataEngine;
use rustata_stata_test::schema::{MissingTag, NumericCell, ScalarValue, StripedMatrix};

#[test]
fn checked_in_ssc_specs_load_and_pass_zero_prose_guard() {
    let ssc_dir = SpecCatalog::default_ssc_specs_dir()
        .expect("crates/rustata-stata-test/doc_specs/ssc must exist in workspace");
    let catalog = SpecCatalog::load_ssc_dir(&ssc_dir)
        .expect("all checked-in SSC specs must deserialize and pass zero-prose validation");

    for required in ["ivreg2", "ivreghdfe", "reghdfe", "ppmlhdfe", "binscatter"] {
        let spec = catalog
            .get(required)
            .unwrap_or_else(|| panic!("missing checked-in SSC spec {required:?}"));
        assert_eq!(spec.manual, "ssc");
        assert!(
            !spec.options.is_empty(),
            "SSC spec {required} should declare options"
        );
    }
    assert_eq!(catalog.len(), 5);
}

#[test]
fn all_step1_base_specs_deserialize_cleanly_when_present() {
    let Some(base_dir) = SpecCatalog::default_base_specs_dir() else {
        return;
    };
    if !base_dir.is_dir() {
        // Host without ~/.cache/rustata-doc-specs/v1/commands: offline SSC-only still works.
        return;
    }
    let ssc_dir = SpecCatalog::default_ssc_specs_dir();
    let catalog = SpecCatalog::load(Some(&base_dir), ssc_dir.as_deref(), true)
        .expect("all 83 Step 1 base specs + 5 SSC specs must deserialize with zero schema drift");

    assert!(
        catalog.len() >= 88,
        "expected >= 88 specs (83 base + 5 SSC), got {}",
        catalog.len()
    );

    // Every named suite must resolve every declared command.
    for suite in Suite::CONCRETE {
        let selected = catalog
            .select(&SuiteSelector::Suite(suite))
            .unwrap_or_else(|e| panic!("suite {suite} failed to resolve: {e}"));
        assert_eq!(
            selected.len(),
            suite.command_safe_names().len(),
            "suite {suite} missing one or more specs"
        );
    }

    // Individual `cmd:` selector supports spaces, underscores, abbrevs, and aliases.
    for query in [
        "cmd:ivreg2",
        "cmd:regress",
        "cmd:rolling",
        "cmd:import_delimited",
        "cmd:import delimited",
        "cmd:bysort",
        "cmd:twoway_lfitci",
    ] {
        let sel = SuiteSelector::parse(query).expect("valid selector");
        let specs = catalog
            .select(&sel)
            .unwrap_or_else(|e| panic!("selector {query} failed: {e}"));
        assert_eq!(specs.len(), 1);
    }
}

#[test]
fn zero_prose_validator_fails_closed_on_prose_or_schema_drift() {
    let base_valid = r#"{
      "schema_version": "1.0",
      "command": "dummycmd",
      "safe_name": "dummycmd",
      "manual": "ssc",
      "toc_title": "dummycmd",
      "page_range": [],
      "min_abbrev": "dummy",
      "aliases": [],
      "syntax_flags": {
        "allows_by": false,
        "allows_if": true,
        "allows_in": true,
        "allowed_weights": ["fw", "aw"],
        "allows_factor_vars": true,
        "allows_ts_ops": false,
        "allowed_prefixes": []
      },
      "subcommands": [],
      "options": [
        {"name": "robust", "min_abbrev": "r", "arg_kind": "flag", "group": "SE"}
      ],
      "option_groups_referenced": [],
      "stored_results": {
        "result_class": "e",
        "scalars": ["N", "F"],
        "macros": ["cmd"],
        "matrices": ["b", "V"],
        "functions": ["sample"]
      },
      "postestimation_commands": [],
      "boundary_tags": ["valid_snake_case_tag"]
    }"#;
    parse_and_validate_spec(base_valid, "valid.json").expect("baseline valid spec must pass");

    // 1. >= 5 spaces rejected as prose.
    let too_many_spaces = base_valid.replace(
        "\"valid_snake_case_tag\"",
        "\"this string has five or more spaces here\"",
    );
    assert!(matches!(
        parse_and_validate_spec(&too_many_spaces, "spaces.json"),
        Err(SpecError::ProseViolation { .. })
    ));

    // 2. Copyright / StataCorp prose marker rejected even with < 5 spaces.
    let copyright = base_valid.replace("\"valid_snake_case_tag\"", "\"StataCorp manual\"");
    assert!(matches!(
        parse_and_validate_spec(&copyright, "copyright.json"),
        Err(SpecError::ProseViolation { .. })
    ));

    // 3. Newline / multi-sentence punctuation rejected.
    let sentence = base_valid.replace("\"valid_snake_case_tag\"", "\"Fits OLS. See\"");
    assert!(matches!(
        parse_and_validate_spec(&sentence, "sentence.json"),
        Err(SpecError::ProseViolation { .. })
    ));

    // 4. Unknown field rejected (`deny_unknown_fields`).
    let unknown_field = base_valid.replace(
        "\"boundary_tags\": [\"valid_snake_case_tag\"]",
        "\"boundary_tags\": [], \"description\": \"nope\"",
    );
    assert!(matches!(
        parse_and_validate_spec(&unknown_field, "unknown.json"),
        Err(SpecError::Json { .. })
    ));

    // 5. Option min_abbrev not a prefix of option name rejected.
    let bad_abbrev = base_valid.replace("\"min_abbrev\": \"r\"", "\"min_abbrev\": \"z\"");
    assert!(matches!(
        parse_and_validate_spec(&bad_abbrev, "bad_abbrev.json"),
        Err(SpecError::Malformed { .. })
    ));
}

#[test]
fn deterministic_seeded_generation_and_stress_matrix_coverage() {
    let catalog = SpecCatalog::load_default().expect("load_default succeeds");

    // Verify deterministic byte-identical generation across every available suite.
    let suites_to_check: Vec<Suite> = if catalog.len() >= 88 {
        Suite::CONCRETE.to_vec()
    } else {
        vec![Suite::Iv]
    };

    let mut all_axes_seen: BTreeSet<StressAxis> = BTreeSet::new();
    let mut saw_known_1e8_flag = false;

    for suite in &suites_to_check {
        let sel = SuiteSelector::Suite(*suite);
        let run_a = generate_cases(&catalog, &sel, DEFAULT_SEED, 40)
            .unwrap_or_else(|e| panic!("gen A for {suite} failed: {e}"));
        let run_b = generate_cases(&catalog, &sel, DEFAULT_SEED, 40)
            .unwrap_or_else(|e| panic!("gen B for {suite} failed: {e}"));
        let run_other_seed = generate_cases(&catalog, &sel, DEFAULT_SEED + 1, 40)
            .unwrap_or_else(|e| panic!("gen other seed for {suite} failed: {e}"));

        assert_eq!(run_a.len(), 40);
        let scripts_a: Vec<String> = run_a.iter().map(|c| c.self_contained_do()).collect();
        let scripts_b: Vec<String> = run_b.iter().map(|c| c.self_contained_do()).collect();
        let scripts_c: Vec<String> = run_other_seed
            .iter()
            .map(|c| c.self_contained_do())
            .collect();
        assert_eq!(
            scripts_a, scripts_b,
            "suite {suite} must produce byte-identical .do scripts for identical seeds"
        );
        assert_ne!(
            scripts_a, scripts_c,
            "suite {suite} should vary case order/combinations across distinct seeds"
        );

        let batches_a = FuzzBatch::pack(run_a.clone(), 16);
        let batches_b = FuzzBatch::pack(run_b, 16);
        assert_eq!(batches_a.len(), batches_b.len());

        for case in &run_a {
            for &ax in &case.stress_axes {
                all_axes_seen.insert(ax);
            }
            saw_known_1e8_flag |= case.oracle.known_stata_ols_1e8_cancellation;
        }
    }

    // Verify IV suite always hits core IV adversarial stress axes.
    assert!(all_axes_seen.contains(&StressAxis::WeightsXVce));
    assert!(all_axes_seen.contains(&StressAxis::TwoWayClusterOrder));
    assert!(all_axes_seen.contains(&StressAxis::PsdAdjustment));
    assert!(all_axes_seen.contains(&StressAxis::Rescale1eMinus8));
    assert!(all_axes_seen.contains(&StressAxis::FactorVarOps));
    assert!(all_axes_seen.contains(&StressAxis::CrossListFactorVars));
    assert!(all_axes_seen.contains(&StressAxis::PartialClusterSavefirst));
    assert!(all_axes_seen.contains(&StressAxis::RedundantAbsorb));
    assert!(all_axes_seen.contains(&StressAxis::InvalidOptionReject));
    assert!(all_axes_seen.contains(&StressAxis::OptionAbbrev));

    if catalog.len() >= 88 {
        // Full 7-suite matrix covers every remaining stress axis.
        let ols_big = generate_cases(
            &catalog,
            &SuiteSelector::Suite(Suite::Ols),
            DEFAULT_SEED,
            120,
        )
        .expect("ols gen");
        let mle_big = generate_cases(
            &catalog,
            &SuiteSelector::Suite(Suite::Mle),
            DEFAULT_SEED,
            120,
        )
        .expect("mle gen");
        let data_big = generate_cases(
            &catalog,
            &SuiteSelector::Suite(Suite::Data),
            DEFAULT_SEED,
            100,
        )
        .expect("data gen");
        for c in ols_big.iter().chain(&mle_big).chain(&data_big) {
            for &ax in &c.stress_axes {
                all_axes_seen.insert(ax);
            }
            saw_known_1e8_flag |= c.oracle.known_stata_ols_1e8_cancellation;
        }
        assert!(all_axes_seen.contains(&StressAxis::Leverage1));
        assert!(all_axes_seen.contains(&StressAxis::Separation));
        assert!(all_axes_seen.contains(&StressAxis::ExtendedMissings));
        assert!(all_axes_seen.contains(&StressAxis::UnicodeStrings));
        assert!(all_axes_seen.contains(&StressAxis::ExactFit));
        assert!(all_axes_seen.contains(&StressAxis::SmallN));
        assert!(all_axes_seen.contains(&StressAxis::Ties));
        assert!(all_axes_seen.contains(&StressAxis::Rescale1e8));
        assert!(
            saw_known_1e8_flag,
            "OLS 1e8 rescale case must flag known_stata_ols_1e8_cancellation"
        );
    }
}

#[test]
fn oracle_plan_captures_full_documented_results_and_comparator_detects_all_diff_classes() {
    let catalog = SpecCatalog::load_default().expect("load catalog");
    let iv_spec = catalog.get("ivreg2").expect("ivreg2 spec");
    let iv_plan = OraclePlan::from_spec(iv_spec);
    for key in [
        "e(F)",
        "e(Fp)",
        "e(widstat)",
        "e(cdf)",
        "e(idstat)",
        "e(idp)",
        "e(j)",
        "e(jp)",
        "e(N)",
        "e(vce)",
    ] {
        assert!(
            iv_plan.scalar_keys.contains(key),
            "ivreg2 OraclePlan must include {key}"
        );
    }
    assert!(iv_plan.matrix_keys.contains("e(b)"));
    assert!(iv_plan.matrix_keys.contains("e(V)"));
    assert!(iv_plan.check_e_sample);

    if let Some(lpoly_spec) = catalog.get("lpoly") {
        let lp_plan = OraclePlan::from_spec(lpoly_spec);
        assert!(lp_plan.scalar_keys.contains("r(pwidth)"));
        assert!(lp_plan.scalar_keys.contains("r(ngrid)"));
    }

    // 1. rc=199 fails by default, skips ONLY with ignore_unimplemented=true.
    let base_obs = CaseObservation {
        observed_rc: 0,
        completed: true,
        scalars: BTreeMap::from([
            ("e(N)".to_string(), ScalarValue::Float(60.0)),
            ("e(Fp)".to_string(), ScalarValue::Float(0.0123)),
            (
                "e(chi2type)".to_string(),
                ScalarValue::String("Wald".into()),
            ),
        ]),
        matrices: BTreeMap::from([(
            "e(b)".to_string(),
            StripedMatrix {
                rows: 1,
                cols: 2,
                row_stripes: vec![("".into(), "y1".into())],
                col_stripes: vec![("".into(), "x1".into()), ("".into(), "_cons".into())],
                values: vec![NumericCell::Finite(1.5), NumericCell::Finite(0.25)],
            },
        )]),
        sample: Some(vec![true, true, false]),
        dataset: Some(DatasetOracleSummary {
            n_obs: 3,
            columns: vec![ColumnOracle::new(
                "g".to_string(),
                false,
                vec![
                    OracleCell::Finite(1.0),
                    OracleCell::Missing(MissingTag::A),
                    OracleCell::Missing(MissingTag::Z),
                ],
            )],
        }),
        follow_up: None,
    };

    let mut plan = iv_plan.clone();
    plan.check_dataset = true;

    let mut unimpl_cand = base_obs.clone();
    unimpl_cand.observed_rc = 199;
    let strict_live = CompareOptions::live();
    assert!(matches!(
        compare_case_observations(&base_obs, &unimpl_cand, &plan, &strict_live),
        CaseOutcome::Fail { .. }
    ));
    let mut skip_opts = CompareOptions::live();
    skip_opts.ignore_unimplemented = true;
    assert!(matches!(
        compare_case_observations(&base_obs, &unimpl_cand, &plan, &skip_opts),
        CaseOutcome::SkippedUnimplemented {
            ref_rc: 0,
            cand_rc: 199
        }
    ));

    // 2. Extended missing tag mismatch (.a vs .b) detected in dataset oracle!
    let mut bad_tag_cand = base_obs.clone();
    bad_tag_cand.dataset = Some(DatasetOracleSummary {
        n_obs: 3,
        columns: vec![ColumnOracle::new(
            "g".to_string(),
            false,
            vec![
                OracleCell::Finite(1.0),
                OracleCell::Missing(MissingTag::B),
                OracleCell::Missing(MissingTag::Z),
            ],
        )],
    });
    match compare_case_observations(
        &base_obs,
        &bad_tag_cand,
        &plan,
        &CompareOptions::equivalence(),
    ) {
        CaseOutcome::Fail {
            diffs,
            failure_signature,
        } => {
            assert!(diffs.iter().any(|d| d.category == "dataset_missing_tag"));
            assert!(failure_signature.contains("dataset_missing_tag"));
        }
        other => panic!("expected Fail on .a vs .b missing tag, got {other:?}"),
    }

    // 3. Matrix col_stripes mismatch detected!
    let mut bad_stripe_cand = base_obs.clone();
    bad_stripe_cand
        .matrices
        .get_mut("e(b)")
        .unwrap()
        .col_stripes[0] = ("".into(), "o.x1".into());
    match compare_case_observations(
        &base_obs,
        &bad_stripe_cand,
        &plan,
        &CompareOptions::equivalence(),
    ) {
        CaseOutcome::Fail { diffs, .. } => {
            assert!(diffs.iter().any(|d| d.category == "matrix_colstripes"));
        }
        other => panic!("expected colstripes failure, got {other:?}"),
    }

    // 4. Clustering groups identical (command, signature) and keeps shortest minimal repro.
    let cases = generate_cases(
        &catalog,
        &SuiteSelector::Command("ivreg2".to_string()),
        DEFAULT_SEED,
        4,
    )
    .expect("gen 4 ivreg2 cases");
    let fake_results = vec![
        (
            cases[0].clone(),
            CaseOutcome::Fail {
                diffs: vec![],
                failure_signature: "scalar_value:e(Fp)".to_string(),
            },
        ),
        (
            cases[1].clone(),
            CaseOutcome::Fail {
                diffs: vec![],
                failure_signature: "scalar_value:e(Fp)".to_string(),
            },
        ),
        (cases[2].clone(), CaseOutcome::Pass),
    ];
    let rep = FuzzReport::build(
        "live".into(),
        "cmd:ivreg2".into(),
        DEFAULT_SEED,
        "stata-se".into(),
        "rustata-cli".into(),
        1e-6,
        1e-8,
        false,
        false,
        32,
        1,
        1,
        0.5,
        &fake_results,
    );
    assert_eq!(rep.failed, 2);
    assert_eq!(rep.passed, 1);
    assert_eq!(rep.failure_clusters.len(), 1);
    assert_eq!(rep.failure_clusters[0].count, 2);
    let expected_shortest = cases[0]
        .self_contained_do()
        .len()
        .min(cases[1].self_contained_do().len());
    assert_eq!(
        rep.failure_clusters[0].minimal_repro_do.len(),
        expected_shortest
    );
}

#[test]
fn offline_diff_and_mt_self_equivalence_end_to_end() {
    let cli = RustataEngine::new()
        .cli_binary()
        .expect("rustata-cli must be buildable/provisionable for offline diff/mt self-check");

    // 1. `--mode diff` comparing rustata-cli against itself on 6 IV cases -> 0 diffs!
    let diff_cfg = FuzzConfig {
        mode: FuzzMode::Diff,
        selector: SuiteSelector::Command("ivreg2".to_string()),
        seed: DEFAULT_SEED,
        cases: 6,
        batch_size: 6,
        jobs: 1,
        threads: 1,
        rtol: 1e-12,
        atol: 1e-12,
        ignore_unimplemented: false,
        strict_macros: true,
        timeout_secs: 60,
        candidate_bin: cli.clone(),
        baseline_bin: Some(cli.clone()),
        stata_bin: None,
        specs_dir: None,
        ssc_dir: None,
        report_json: None,
        max_clusters_printed: 5,
    };
    let diff_report = run_fuzz(&diff_cfg).expect("diff self-check must execute cleanly");
    assert!(
        diff_report.is_pass(),
        "diff mode self-check must have 0 diffs:\n{}",
        diff_report.render_terminal(5)
    );
    assert_eq!(diff_report.passed, 6);

    // 2. `--mode mt` comparing RAYON_NUM_THREADS=1 vs RAYON_NUM_THREADS=2 -> 0 diffs!
    let mt_cfg = FuzzConfig {
        mode: FuzzMode::Mt,
        selector: SuiteSelector::Command("reghdfe".to_string()),
        seed: DEFAULT_SEED,
        cases: 6,
        batch_size: 6,
        jobs: 1,
        threads: 2,
        rtol: 1e-12,
        atol: 1e-12,
        ignore_unimplemented: false,
        strict_macros: true,
        timeout_secs: 60,
        candidate_bin: cli,
        baseline_bin: None,
        stata_bin: None,
        specs_dir: None,
        ssc_dir: None,
        report_json: None,
        max_clusters_printed: 5,
    };
    let mt_report = run_fuzz(&mt_cfg).expect("mt self-check must execute cleanly");
    assert!(
        mt_report.is_pass(),
        "mt mode (1t vs 2t) must be deterministic with 0 diffs:\n{}",
        mt_report.render_terminal(5)
    );
    assert_eq!(mt_report.passed, 6);
}

/// A catalog with a bare spec for each of `commands`. The full base specs sit in a per-machine
/// cache that a fresh checkout does not have, so an offline test cannot rely on them.
fn catalog_with_bare_specs(commands: &[&str]) -> SpecCatalog {
    let dir = tempfile::tempdir().expect("tempdir");
    for command in commands {
        let safe_name = command.replace(' ', "_");
        let spec = serde_json::json!({
            "schema_version": "1.0",
            "command": command,
            "safe_name": safe_name,
            "manual": "test",
            "toc_title": command,
            "min_abbrev": command,
            "syntax_flags": {
                "allows_by": false,
                "allows_if": false,
                "allows_in": false,
                "allows_factor_vars": false,
                "allows_ts_ops": false,
            },
            "stored_results": { "result_class": "none" },
        });
        std::fs::write(
            dir.path().join(format!("{safe_name}.json")),
            spec.to_string(),
        )
        .expect("write bare spec");
    }
    SpecCatalog::load(Some(dir.path()), None, true).expect("load bare specs")
}

#[test]
fn minimal_repro_do_embeds_auxiliary_csv_tsv_and_shapefile_bytes_standalone() {
    use rustata_kernel::session::StataSession;
    use rustata_stata_test::doc_fuzz::fixtures::stage_auxiliary_files_for_command;

    let cat = catalog_with_bare_specs(&["import delimited", "spshape2dta"]);

    // 1. import delimited: CSV/TSV fixture bytes are embedded and standalone-runnable in an empty tempdir.
    let imp_cases = generate_cases(
        &cat,
        &SuiteSelector::Command("import delimited".into()),
        DEFAULT_SEED,
        6,
    )
    .expect("generate import delimited cases");
    let expected_imp = stage_auxiliary_files_for_command("import_delimited");
    let comma_case = imp_cases
        .iter()
        .find(|c| c.target_cmd.contains("__fz_in_comma.csv"))
        .expect("at least one import delimited case uses __fz_in_comma.csv");
    let repro_csv = comma_case.self_contained_do();
    assert!(
        repro_csv.contains("__fz_in_comma.csv") && repro_csv.contains("fopen("),
        "repro must materialize __fz_in_comma.csv:\n{repro_csv}"
    );
    let tmp_csv = tempfile::tempdir().expect("tempdir");
    let mut sess_csv = StataSession::new(tmp_csv.path());
    sess_csv
        .run_script(&repro_csv)
        .expect("import delimited self_contained_do must run cleanly in an empty dir");
    assert_eq!(
        std::fs::read(tmp_csv.path().join("__fz_in_comma.csv")).expect("csv materialized"),
        expected_imp["__fz_in_comma.csv"],
        "materialized CSV bytes (including UTF-8 café/naïve/東京/Ωmega) must match byte-for-byte"
    );

    // 2. spshape2dta: binary ESRI .shp + .dbf bytes (including NULs & IEEE-754 floats) are embedded
    // and materialize byte-for-byte in an empty tempdir.
    let gis_cases = generate_cases(
        &cat,
        &SuiteSelector::Command("spshape2dta".into()),
        DEFAULT_SEED,
        2,
    )
    .expect("generate spshape2dta cases");
    let expected_gis = stage_auxiliary_files_for_command("spshape2dta");
    let repro_gis = gis_cases[0].self_contained_do();
    assert!(
        repro_gis.contains("__fz_pts.shp") && repro_gis.contains("__fz_pts.dbf"),
        "repro must materialize both .shp and .dbf:\n{repro_gis}"
    );
    let tmp_gis = tempfile::tempdir().expect("tempdir");
    let mut sess_gis = StataSession::new(tmp_gis.path());
    sess_gis
        .run_script(&repro_gis)
        .expect("spshape2dta self_contained_do must run cleanly in an empty dir");
    assert_eq!(
        std::fs::read(tmp_gis.path().join("__fz_pts.shp")).expect("shp materialized"),
        expected_gis["__fz_pts.shp"],
        "materialized binary .shp bytes must match byte-for-byte"
    );
    assert_eq!(
        std::fs::read(tmp_gis.path().join("__fz_pts.dbf")).expect("dbf materialized"),
        expected_gis["__fz_pts.dbf"],
        "materialized binary .dbf bytes must match byte-for-byte"
    );
}
