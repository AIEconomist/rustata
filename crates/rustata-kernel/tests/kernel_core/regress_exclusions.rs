use rustata_kernel::session::StataSession;

#[test]
fn regress_iweight_robust_returns_rc_199_and_ols_iweight_fits() {
    let mut session = StataSession::new(".");
    let setup = session
        .run_script(
            r#"
clear all
set obs 6
gen double x = _n
gen double y = 1 + 2 * x
gen double w = _n
"#,
        )
        .expect("setup");
    assert_eq!(setup.rc, 0);

    // `[iw]` with the default OLS VCE is implemented (`csdid`).
    for cmd in ["regress y x [iw=w]", "regress y x [iweight=w]"] {
        session
            .eval(cmd)
            .expect("regress [iw] with the OLS VCE fits");
        let b = session.e_returns().get_matrix("b").expect("e(b)");
        let coef = |j: usize| match b.values[j] {
            rustata_kernel::session::MatrixCell::Finite(v) => v,
            rustata_kernel::session::MatrixCell::Missing(_) => panic!("missing coefficient"),
        };
        assert!((coef(0) - 2.0).abs() < 1e-12 && (coef(1) - 1.0).abs() < 1e-12);
        assert_eq!(session.e_returns().get_macro("wtype"), Some("iweight"));
    }
    // Robust / cluster / HC sandwiches over iweights are implemented;
    // `iweight` with `vce(jackknife)` stays deferred -> _rc = 199.
    session
        .eval("reg y x [iw=w], vce(robust)")
        .expect("regress [iw], vce(robust) fits");
    assert_eq!(session.e_returns().get_macro("wtype"), Some("iweight"));
    assert_eq!(session.e_returns().get_macro("vce"), Some("robust"));
    let err = session
        .eval("reg y x [iw=w], vce(jackknife)")
        .expect_err("regress [iw], vce(jackknife) must fail with _rc = 199");
    assert_eq!(err.rc(), 199);
    assert!(
        err.to_string()
            .to_ascii_lowercase()
            .contains("not implemented")
    );

    // Conley VCE is also refused -> _rc = 199.
    let conley_err = session
        .eval("regress y x, vce(conley)")
        .expect_err("Conley VCE must return _rc = 199");
    assert_eq!(conley_err.rc(), 199);
    assert!(
        conley_err
            .to_string()
            .to_ascii_lowercase()
            .contains("not implemented")
    );

    // Time-series operators need a declared time variable: `regress L.y x` before `tsset`
    // fails with Stata's _rc = 111 (time variable not set).
    let ts_err = session
        .eval("regress L.y x")
        .expect_err("regress L.y x without tsset must fail");
    assert_eq!(ts_err.rc(), 111);

    // After `tsset`, the lagged depvar is valid and the first period drops from the sample.
    session.eval("gen int t = _n").expect("gen t");
    session.eval("tsset t").expect("tsset t");
    session
        .eval("regress L.y x")
        .expect("regress L.y x must succeed after tsset");
    assert_eq!(
        session.e_returns().get_scalar("N"),
        Some(&rustata_kernel::StataScalar::Float(5.0))
    );
    assert_eq!(session.e_returns().get_macro("depvar"), Some("L.y"));

    // `areg [iw]` also returns _rc = 199 (`not implemented`).
    session.eval("gen byte g = mod(_n, 2) + 1").expect("gen g");
    let areg_iw = session
        .eval("areg y x [iw=w], absorb(g)")
        .expect_err("areg [iw] must return _rc = 199");
    assert_eq!(areg_iw.rc(), 199);
    assert!(
        areg_iw
            .to_string()
            .to_ascii_lowercase()
            .contains("not implemented")
    );
}

#[test]
fn milestone3_hardening_near_integers_dropped_vars_hc3_singleton_and_empty_gen() {
    let mut session = StataSession::new(".");
    let res = session
        .run_script(
            r#"
clear all
set obs 12
gen double x = _n
gen double z = mod(_n, 3)
gen double y = x + mod(_n * 5, 7)
gen byte two = mod(_n, 2)
gen byte singleton = (_n == 1)
gen double w_near = 1
replace w_near = 1.0000000000001 in 1
gen double z_near = z
replace z_near = 1.0000000000001 in 1
gen double c_near = 1 + 1e-13 * two
"#,
        )
        .expect("setup");
    assert_eq!(res.rc, 0);

    // Near-integer frequency weight -> 401; near-integer factor level -> 452.
    assert_eq!(
        session.eval("regress y x [fw=w_near]").unwrap_err().rc(),
        401
    );
    assert_eq!(session.eval("regress y i.z_near").unwrap_err().rc(), 452);

    // Distinct numeric cluster IDs 1 and 1+1e-13 stay distinct (N_clust == 2).
    session
        .eval("regress y x, cluster(c_near)")
        .expect("cluster(c_near) must succeed");
    assert_eq!(
        session.e_returns().get_scalar("N_clust"),
        Some(&rustata_kernel::StataScalar::Float(2.0))
    );

    // HC3 with singleton leverage=1 succeeds cleanly (no rc=198 crash).
    session
        .eval("regress y x singleton, vce(hc3)")
        .expect("HC3 with singleton must succeed");

    // `predict p if 0` after dropping a regressor returns 111.
    session.eval("regress y x").expect("regress y x");
    session.eval("drop x").expect("drop x");
    assert_eq!(session.eval("predict p if 0").unwrap_err().rc(), 111);

    // `gen p = nonexistent if 0` returns 111 instead of silently creating all-missing variable.
    assert_eq!(
        session.eval("gen p = nonexistent if 0").unwrap_err().rc(),
        111
    );
}

#[test]
fn regress_multiway_vce_cluster_fails_closed_after_token_and_varlist_validation() {
    let mut session = StataSession::new(".");
    let res = session
        .run_script(
            r#"
clear all
set obs 20
gen double x = mod(_n, 5) - 2
gen double y = 1 + 0.5*x + 0.2*sin(_n)
gen int cl1 = mod(_n, 4)
gen int cl2 = mod(_n, 5)
gen str2 s = "ab"
regress y x
"#,
        )
        .expect("setup");
    assert_eq!(res.rc, 0);

    // Per-token `vce(cluster ...)` validation runs before varlist (`r(101)` / `r(111)` / `r(198)`),
    // varlist validation runs before fail-closed `r(199)` (`r(111)` / `r(109)`), and valid
    // multi-way `vce(cluster cl1 cl2)` fails closed with `r(199)` (direct, plan-cached, and
    // base-forwarded under `vce(jackknife)`).
    assert_eq!(
        session
            .eval("regress y i.s, vce(cluster cl1 i.cl2)")
            .unwrap_err()
            .rc(),
        101
    );
    assert_eq!(
        session
            .eval("regress y i.s, vce(cluster cl1 nosuch)")
            .unwrap_err()
            .rc(),
        111
    );
    assert_eq!(
        session
            .eval("regress y i.s, vce(cluster cl1 cl2)")
            .unwrap_err()
            .rc(),
        109
    );
    assert_eq!(
        session
            .eval("regress nosuch_y x, vce(cluster cl1 cl2)")
            .unwrap_err()
            .rc(),
        111
    );
    assert_eq!(
        session
            .eval("regress y x, vce(cluster cl1 cl2)")
            .unwrap_err()
            .rc(),
        199
    );
    let loop_res = session
        .run_script(
            r#"
forvalues i = 1/2 {
    capture regress y x, vce(cluster cl1 cl2)
    scalar plan_mw_rc = _rc
    scalar plan_mw_iters = `i'
}
"#,
        )
        .expect("plan loop");
    assert_eq!(loop_res.rc, 199);
    assert_eq!(
        session.scalars().get("plan_mw_iters"),
        Some(&rustata_kernel::StataScalar::Float(2.0))
    );
    assert_eq!(
        session.scalars().get("plan_mw_rc"),
        Some(&rustata_kernel::StataScalar::Float(199.0))
    );
    assert_eq!(
        session
            .eval("regress y x, vce(jackknife) vce() vce() vce(cluster cl1 cl2)")
            .unwrap_err()
            .rc(),
        199
    );
    // Standalone `cluster(cl1 cl2)` remains `r(198)` (matching Stata 19.5).
    assert_eq!(
        session
            .eval("regress y x, cluster(cl1 cl2)")
            .unwrap_err()
            .rc(),
        198
    );
}
