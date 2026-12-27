use rustata_stata_test::{
    CapturedObservation, DiffCase, DifferentialEngine, MissingTag, RustataEngine, ScalarValue,
    assert_parity, scalar_key,
};

#[test]
fn rustata_adapter_executes_valid_stata_rclass_eclass_and_capture_through_comparator() {
    let case = DiffCase::new(
        "rustata_adapter_macro_scalar_capture_smoke",
        r#"
        local a = 6
        local b = `a' * 7
        scalar answer = `b'

        program define emit_r, rclass
            return scalar r_ans = `1'
            return scalar r_miss = .a
        end

        program define emit_e, eclass
            ereturn local tag "pure_rust"
        end

        emit_r answer
        emit_e
        display "ans=" answer
        capture unknown_smoke_cmd
        * @OBSERVE
        scalar after_observe_ignored = 999
        "#,
    )
    .expected_rc(199)
    .require_scalars([
        scalar_key::scalar("answer"),
        scalar_key::r("r_ans"),
        scalar_key::r("r_miss"),
        scalar_key::e("tag"),
    ])
    .compare_stdout(true);

    let engine = RustataEngine::new();
    let actual = engine.execute(&case).expect("RustataEngine should run");

    let mut expected = CapturedObservation::empty_completed(199);
    expected
        .scalars
        .insert(scalar_key::scalar("answer"), ScalarValue::Float(42.0));
    expected
        .scalars
        .insert(scalar_key::r("r_ans"), ScalarValue::Float(42.0));
    expected
        .scalars
        .insert(scalar_key::r("r_miss"), ScalarValue::Missing(MissingTag::A));
    expected.scalars.insert(
        scalar_key::e("tag"),
        ScalarValue::String("pure_rust".to_string()),
    );
    expected.stdout = "ans=42\n".to_string();

    assert_parity(&case, &expected, &actual).expect("RustataEngine output should match contract");
}

#[test]
fn rustata_adapter_captures_clean_zero_rc_on_rclass_success() {
    let case = DiffCase::new(
        "rustata_adapter_success_smoke",
        r#"
        program define adder, rclass
            return scalar out = `1' + `2'
        end
        adder 11 31
        display r(out)
        * @OBSERVE
        "#,
    )
    .require_scalars([scalar_key::r("out")])
    .compare_stdout(true);

    let engine = RustataEngine::new();
    let actual = engine.execute(&case).expect("RustataEngine should run");

    let mut expected = CapturedObservation::empty_completed(0);
    expected
        .scalars
        .insert(scalar_key::r("out"), ScalarValue::Float(42.0));
    expected.stdout = "42\n".to_string();

    assert_parity(&case, &expected, &actual).expect("success smoke case should match parity");
}

#[test]
fn rustata_adapter_marks_incomplete_on_early_exit_or_uncaptured_error_before_marker() {
    let engine = RustataEngine::new();

    // 1. Early `exit 0` skips remaining code before `* @OBSERVE` -> completed == false.
    let exit_case = DiffCase::new(
        "early_exit_before_marker",
        "exit 0\nscalar skipped = 1\n* @OBSERVE\n",
    );
    let exit_obs = engine.execute(&exit_case).unwrap();
    assert!(!exit_obs.completed);
    let expected_ok = CapturedObservation::empty_completed(0);
    assert_parity(&exit_case, &expected_ok, &exit_obs)
        .expect_err("early exit before marker must fail parity");

    // 2. Uncaptured error before `* @OBSERVE` -> completed == false even when rc matches expected_rc.
    let err_case = DiffCase::new(
        "uncaptured_error_before_marker",
        "unknown_cmd_abort\nscalar never_runs = 1\n* @OBSERVE\n",
    )
    .expected_rc(199);
    let err_obs = engine.execute(&err_case).unwrap();
    assert!(!err_obs.completed);
    assert_eq!(err_obs.observed_rc, 199);
    let expected_199 = CapturedObservation::empty_completed(199);
    assert_parity(&err_case, &expected_199, &err_obs)
        .expect_err("uncaptured error aborting before marker must fail parity");
}
