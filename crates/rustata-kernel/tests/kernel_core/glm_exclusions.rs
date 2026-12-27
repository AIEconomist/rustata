use rustata_kernel::session::StataSession;

fn setup_session() -> StataSession {
    let mut session = StataSession::new(".");
    let res = session
        .run_script(
            r#"
clear all
set obs 20
gen byte firm = mod(_n - 1, 4) + 1
gen byte year = floor((_n - 1) / 4) + 1
gen double x = mod(3 * _n, 7) * 0.2 - 0.5
gen byte y = (_n > 10)
gen double w = 1 + mod(_n, 3)
xtset firm year
"#,
        )
        .expect("setup should succeed");
    assert_eq!(res.rc, 0);
    session
}

#[test]
fn xtlogit_fe_and_deferred_glm_features_return_rc_199_not_implemented() {
    let cases = [
        "gsem y x",
        "ppmlhdfe y x [iw=w], absorb(firm)",
        "ppmlhdfe y x, absorb(firm) vce(conley)",
        "logit y x, vce(conley)",
    ];

    for cmd in cases {
        let mut session = setup_session();
        let err = session
            .eval(cmd)
            .expect_err(&format!("expected _rc = 199 for `{cmd}`"));
        assert_eq!(
            err.rc(),
            199,
            "command `{cmd}` must return _rc = 199 (not implemented), got: {err}"
        );
        let msg = err.to_string().to_ascii_lowercase();
        assert!(
            msg.contains("not implemented") || msg.contains("deferred"),
            "command `{cmd}` must emit explicit unimplemented diagnostic, got: {err}"
        );
    }
}

/// `logit [iw]` fits with OIM, robust, and cluster VCEs.
#[test]
fn logit_iweight_with_oim_vce_fits() {
    for cmd in [
        "logit y x [iw=w]",
        "logit y x [iw=w], vce(robust)",
        "logit y x [iw=w], vce(cluster firm)",
    ] {
        let mut session = setup_session();
        session
            .eval(cmd)
            .unwrap_or_else(|e| panic!("`{cmd}` must fit, got {e}"));
        let e = session.e_returns();
        assert_eq!(e.get_macro("cmd"), Some("logit"));
        assert_eq!(e.get_macro("wtype"), Some("iweight"));
        assert!(e.get_matrix("V").is_some());
    }
}
