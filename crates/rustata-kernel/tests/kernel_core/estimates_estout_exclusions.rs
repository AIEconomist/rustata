use rustata_kernel::session::StataSession;

fn setup_with_model() -> StataSession {
    let mut session = StataSession::new(".");
    let res = session
        .run_script(
            r#"
clear all
set obs 20
gen double x1 = mod(3 * _n, 7)
gen double x2 = mod(5 * _n, 11)
gen double y = 1 + 2 * x1 - x2 + 0.1 * _n
regress y x1 x2
estimates store m1
"#,
        )
        .expect("setup should succeed");
    assert_eq!(res.rc, 0);
    session
}

// Good test, 2026-12-23: a new option parser returned r(198) for page() where the contract is
// r(199).
#[test]
fn estout_esttab_unsupported_esoteric_options_return_rc_199() {
    let cases = [
        r#"estout m1, style(html)"#,
        r#"esttab m1, equations(1:1)"#,
        r#"estout m1, page(booktabs)"#,
    ];

    for cmd in cases {
        let mut session = setup_with_model();
        let err = session
            .eval(cmd)
            .expect_err(&format!("expected _rc = 199 for `{cmd}`"));
        assert_eq!(
            err.rc(),
            199,
            "command `{cmd}` must return _rc = 199, got: {err}"
        );
        let msg = err.to_string().to_ascii_lowercase();
        assert!(
            msg.contains("not implemented"),
            "command `{cmd}` must report explicit not implemented diagnostic, got: {err}"
        );
    }

    // `estimates table` is implemented natively (parity in `matrix_estimates_callee_parity`).
    let mut session = setup_with_model();
    session
        .eval("estimates table m1")
        .expect("estimates table is implemented");

    // `prehead()` is implemented natively (parity in `crater_m2_estpost_and_esttab_options`).
    let mut session = setup_with_model();
    session
        .eval(r#"estout m1, prehead("header")"#)
        .expect("estout prehead() is implemented");

    // `transform()` is implemented natively (parity in `wave2a_m6_table_export_parity`).
    let mut session = setup_with_model();
    session
        .eval(r#"esttab m1, transform(@^2 2*@)"#)
        .expect("esttab transform(f df) is implemented");
    session
        .eval(r#"esttab m1, transform(@^2)"#)
        .expect("esttab 1-expression global transform(f) succeeds (se untouched)");
    let err111 = session
        .eval(r#"esttab m1, transform(ln*: exp(@))"#)
        .expect_err("equation-scoped transform() without derivative must return r(111)");
    assert_eq!(err111.rc(), 111);

    // `margin` is implemented natively (parity in `wave2j_m4_table_export_parity`).
    let mut session = setup_with_model();
    session
        .eval(r#"esttab m1, margin"#)
        .expect("esttab margin is implemented");
}

#[test]
fn estimates_and_esttab_error_codes_match_stata() {
    let mut session = StataSession::new(".");
    // No active estimates -> _rc = 301.
    let err301 = session
        .eval("estimates store m1")
        .expect_err("store without active estimation must fail");
    assert_eq!(err301.rc(), 301);

    let err_esttab = session
        .eval("esttab")
        .expect_err("esttab without active estimation must fail");
    assert_eq!(err_esttab.rc(), 301);

    // Missing stored estimate -> _rc = 111.
    let err111 = session
        .eval("estimates restore nonexistent")
        .expect_err("restore nonexistent must fail");
    assert_eq!(err111.rc(), 111);

    // Existing file without `replace` -> _rc = 602.
    let tmp = tempfile::tempdir().expect("tempdir");
    let mut s = setup_with_model();
    s.set_working_directory(tmp.path());
    s.eval("esttab m1 using dup.txt, replace b(3) se(3)")
        .expect("first write should succeed");
    let err602 = s
        .eval("esttab m1 using dup.txt, b(3) se(3)")
        .expect_err("overwrite without replace must return 602");
    assert_eq!(err602.rc(), 602);
}
