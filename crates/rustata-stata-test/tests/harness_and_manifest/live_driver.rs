use std::fs;
use std::time::Instant;

use rustata_stata_test::{
    CellValue, DiffCase, DifferentialEngine, DifferentialError, ExecutionMode, GoldenSnapshot,
    GoldenStore, LocalStataEngine, MissingTag, NumericCell, RustataEngine, ScalarValue,
    StataStorageType, assert_parity, done_marker_filename, parse_captured_artifacts,
    run_differential_case, scalar_key,
};
use tempfile::TempDir;

fn live_engine_if_enabled() -> Option<LocalStataEngine> {
    let mode = ExecutionMode::from_env().expect("valid RUSTATA_STATA_MODE");
    match mode {
        ExecutionMode::GoldenOnly => None,
        ExecutionMode::Live => Some(
            LocalStataEngine::from_env()
                .expect("RUSTATA_STATA_MODE=live requires a working local Stata binary"),
        ),
    }
}

#[test]
fn nonexistent_stata_binary_fails_closed() {
    let err = LocalStataEngine::with_binary("/nonexistent/path/to/stata-se")
        .expect_err("missing binary must fail closed");
    assert!(
        matches!(err, DifferentialError::EngineFailure { .. }),
        "expected EngineFailure, got {err:?}"
    );
}

#[test]
fn missing_artifact_and_completion_marker_fail_closed_offline() {
    let case = DiffCase::new("artifact_check", "display 1\n* @OBSERVE\n")
        .compare_dataset(true)
        .capture_output_files(["expected_out.txt"]);
    let nonce = "test_nonce_123";

    // 1. Missing completion marker.
    {
        let dir = TempDir::new().expect("tempdir");
        fs::write(dir.path().join("__rustata_outer_rc.txt"), "0\n").unwrap();
        fs::write(
            dir.path().join("__rustata_obs.json"),
            r#"{"observed_rc":0,"scalars":{},"matrices":{},"sample":null}"#,
        )
        .unwrap();
        let err = parse_captured_artifacts(dir.path(), nonce, &case, "", false, "test")
            .expect_err("missing completion marker must fail closed");
        assert!(err.to_string().contains("completion marker"), "{err}");
    }

    // 2. Corrupt completion marker nonce.
    {
        let dir = TempDir::new().expect("tempdir");
        fs::write(dir.path().join("__rustata_outer_rc.txt"), "0\n").unwrap();
        fs::write(
            dir.path().join(done_marker_filename(nonce)),
            "wrong_nonce\n",
        )
        .unwrap();
        let err = parse_captured_artifacts(dir.path(), nonce, &case, "", false, "test")
            .expect_err("corrupt completion marker must fail closed");
        assert!(err.to_string().contains("corrupt"), "{err}");
    }

    // 3. Missing JSON sidecar despite marker present.
    {
        let dir = TempDir::new().expect("tempdir");
        fs::write(dir.path().join("__rustata_outer_rc.txt"), "0\n").unwrap();
        fs::write(
            dir.path().join(done_marker_filename(nonce)),
            format!("{nonce}\n"),
        )
        .unwrap();
        let err = parse_captured_artifacts(dir.path(), nonce, &case, "", false, "test")
            .expect_err("missing JSON sidecar must fail closed");
        assert!(err.to_string().contains("JSON sidecar"), "{err}");
    }

    // 4. Missing .dta dataset artifact when compare_dataset == true.
    {
        let dir = TempDir::new().expect("tempdir");
        fs::write(dir.path().join("__rustata_outer_rc.txt"), "0\n").unwrap();
        fs::write(
            dir.path().join(done_marker_filename(nonce)),
            format!("{nonce}\n"),
        )
        .unwrap();
        fs::write(
            dir.path().join("__rustata_obs.json"),
            r#"{"observed_rc":0,"scalars":{},"matrices":{},"sample":null}"#,
        )
        .unwrap();
        let err = parse_captured_artifacts(dir.path(), nonce, &case, "", false, "test")
            .expect_err("missing .dta artifact must fail closed");
        assert!(err.to_string().contains(".dta artifact"), "{err}");
    }

    // 5. Missing declared output artifact when expected_rc == 0.
    {
        let no_dta_case = DiffCase::new("output_check", "display 1\n* @OBSERVE\n")
            .capture_output_files(["expected_out.txt"]);
        let dir = TempDir::new().expect("tempdir");
        fs::write(dir.path().join("__rustata_outer_rc.txt"), "0\n").unwrap();
        fs::write(
            dir.path().join(done_marker_filename(nonce)),
            format!("{nonce}\n"),
        )
        .unwrap();
        fs::write(
            dir.path().join("__rustata_obs.json"),
            r#"{"observed_rc":0,"scalars":{},"matrices":{},"sample":null}"#,
        )
        .unwrap();
        let err = parse_captured_artifacts(dir.path(), nonce, &no_dta_case, "", false, "test")
            .expect_err("missing declared output file must fail closed");
        assert!(
            err.to_string().contains("expected output artifact"),
            "{err}"
        );
    }

    // 6. Missing stdout markers when compare_stdout == true must fail closed.
    {
        let stdout_case =
            DiffCase::new("stdout_marker_check", "display 1\n* @OBSERVE\n").compare_stdout(true);
        let dir = TempDir::new().expect("tempdir");
        fs::write(dir.path().join("__rustata_outer_rc.txt"), "0\n").unwrap();
        fs::write(
            dir.path().join(done_marker_filename(nonce)),
            format!("{nonce}\n"),
        )
        .unwrap();
        fs::write(
            dir.path().join("__rustata_obs.json"),
            r#"{"observed_rc":0,"scalars":{},"matrices":{},"sample":null}"#,
        )
        .unwrap();
        let err = parse_captured_artifacts(
            dir.path(),
            nonce,
            &stdout_case,
            "unmarked log content\n",
            false,
            "test",
        )
        .expect_err("missing stdout boundary markers must fail closed");
        assert!(err.to_string().contains("begin marker"), "{err}");
    }

    // 7. Reserved driver artifacts and `.log` paths are rejected from capture_output_files.
    assert!(
        DiffCase::new("no_log_capture", "display 1\n* @OBSERVE\n")
            .capture_output_files(["__rustata_driver.log"])
            .validate()
            .is_err()
    );
    assert!(
        DiffCase::new("no_internal_capture", "display 1\n* @OBSERVE\n")
            .capture_output_files(["__rustata_obs.json"])
            .validate()
            .is_err()
    );
}

#[cfg(unix)]
#[test]
fn mock_leader_exit_with_lingering_stderr_descendant_does_not_hang_past_timeout() {
    use std::process::Command;

    let dir = TempDir::new().expect("tempdir");
    let mock_bin = dir.path().join("mock-stata");
    // Create the executable script in a short-lived child process so the test runner process
    // never holds a writable FD on the executable inode across parallel `fork()` calls (no ETXTBSY).
    let status = Command::new("/bin/sh")
        .args([
            "-c",
            "printf '#!/bin/sh\\n(sleep 60) &\\nexit 0\\n' > \"$1\" && chmod 0755 \"$1\"",
            "--",
            mock_bin.to_str().unwrap(),
        ])
        .status()
        .expect("create mock script");
    assert!(status.success());

    #[cfg(not(target_os = "macos"))]
    let engine = LocalStataEngine::with_binary(&mock_bin).expect("mock binary exists");
    let case = DiffCase::new("lingering_descendant", "display 1\n* @OBSERVE\n").timeout_secs(20);

    let start = Instant::now();
    #[cfg(not(target_os = "macos"))]
    let err = engine
        .execute(&case)
        .expect_err("mock process without completion marker fails closed");
    // Darwin has no bubblewrap. Exercise the same runner and marker parser
    // with only the synthetic executable. Live runs still require confinement.
    #[cfg(target_os = "macos")]
    let err = {
        use rustata_stata_test::{ConfinedCommand, Sandbox, Stage, run_confined};
        let stage = Stage::new().unwrap();
        let command = ConfinedCommand {
            program: mock_bin,
            args: vec![],
            envs: vec![],
            stdout: None,
            stderr: stage.path().join("mock.stderr"),
        };
        let status = run_confined(
            &Sandbox::Unconfined,
            &stage,
            &command,
            case.timeout_secs,
            "mock",
        )
        .unwrap();
        assert!(status.success());
        parse_captured_artifacts(stage.path(), "deadbeef", &case, "", false, "mock")
            .expect_err("mock process without completion marker fails closed")
    };
    let elapsed = start.elapsed();

    assert!(err.to_string().contains("completion marker"), "{err}");
    assert!(
        elapsed.as_secs() < 30,
        "output collection hung waiting for descendant holding stderr: {elapsed:?}"
    );
}

#[test]
fn live_success_captures_scalars_matrices_sample_and_rich_dta() {
    let Some(stata) = live_engine_if_enabled() else {
        return;
    };

    let binary_blob = vec![0x00, 0x01, 0x02, b'R', b'S', 0xFE, 0xFF];
    let script = r#"
clear all
set obs 6
gen byte panel_id = cond(_n <= 3, 1, 2)
gen int time_id = mod(_n - 1, 3) + 1
gen long lval = _n * 1000
replace lval = . in 5
gen float fval = 1.5 * _n
replace fval = .a in 6
gen double x = _n
replace x = .z in 6
gen double y = 2.0 * x + 3.0 + mod(_n, 2) * 0.5
gen str12 label_txt = "row_" + string(_n)
gen strL long_txt = "long_value_" + string(_n)
replace long_txt = "" in 4
gen strL bin_blob = ""
replace bin_blob = fileread("payload.bin") in 1
replace bin_blob = "plain strL text" in 2

label data "Rich Driver Snapshot"
label variable x "Regressor X"
format x %12.4f
label define panel_lbl 1 "Panel One" 2 "Panel Two"
label values panel_id panel_lbl
xtset panel_id time_id

regress y x

scalar u_finite = 42.5
scalar u_dot = .
scalar u_ext_a = .a
scalar u_str = `"quote "and" \ slash"'

file open fh using "side_artifact.txt", write replace
file write fh "artifact-ok" _n
file close fh

display "hello driver"
display .
* @OBSERVE
"#;

    let case = DiffCase::new("live_driver_rich_success", script)
        .with_input_file("payload.bin", binary_blob.clone())
        .require_scalars([
            scalar_key::e("N"),
            scalar_key::e("r2"),
            scalar_key::e("cmd"),
            scalar_key::e("nonexistent_e"),
            scalar_key::scalar("u_finite"),
            scalar_key::scalar("u_dot"),
            scalar_key::scalar("u_ext_a"),
            scalar_key::scalar("u_str"),
            scalar_key::scalar("u_absent"),
        ])
        .require_matrices(["e(b)", "e(V)"])
        .require_sample(true)
        .compare_dataset(true)
        .compare_stdout(true)
        .capture_output_files(["side_artifact.txt"]);

    let obs = stata
        .execute(&case)
        .expect("live Stata driver must succeed on rich case");
    assert!(obs.completed);
    assert_eq!(obs.observed_rc, 0);

    // Scalars: finite, string, present-missing (. and .a), and absent distinguished cleanly.
    assert_eq!(obs.scalars.get("e(N)"), Some(&ScalarValue::Float(5.0)));
    assert_eq!(
        obs.scalars.get("e(cmd)"),
        Some(&ScalarValue::String("regress".to_string()))
    );
    assert!(!obs.scalars.contains_key("e(nonexistent_e)"));
    assert_eq!(
        obs.scalars.get("scalar(u_finite)"),
        Some(&ScalarValue::Float(42.5))
    );
    assert_eq!(
        obs.scalars.get("scalar(u_dot)"),
        Some(&ScalarValue::Missing(MissingTag::Dot))
    );
    assert_eq!(
        obs.scalars.get("scalar(u_ext_a)"),
        Some(&ScalarValue::Missing(MissingTag::A))
    );
    assert_eq!(
        obs.scalars.get("scalar(u_str)"),
        Some(&ScalarValue::String(r#"quote "and" \ slash"#.to_string()))
    );
    assert!(!obs.scalars.contains_key("scalar(u_absent)"));

    // Striped matrices: e(b) and e(V).
    let b = obs.matrices.get("e(b)").expect("e(b) captured");
    assert_eq!((b.rows, b.cols), (1, 2));
    assert_eq!(
        b.col_stripes,
        vec![
            (String::new(), "x".to_string()),
            (String::new(), "_cons".to_string()),
        ]
    );
    let v = obs.matrices.get("e(V)").expect("e(V) captured");
    assert_eq!((v.rows, v.cols), (2, 2));
    assert_eq!(v.row_stripes, b.col_stripes);
    assert_eq!(v.col_stripes, b.col_stripes);

    // Estimation sample mask: rows 1..=5 in sample, row 6 has x == .z so excluded.
    assert_eq!(obs.sample, Some(vec![true, true, true, true, true, false]));

    // Captured output file.
    assert_eq!(
        obs.output_files.get("side_artifact.txt").map(Vec::as_slice),
        Some(b"artifact-ok\n".as_slice())
    );

    // Stdout preserves user output including bare `.`.
    assert!(
        obs.stdout.contains("hello driver\n.\n"),
        "stdout={:?}",
        obs.stdout
    );

    // Rich .dta dataset snapshot.
    let ds = obs.dataset.as_ref().expect("dataset snapshot captured");
    assert_eq!(ds.dataset_label.as_deref(), Some("Rich Driver Snapshot"));
    assert_eq!(ds.n_obs, 6);
    assert_eq!(
        ds.characteristics
            .get(&("_dta".to_string(), "_TSpanel".to_string()))
            .map(String::as_str),
        Some("panel_id")
    );
    assert_eq!(
        ds.characteristics
            .get(&("_dta".to_string(), "_TStvar".to_string()))
            .map(String::as_str),
        Some("time_id")
    );
    let panel_vlab = ds
        .value_labels
        .get("panel_lbl")
        .expect("value label table captured");
    assert_eq!(panel_vlab.get(&1).map(String::as_str), Some("Panel One"));
    assert_eq!(panel_vlab.get(&2).map(String::as_str), Some("Panel Two"));

    let find_var = |name: &str| {
        ds.variables
            .iter()
            .find(|v| v.name == name)
            .unwrap_or_else(|| panic!("missing variable {name}"))
    };
    assert_eq!(find_var("panel_id").storage_type, StataStorageType::Byte);
    assert_eq!(
        find_var("panel_id").value_label_name.as_deref(),
        Some("panel_lbl")
    );
    assert_eq!(find_var("time_id").storage_type, StataStorageType::Int);
    assert_eq!(find_var("lval").storage_type, StataStorageType::Long);
    assert_eq!(
        find_var("lval").values[4],
        CellValue::Numeric(NumericCell::Missing(MissingTag::Dot))
    );
    assert_eq!(find_var("fval").storage_type, StataStorageType::Float);
    assert_eq!(
        find_var("fval").values[5],
        CellValue::Numeric(NumericCell::Missing(MissingTag::A))
    );
    let x_var = find_var("x");
    assert_eq!(x_var.storage_type, StataStorageType::Double);
    assert_eq!(x_var.label.as_deref(), Some("Regressor X"));
    assert_eq!(x_var.display_format, "%12.4f");
    assert_eq!(
        x_var.values[5],
        CellValue::Numeric(NumericCell::Missing(MissingTag::Z))
    );
    assert_eq!(
        find_var("label_txt").storage_type,
        StataStorageType::Str(12)
    );
    let long_txt = find_var("long_txt");
    assert_eq!(long_txt.storage_type, StataStorageType::StrL);
    assert_eq!(
        long_txt.values[0],
        CellValue::StrLText("long_value_1".to_string())
    );
    assert_eq!(long_txt.values[3], CellValue::StrLText(String::new()));
    let bin_var = find_var("bin_blob");
    assert_eq!(bin_var.storage_type, StataStorageType::StrL);
    assert_eq!(bin_var.values[0], CellValue::StrLBinary(binary_blob));
    assert_eq!(
        bin_var.values[1],
        CellValue::StrLText("plain strL text".to_string())
    );
    // Ensure temporary e(sample) helper variable was dropped before .dta export.
    assert!(!ds.variables.iter().any(|v| v.name.starts_with("__00")));
}

#[test]
fn live_inner_capture_preserves_nonzero_rc() {
    let Some(stata) = live_engine_if_enabled() else {
        return;
    };

    let case = DiffCase::new(
        "live_inner_capture_rc198",
        "scalar before_err = 7\ncapture display 1 +\n* @OBSERVE\n",
    )
    .expected_rc(198)
    .require_scalars([scalar_key::scalar("before_err")]);

    let stata_obs = stata.execute(&case).expect("live capture case succeeds");
    assert!(stata_obs.completed);
    assert_eq!(stata_obs.observed_rc, 198);
    assert_eq!(
        stata_obs.scalars.get("scalar(before_err)"),
        Some(&ScalarValue::Float(7.0))
    );

    let rustata_obs = RustataEngine::new()
        .execute(&case)
        .expect("rustata capture case succeeds");
    assert_parity(&case, &stata_obs, &rustata_obs)
        .expect("live Stata and Rustata must agree on captured _rc=198");
}

#[test]
fn live_unexpected_dual_failure_is_rejected() {
    let Some(stata) = live_engine_if_enabled() else {
        return;
    };

    // Case A: Inner `capture` yields _rc=198 on BOTH engines, while `expected_rc == 0`.
    let dual_fail_case = DiffCase::new(
        "live_dual_failure_rejected",
        "capture display 1 +\n* @OBSERVE\n",
    )
    .expected_rc(0);
    let tmp_store = TempDir::new().expect("tempdir");
    let store = GoldenStore::new(tmp_store.path());
    let err = run_differential_case(
        &dual_fail_case,
        &RustataEngine::new(),
        Some(&stata),
        &store,
        ExecutionMode::Live,
        false,
    )
    .expect_err("expected_rc=0 must reject dual _rc=198 failure");
    assert!(
        matches!(err, DifferentialError::ParityMismatch(_)),
        "expected ParityMismatch, got {err:?}"
    );

    // Case B: Uncaptured error aborts before observation marker -> fail closed in driver.
    let uncaptured_case = DiffCase::new(
        "live_uncaptured_aborts_before_marker",
        "display 1 +\n* @OBSERVE\n",
    )
    .expected_rc(0);
    let err = stata
        .execute(&uncaptured_case)
        .expect_err("uncaptured Stata error must fail closed");
    assert!(
        matches!(err, DifferentialError::EngineFailure { .. }),
        "expected EngineFailure, got {err:?}"
    );
}

#[test]
fn live_early_exit_and_missing_output_fail_closed() {
    let Some(stata) = live_engine_if_enabled() else {
        return;
    };

    // Early `exit 0` skips the observation marker -> missing terminal marker -> fail closed.
    let early_exit_case = DiffCase::new("live_early_exit_before_marker", "exit 0\n* @OBSERVE\n");
    let err = stata
        .execute(&early_exit_case)
        .expect_err("early exit before marker must fail closed");
    assert!(err.to_string().contains("completion marker"), "{err}");

    // Missing declared output file under expected_rc == 0 -> fail closed.
    let missing_out_case = DiffCase::new(
        "live_missing_output_artifact",
        "display \"ok\"\n* @OBSERVE\n",
    )
    .capture_output_files(["never_created.csv"]);
    let err = stata
        .execute(&missing_out_case)
        .expect_err("missing declared output file must fail closed");
    assert!(
        err.to_string().contains("expected output artifact"),
        "{err}"
    );
}

#[test]
fn live_missing_addon_fails_closed() {
    let Some(stata) = live_engine_if_enabled() else {
        return;
    };

    // Missing add-on must fail closed with clear diagnostic.
    let bad_addon_case = DiffCase::new("live_missing_addon", "display 1\n* @OBSERVE\n")
        .require_addons(["nonexistent_rustata_addon_xyz"]);
    let err = stata
        .execute(&bad_addon_case)
        .expect_err("missing add-on must fail closed");
    assert!(
        err.to_string().contains("nonexistent_rustata_addon_xyz"),
        "expected addon name in error, got: {err}"
    );

    // Installed SSC add-on preflight succeeds and resets _rc to 0.
    let good_addon_case = DiffCase::new("live_installed_addon", "scalar ok = 1\n* @OBSERVE\n")
        .require_addons(["ftools", "reghdfe"])
        .require_scalars([scalar_key::scalar("ok")]);
    let obs = stata
        .execute(&good_addon_case)
        .expect("installed SSC add-ons must pass preflight");
    assert_eq!(obs.observed_rc, 0);
    assert_eq!(
        obs.scalars.get("scalar(ok)"),
        Some(&ScalarValue::Float(1.0))
    );
}

#[test]
fn live_timeout_kills_runaway_loop_and_fails_closed() {
    let Some(stata) = live_engine_if_enabled() else {
        return;
    };

    let runaway = DiffCase::new(
        "live_timeout_runaway",
        "while 1 {\n    local x = 1\n}\n* @OBSERVE\n",
    )
    .timeout_secs(2);

    let start = Instant::now();
    let err = stata
        .execute(&runaway)
        .expect_err("runaway loop must time out and fail closed");
    let elapsed = start.elapsed();

    assert!(err.to_string().contains("timed out"), "{err}");
    assert!(
        elapsed.as_secs() < 10,
        "timeout cleanup took too long: {elapsed:?}"
    );
}

#[test]
fn live_golden_write_and_offline_reload_round_trip() {
    let script = r#"
program define driver_demo, rclass
    return scalar ans = 42
    return local status "ready"
end
driver_demo
scalar top_s = 3.25
display "roundtrip"
* @OBSERVE
"#;

    let case = DiffCase::new("live_driver_golden_roundtrip", script)
        .require_scalars([
            scalar_key::r("ans"),
            scalar_key::r("status"),
            scalar_key::scalar("top_s"),
        ])
        .compare_stdout(true);

    let tmp = TempDir::new().expect("tempdir");
    let store = GoldenStore::new(tmp.path());
    let rustata = RustataEngine::new();

    if let Some(stata) = live_engine_if_enabled() {
        // Phase 1: Live run with update_golden = true writes deterministic golden JSON.
        run_differential_case(
            &case,
            &rustata,
            Some(&stata),
            &store,
            ExecutionMode::Live,
            true,
        )
        .expect("live differential run with golden write must pass");

        let golden_path = store.path_for(&case.case_id).expect("golden path");
        assert!(
            golden_path.is_file(),
            "golden snapshot file was not written"
        );

        // Phase 2: Offline GoldenOnly run reloads the written snapshot with no live Stata engine.
        run_differential_case(
            &case,
            &rustata,
            None,
            &store,
            ExecutionMode::GoldenOnly,
            false,
        )
        .expect("offline golden reload must pass parity");
    } else {
        // Offline verification of the golden write + reload round-trip contract.
        let obs = rustata.execute(&case).expect("rustata execution");
        store
            .save(&GoldenSnapshot::new(&case.case_id, rustata.name(), obs))
            .expect("save golden");
        run_differential_case(
            &case,
            &rustata,
            None,
            &store,
            ExecutionMode::GoldenOnly,
            false,
        )
        .expect("offline golden reload must pass parity");
    }
}

#[test]
fn live_delimit_semicolon_empty_dataset_and_no_estimation_sample() {
    let Some(stata) = live_engine_if_enabled() else {
        return;
    };

    let case = DiffCase::new(
        "live_delimit_empty_dataset",
        "#delimit ;\nclear ;\nscalar s = 9 ;\n* @OBSERVE\n",
    )
    .require_scalars([scalar_key::scalar("s")])
    .require_sample(true)
    .compare_dataset(true);

    let obs = stata
        .execute(&case)
        .expect("semicolon delimit and empty dataset capture must succeed");
    assert!(obs.completed);
    assert_eq!(obs.observed_rc, 0);
    assert_eq!(obs.scalars.get("scalar(s)"), Some(&ScalarValue::Float(9.0)));
    assert_eq!(obs.sample, None);
    let ds = obs
        .dataset
        .as_ref()
        .expect("empty dataset snapshot captured");
    assert_eq!(ds.n_obs, 0);
    assert!(ds.variables.is_empty());
}

#[test]
fn live_narrow_linesize_tricky_stdout_prefixes_and_orphan_value_labels() {
    let Some(stata) = live_engine_if_enabled() else {
        return;
    };

    let script = r#"
clear
label define standalone 1 "one" 2 "two"
set linesize 40
display "observed text"
display ". dot line"
display "> wrap line"
display "  1. num line"
display "" _n ". after blank"
* @OBSERVE
"#;

    let case = DiffCase::new("live_stdout_tricky_and_orphans", script)
        .compare_dataset(true)
        .compare_stdout(true);

    let obs = stata
        .execute(&case)
        .expect("narrow linesize, tricky stdout prefixes, and orphan labels succeed");
    assert_eq!(
        obs.stdout,
        "observed text\n. dot line\n> wrap line\n  1. num line\n\n. after blank\n"
    );
    let ds = obs.dataset.as_ref().expect("dataset snapshot captured");
    let standalone = ds
        .value_labels
        .get("standalone")
        .expect("unattached value label table preserved via save, orphans");
    assert_eq!(standalone.get(&1).map(String::as_str), Some("one"));
    assert_eq!(standalone.get(&2).map(String::as_str), Some("two"));
}

#[test]
fn parse_captured_artifacts_never_leaks_raw_log_text() {
    let tmp = TempDir::new().expect("tempdir");
    let case = DiffCase::new("no_log_leak", "display 1\n* @OBSERVE\n");
    let sentinel = "SYNTHETIC_STATA_LOG_TAIL_SENTINEL_DO_NOT_LEAK";
    let err = parse_captured_artifacts(tmp.path(), "deadbeef", &case, sentinel, false, "mock")
        .expect_err("missing marker must fail closed");
    let msg = err.to_string();
    assert!(
        !msg.contains(sentinel),
        "error diagnostic must never leak raw batch log text: {msg}"
    );
    assert!(msg.contains("missing terminal completion marker"));
}

#[test]
fn live_continued_terminal_capture_preserves_nonzero_rc_on_both_engines() {
    let Some(stata) = live_engine_if_enabled() else {
        return;
    };

    let script = r#"
clear
set obs 10
gen double x = _n
gen double y = 2 * x + mod(_n, 3)
regress y x
estimates store m
capture esttab m, ///
    keep(x typo)
"#;
    let case = DiffCase::new("continued_terminal_capture_rc111", script)
        .require_addons(["estout"])
        .expected_rc(111);
    let ref_obs = stata.execute(&case).expect("stata executes");
    let cand_obs = RustataEngine::new()
        .execute(&case)
        .expect("rustata executes");
    assert_eq!(ref_obs.observed_rc, 111);
    assert_eq!(cand_obs.observed_rc, 111);
    assert_parity(&case, &ref_obs, &cand_obs).expect("continued terminal capture parity");
}
