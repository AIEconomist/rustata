use std::collections::BTreeMap;

use rustata_stata_test::{
    CapturedObservation, CellValue, DatasetSnapshot, DiffCase, DifferentialEngine,
    DifferentialError, ExecutionMode, GoldenSnapshot, GoldenStore, MissingTag, NumericCell,
    ScalarValue, StataStorageType, StripedMatrix, VariableSnapshot, assert_parity,
    run_differential_case, scalar_key, validate_do_script,
};
use tempfile::TempDir;

struct StaticEngine {
    engine_name: &'static str,
    observation: CapturedObservation,
}

impl DifferentialEngine for StaticEngine {
    fn name(&self) -> &str {
        self.engine_name
    }

    fn execute(&self, _case: &DiffCase) -> Result<CapturedObservation, DifferentialError> {
        Ok(self.observation.clone())
    }
}

fn sample_dataset() -> DatasetSnapshot {
    let mut value_labels = BTreeMap::new();
    let mut region_labels = BTreeMap::new();
    region_labels.insert(1, "North".to_string());
    region_labels.insert(2, "South".to_string());
    value_labels.insert("region_lbl".to_string(), region_labels);

    let mut characteristics = BTreeMap::new();
    characteristics.insert(
        ("_dta".to_string(), "_TSpanel".to_string()),
        "id".to_string(),
    );
    characteristics.insert(
        ("_dta".to_string(), "_TStvar".to_string()),
        "year".to_string(),
    );
    characteristics.insert(
        ("y".to_string(), "note1".to_string()),
        "synthetic outcome".to_string(),
    );

    DatasetSnapshot {
        dataset_label: Some("Synthetic Panel".to_string()),
        n_obs: 3,
        variables: vec![
            VariableSnapshot {
                name: "id".to_string(),
                storage_type: StataStorageType::Int,
                label: Some("Unit ID".to_string()),
                display_format: "%8.0g".to_string(),
                value_label_name: None,
                values: vec![
                    CellValue::Numeric(NumericCell::Finite(1.0)),
                    CellValue::Numeric(NumericCell::Finite(1.0)),
                    CellValue::Numeric(NumericCell::Finite(2.0)),
                ],
            },
            VariableSnapshot {
                name: "year".to_string(),
                storage_type: StataStorageType::Int,
                label: Some("Calendar Year".to_string()),
                display_format: "%9.0g".to_string(),
                value_label_name: None,
                values: vec![
                    CellValue::Numeric(NumericCell::Finite(2020.0)),
                    CellValue::Numeric(NumericCell::Finite(2021.0)),
                    CellValue::Numeric(NumericCell::Finite(2020.0)),
                ],
            },
            VariableSnapshot {
                name: "y".to_string(),
                storage_type: StataStorageType::Double,
                label: Some("Outcome".to_string()),
                display_format: "%10.0g".to_string(),
                value_label_name: None,
                values: vec![
                    CellValue::Numeric(NumericCell::Finite(1.25)),
                    CellValue::Numeric(NumericCell::Missing(MissingTag::Dot)),
                    CellValue::Numeric(NumericCell::Missing(MissingTag::A)),
                ],
            },
            VariableSnapshot {
                name: "region".to_string(),
                storage_type: StataStorageType::Byte,
                label: Some("Region".to_string()),
                display_format: "%8.0g".to_string(),
                value_label_name: Some("region_lbl".to_string()),
                values: vec![
                    CellValue::Numeric(NumericCell::Finite(1.0)),
                    CellValue::Numeric(NumericCell::Finite(2.0)),
                    CellValue::Numeric(NumericCell::Missing(MissingTag::Z)),
                ],
            },
            VariableSnapshot {
                name: "tag".to_string(),
                storage_type: StataStorageType::Str(8),
                label: None,
                display_format: "%9s".to_string(),
                value_label_name: None,
                values: vec![
                    CellValue::Str("alpha".to_string()),
                    CellValue::Str(String::new()),
                    CellValue::Str("beta".to_string()),
                ],
            },
            VariableSnapshot {
                name: "blob".to_string(),
                storage_type: StataStorageType::StrL,
                label: Some("Long payload".to_string()),
                display_format: "%9s".to_string(),
                value_label_name: None,
                values: vec![
                    CellValue::StrLText("text payload".to_string()),
                    CellValue::StrLBinary(vec![0, 1, 2, 255]),
                    CellValue::StrLText(String::new()),
                ],
            },
        ],
        value_labels,
        characteristics,
        sort_keys: Vec::new(),
        unordered_tie_keys: None,
    }
}

fn sample_observation() -> CapturedObservation {
    let mut scalars = BTreeMap::new();
    scalars.insert(scalar_key::e("N"), ScalarValue::Float(3.0));
    scalars.insert(scalar_key::r("N"), ScalarValue::Float(10.0));
    scalars.insert(scalar_key::e("r2"), ScalarValue::Float(0.75));
    scalars.insert(
        scalar_key::e("cmd"),
        ScalarValue::String("regress".to_string()),
    );
    scalars.insert(scalar_key::r("max"), ScalarValue::Missing(MissingTag::Dot));

    let mut matrices = BTreeMap::new();
    matrices.insert(
        "e(b)".to_string(),
        StripedMatrix::new(
            1,
            2,
            vec![(String::new(), "y1".to_string())],
            vec![
                (String::new(), "x".to_string()),
                (String::new(), "_cons".to_string()),
            ],
            vec![NumericCell::Finite(2.0), NumericCell::Finite(0.5)],
        ),
    );
    matrices.insert(
        "e(V)".to_string(),
        StripedMatrix::new(
            2,
            2,
            vec![
                (String::new(), "x".to_string()),
                (String::new(), "_cons".to_string()),
            ],
            vec![
                (String::new(), "x".to_string()),
                (String::new(), "_cons".to_string()),
            ],
            vec![
                NumericCell::Finite(0.04),
                NumericCell::Finite(-0.01),
                NumericCell::Finite(-0.01),
                NumericCell::Finite(0.09),
            ],
        ),
    );

    CapturedObservation {
        observed_rc: 0,
        scalars,
        matrices,
        sample: Some(vec![true, false, true]),
        dataset: Some(sample_dataset()),
        stdout: "ok\n".to_string(),
        output_files: BTreeMap::new(),
        completed: true,
    }
}

fn sample_case() -> DiffCase {
    DiffCase::new("sample_case", "display 1 + 1\n* @OBSERVE\n")
        .require_scalars([
            scalar_key::e("N"),
            scalar_key::r("N"),
            scalar_key::e("r2"),
            scalar_key::e("cmd"),
            scalar_key::r("max"),
        ])
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .compare_dataset(true)
        .compare_stdout(true)
}

#[test]
fn identical_observations_pass_parity() {
    let case = sample_case();
    let reference = sample_observation();
    let candidate = reference.clone();
    assert_parity(&case, &reference, &candidate).expect("identical observations should pass");
}

#[test]
fn negative_1_mutated_missing_tag_and_absent_vs_missing_fail_parity() {
    let case = sample_case();
    let reference = sample_observation();

    // Mutate `.` to `.a` in a scalar.
    let mut cand_scalar_tag = reference.clone();
    cand_scalar_tag
        .scalars
        .insert(scalar_key::r("max"), ScalarValue::Missing(MissingTag::A));
    let err = assert_parity(&case, &reference, &cand_scalar_tag)
        .expect_err("mutated scalar missing tag . vs .a must fail");
    assert!(err.to_string().contains("missing tag mismatch"));

    // Absent scalar vs present `.`.
    let mut cand_scalar_absent = reference.clone();
    cand_scalar_absent.scalars.remove(&scalar_key::r("max"));
    let err = assert_parity(&case, &reference, &cand_scalar_absent)
        .expect_err("absent scalar vs missing . must fail");
    assert!(err.to_string().contains("absent in candidate"));

    // Mutate `.a` to `.b` in dataset variable `y`.
    let mut cand_cell_tag = reference.clone();
    let y_var = cand_cell_tag
        .dataset
        .as_mut()
        .unwrap()
        .variables
        .iter_mut()
        .find(|v| v.name == "y")
        .unwrap();
    y_var.values[2] = CellValue::Numeric(NumericCell::Missing(MissingTag::B));
    let err = assert_parity(&case, &reference, &cand_cell_tag)
        .expect_err("mutated dataset missing tag .a vs .b must fail");
    assert!(err.to_string().contains("missing tag mismatch"));
}

#[test]
fn negative_2_altered_or_reordered_matrix_stripe_fails_parity() {
    let case = sample_case();
    let reference = sample_observation();

    // Alter equation name on one stripe.
    let mut cand_altered = reference.clone();
    cand_altered.matrices.get_mut("e(b)").unwrap().col_stripes[0].0 = "eq1".to_string();
    let err = assert_parity(&case, &reference, &cand_altered)
        .expect_err("altered matrix stripe equation must fail");
    assert!(err.to_string().contains("col_stripes"));

    // Reorder column stripes (and values) on e(b).
    let mut cand_reordered = reference.clone();
    let eb = cand_reordered.matrices.get_mut("e(b)").unwrap();
    eb.col_stripes.swap(0, 1);
    eb.values.swap(0, 1);
    let err = assert_parity(&case, &reference, &cand_reordered)
        .expect_err("reordered matrix stripes must fail");
    assert!(err.to_string().contains("col_stripes"));
}

#[test]
fn negative_3_one_engine_rc_differs_from_expected_rc_fails_parity() {
    let case = sample_case();
    let reference = sample_observation();
    let mut candidate = reference.clone();
    candidate.observed_rc = 111;

    let err = assert_parity(&case, &reference, &candidate)
        .expect_err("candidate _rc != expected_rc must fail");
    assert!(err.to_string().contains("observed_rc"));
}

#[test]
fn negative_4_both_engines_same_unexpected_nonzero_rc_fails_parity() {
    let case = sample_case(); // expected_rc == 0
    let mut reference = sample_observation();
    reference.observed_rc = 198;
    let mut candidate = sample_observation();
    candidate.observed_rc = 198;

    let err = assert_parity(&case, &reference, &candidate)
        .expect_err("both engines returning unexpected 198 when expected_rc=0 must fail");
    let msg = err.to_string();
    assert!(msg.contains("expected_rc=0"));
    assert!(msg.contains("198"));
}

#[test]
fn negative_5_both_engines_omitting_required_matrix_when_expected_rc_zero_fails_parity() {
    let case = sample_case();
    let mut reference = sample_observation();
    let mut candidate = sample_observation();
    reference.matrices.remove("e(b)");
    candidate.matrices.remove("e(b)");

    let err = assert_parity(&case, &reference, &candidate)
        .expect_err("omitting required e(b) in both engines when expected_rc=0 must fail");
    assert!(err.to_string().contains("matrices[e(b)]"));
    assert!(err.to_string().contains("absent in both"));
}

#[test]
fn negative_6_removing_only_tstvar_characteristic_fails_parity() {
    let case = sample_case();
    let reference = sample_observation();
    let mut candidate = reference.clone();
    let removed = candidate
        .dataset
        .as_mut()
        .unwrap()
        .characteristics
        .remove(&("_dta".to_string(), "_TStvar".to_string()));
    assert!(removed.is_some());

    let err = assert_parity(&case, &reference, &candidate)
        .expect_err("removing _dta[_TStvar] must fail parity");
    assert!(err.to_string().contains("_dta[_TStvar]"));
}

#[test]
fn negative_7_altering_variable_label_or_display_format_fails_parity() {
    let case = sample_case();
    let reference = sample_observation();

    let mut cand_label = reference.clone();
    cand_label.dataset.as_mut().unwrap().variables[2].label = Some("Different Label".to_string());
    let err = assert_parity(&case, &reference, &cand_label)
        .expect_err("altered variable label must fail parity");
    assert!(err.to_string().contains(".label"));

    let mut cand_fmt = reference.clone();
    cand_fmt.dataset.as_mut().unwrap().variables[2].display_format = "%9.2f".to_string();
    let err = assert_parity(&case, &reference, &cand_fmt)
        .expect_err("altered display format must fail parity");
    assert!(err.to_string().contains(".display_format"));
}

#[test]
fn negative_8_clean_room_guard_rejects_forbidden_inputs_and_allows_legitimate_bang_ops() {
    for bad in [
        "viewsource regress.ado\n* @OBSERVE\n",
        "* comment mentioning viewsource\n* @OBSERVE\n",
        "which reghdfe\n* @OBSERVE\n",
        "capture which ivreg2\n* @OBSERVE\n",
        "set trace on\n* @OBSERVE\n",
        "set tr on\n* @OBSERVE\n",
        "!whoami\n* @OBSERVE\n",
        "quietly: !ls -la\n* @OBSERVE\n",
        "shell uname -a\n* @OBSERVE\n",
        "display \"/usr/local/stata19\"\n* @OBSERVE\n",
    ] {
        let err =
            validate_do_script(bad).expect_err(&format!("clean-room guard must reject: {bad:?}"));
        assert!(matches!(err, DifferentialError::CleanRoomViolation { .. }));
    }

    // Legitimate Stata expressions using `!` and `!=` must pass.
    let ok_script = "\
generate z = x if x != 0 & !missing(y)
replace z = 1 if !inlist(region, 1, 2)
* @OBSERVE
";
    validate_do_script(ok_script).expect("legitimate != and !missing() expressions must pass");
}

#[test]
fn golden_round_trip_is_deterministic_and_preserves_full_metadata() {
    let tmp = TempDir::new().unwrap();
    let store = GoldenStore::new(tmp.path());
    let obs = sample_observation();
    let snap = GoldenSnapshot::new("panel_meta_case", "stata-se-19.5", obs.clone());

    let path1 = store.save(&snap).unwrap();
    let bytes1 = std::fs::read(&path1).unwrap();

    let loaded = store.load("panel_meta_case").unwrap();
    assert_eq!(loaded, snap);

    let path2 = store.save(&loaded).unwrap();
    let bytes2 = std::fs::read(&path2).unwrap();
    assert_eq!(
        bytes1, bytes2,
        "golden JSON serialization must be deterministic"
    );
}

#[test]
fn run_differential_case_golden_and_live_fail_closed_checks() {
    let tmp = TempDir::new().unwrap();
    let store = GoldenStore::new(tmp.path());
    let case = sample_case();
    let obs = sample_observation();

    let engine = StaticEngine {
        engine_name: "mock-rustata",
        observation: obs.clone(),
    };

    // Missing golden fails closed in GoldenOnly mode.
    let err = run_differential_case(
        &case,
        &engine,
        None,
        &store,
        ExecutionMode::GoldenOnly,
        false,
    )
    .expect_err("missing golden must fail closed");
    assert!(matches!(err, DifferentialError::MissingGolden { .. }));

    // Live mode without live reference engine fails closed.
    let err = run_differential_case(&case, &engine, None, &store, ExecutionMode::Live, false)
        .expect_err("live mode without live reference must fail closed");
    assert!(matches!(err, DifferentialError::EngineFailure { .. }));

    // Live mode with reference writes golden when update_golden=true, then GoldenOnly passes.
    let ref_engine = StaticEngine {
        engine_name: "mock-stata",
        observation: obs,
    };
    run_differential_case(
        &case,
        &engine,
        Some(&ref_engine),
        &store,
        ExecutionMode::Live,
        true,
    )
    .expect("live run with update_golden should succeed");

    run_differential_case(
        &case,
        &engine,
        None,
        &store,
        ExecutionMode::GoldenOnly,
        false,
    )
    .expect("golden-only run should succeed after golden was saved");
}

#[test]
fn numeric_tolerance_nan_rejection_and_unordered_ties_work_strictly() {
    let case = DiffCase::new("tol_case", "display 1\n* @OBSERVE\n")
        .require_scalars([scalar_key::e("r2")])
        .tolerances(1e-6, 1e-6);

    let mut r = CapturedObservation::empty_completed(0);
    r.scalars
        .insert(scalar_key::e("r2"), ScalarValue::Float(0.5));
    let mut c = r.clone();
    c.scalars
        .insert(scalar_key::e("r2"), ScalarValue::Float(0.5 + 5e-7));
    assert_parity(&case, &r, &c).expect("within tolerance should pass");

    c.scalars
        .insert(scalar_key::e("r2"), ScalarValue::Float(0.5 + 1e-4));
    assert_parity(&case, &r, &c).expect_err("outside tolerance must fail");

    // NaN never matches NaN.
    r.scalars
        .insert(scalar_key::e("r2"), ScalarValue::Float(f64::NAN));
    c.scalars
        .insert(scalar_key::e("r2"), ScalarValue::Float(f64::NAN));
    assert_parity(&case, &r, &c).expect_err("NaN must never silently match NaN");

    // Unordered tie keys allow tie permutation within equal sort-key group,
    // and MUST pair e(sample) with its observation!
    let tie_case = DiffCase::new("tie_case", "sort id\n* @OBSERVE\n")
        .compare_dataset(true)
        .require_sample(true)
        .unordered_tie_keys(["id"]);
    let r_tie = sample_observation();
    // Row 0 (id=1, year=2020) has sample=true; Row 1 (id=1, year=2021) has sample=false.
    let mut r_ds = CapturedObservation::empty_completed(0);
    r_ds.dataset = r_tie.dataset.clone();
    r_ds.sample = Some(vec![true, false, true]);

    // Case A: Swap tied rows 0 and 1 AND move e(sample) with them -> MUST PASS!
    let mut c_moved_sample = r_ds.clone();
    for v in &mut c_moved_sample.dataset.as_mut().unwrap().variables {
        v.values.swap(0, 1);
    }
    c_moved_sample.sample.as_mut().unwrap().swap(0, 1);
    assert_parity(&tie_case, &r_ds, &c_moved_sample)
        .expect("permuting tied rows together with their e(sample) mask must pass");

    // Case B: Swap tied rows 0 and 1 while keeping e(sample) fixed -> MUST FAIL!
    let mut c_fixed_sample = r_ds.clone();
    for v in &mut c_fixed_sample.dataset.as_mut().unwrap().variables {
        v.values.swap(0, 1);
    }
    let err = assert_parity(&tie_case, &r_ds, &c_fixed_sample).expect_err(
        "swapping tied rows without moving e(sample) selects wrong observation and must fail",
    );
    assert!(err.to_string().contains("e(sample)"));

    // Case C: Swapping across distinct sort keys (row 1 id=1 vs row 2 id=2) must fail!
    let mut c_cross_key = r_ds.clone();
    for v in &mut c_cross_key.dataset.as_mut().unwrap().variables {
        v.values.swap(1, 2);
    }
    c_cross_key.sample.as_mut().unwrap().swap(1, 2);
    assert_parity(&tie_case, &r_ds, &c_cross_key)
        .expect_err("permuting rows across distinct sort keys must fail");
}

#[test]
fn clean_room_guard_catches_continuations_inline_comments_and_input_files() {
    use rustata_stata_test::validate_case;

    for bad in [
        "set ///\n trace on\n* @OBSERVE\n",
        "set /* inline */ trace on\n* @OBSERVE\n",
        "findfile regress.ado\n* @OBSERVE\n",
        "display c(sysdir_stata)\n* @OBSERVE\n",
    ] {
        assert!(
            matches!(
                validate_do_script(bad),
                Err(DifferentialError::CleanRoomViolation { .. })
            ),
            "expected clean-room rejection for {bad:?}"
        );
    }

    // Forbidden command inside a bundled `.do` input file must also be rejected!
    let case_bad_do = DiffCase::new("bad_input_do", "display 1\n* @OBSERVE\n")
        .with_input_file("helper.do", b"which reghdfe\n".to_vec());
    assert!(matches!(
        validate_case(&case_bad_do),
        Err(DifferentialError::CleanRoomViolation { .. })
    ));

    // Bundled `.ado` input files are rejected outright.
    let case_bad_ado = DiffCase::new("bad_input_ado", "display 1\n* @OBSERVE\n")
        .with_input_file("sneaky.ado", b"program define sneaky\nend\n".to_vec());
    assert!(matches!(
        validate_case(&case_bad_ado),
        Err(DifferentialError::CleanRoomViolation { .. })
    ));
}

#[test]
fn incomplete_observation_fails_closed() {
    let case = DiffCase::new("incomplete_case", "display 1\n* @OBSERVE\n");
    let r = CapturedObservation::empty_completed(0);
    let mut c = CapturedObservation::empty_completed(0);
    c.completed = false;
    let err = assert_parity(&case, &r, &c).expect_err("completed=false must fail closed");
    assert!(err.to_string().contains("completion marker"));
}
