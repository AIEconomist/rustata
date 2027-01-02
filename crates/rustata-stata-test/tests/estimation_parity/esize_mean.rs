use rustata_stata_test::{DiffCase, GoldenStore, ScalarValue, run_case_from_env};

#[test]
fn esize_mean_glassdelta() {
    let script = r#"
clear all
esizei 6 5 2 8 2 3, glassdelta level(90)
scalar first = r(delta1)
scalar second = r(delta2)
set obs 6
generate byte grp = _n > 3
generate double y = _n + grp
esize twosample y, by(grp) reverse gla
* @OBSERVE
"#;
    let case = DiffCase::new("esize_mean_glassdelta", script).require_scalars([
        "scalar(first)",
        "scalar(second)",
        "r(delta1)",
        "r(delta2)",
        "r(lb_delta1)",
        "r(ub_delta1)",
        "r(lb_delta2)",
        "r(ub_delta2)",
    ]);
    let seen = run_case_from_env(&case, &GoldenStore::workspace_default()).unwrap();
    assert_eq!(seen.observed_rc, 0);
    // [R] esize: divide the mean difference by each group's sample SD.
    // (5 - 2) / (2 or 3), then {5,6,7} vs {1,2,3} after reverse, both SDs 1.
    for (key, expected) in [
        ("scalar(first)", 1.5),
        ("scalar(second)", 1.0),
        ("r(delta1)", 4.0),
        ("r(delta2)", 4.0),
    ] {
        assert!(
            matches!(&seen.scalars[key], ScalarValue::Float(v) if (v - expected).abs() < 1e-8),
            "{key}"
        );
    }
}

#[test]
fn esize_mean_short_option() {
    // The maintainer checked the abbreviation boundary on Stata 19.5 (#101).
    let script = "clear all\ncapture esizei 6 5 2 8 2 3, gl\n* @OBSERVE\n";
    let case = DiffCase::new("esize_mean_short_option", script).expected_rc(198);
    let seen = run_case_from_env(&case, &GoldenStore::workspace_default()).unwrap();
    assert_eq!(seen.observed_rc, 198);
}
