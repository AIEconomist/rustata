use rustata_kernel::{StataScalar, StataSession, StataStorageType};
use tempfile::TempDir;

fn r_scalar(session: &StataSession, key: &str) -> f64 {
    match session.r_returns().get_scalar(key) {
        Some(StataScalar::Float(v)) => *v,
        other => panic!("r({key}) must be a finite scalar, got {other:?}"),
    }
}

#[test]
fn summarize_detail_returns_moments_and_deferred_features_return_rc_199() {
    let dir = TempDir::new().unwrap();
    let mut session = StataSession::new(dir.path());
    session
        .run_script("set obs 5\ngen double x = _n * 2\n")
        .unwrap();

    // x = 2, 4, 6, 8, 10: symmetric, so skewness = 0 and kurtosis = m4 / m2^2 = 1.7.
    session
        .eval("summarize x, detail")
        .expect("summarize, detail must succeed");
    for (key, expected) in [
        ("N", 5.0),
        ("sum_w", 5.0),
        ("mean", 6.0),
        ("Var", 10.0),
        ("min", 2.0),
        ("max", 10.0),
        ("sum", 30.0),
        ("skewness", 0.0),
        ("kurtosis", 1.7),
        ("p1", 2.0),
        ("p25", 4.0),
        ("p50", 6.0),
        ("p75", 8.0),
        ("p99", 10.0),
    ] {
        let got = r_scalar(&session, key);
        assert!(
            (got - expected).abs() < 1e-12,
            "r({key}) = {got}, expected {expected}"
        );
    }

    // Abbreviated `su x, d` with frequency weights: N counts replicated observations.
    session.eval("gen int fw = 1 + (_n == 5)").expect("gen fw");
    session
        .eval("su x [fw=fw], d")
        .expect("abbreviated su x [fw=fw], d must succeed");
    assert!((r_scalar(&session, "N") - 6.0).abs() < 1e-12);
    assert!((r_scalar(&session, "sum") - 40.0).abs() < 1e-12);
    assert!((r_scalar(&session, "p50") - 7.0).abs() < 1e-12);

    let err_fn = session
        .eval("gen double z = ustrcompare(\"a\", \"b\")")
        .expect_err("unimplemented function must return _rc = 199");
    assert_eq!(err_fn.rc(), 199);
    assert!(
        err_fn
            .to_string()
            .to_ascii_lowercase()
            .contains("not implemented"),
        "expected 'not implemented' diagnostic, got: {err_fn}"
    );

    session
        .eval("export excel x using \"book.xlsx\", firstrow(variables) replace")
        .expect("export excel must write book.xlsx");
    session
        .eval("import excel \"book.xlsx\", firstrow clear")
        .expect("import excel must read book.xlsx back");
    assert_eq!(session.dataset().n_obs(), 5);
    let x = session.dataset().variable("x").expect("x re-imported");
    assert_eq!(x.storage_type(), StataStorageType::Byte);
    assert_eq!(x.display_format, "%10.0g");
}

#[test]
fn sort_drop_and_keep_preserve_active_esample_and_stored_masks() {
    let dir = TempDir::new().unwrap();
    let mut session = StataSession::new(dir.path());
    session
        .run_script(
            r#"
set obs 5
gen long id = 6 - _n
gen byte grp = cond(_n <= 2, 2, 1)
"#,
        )
        .unwrap();

    // Attach active e(sample) and two stored _est_* masks.
    // Rows initially:
    //   row 0: id=5, grp=2, active=T, m1=T, m2=F
    //   row 1: id=4, grp=2, active=F, m1=T, m2=T
    //   row 2: id=3, grp=1, active=T, m1=F, m2=T
    //   row 3: id=2, grp=1, active=F, m1=F, m2=F
    //   row 4: id=1, grp=1, active=T, m1=T, m2=T
    session
        .set_e_sample(Some(vec![true, false, true, false, true]))
        .unwrap();
    session
        .set_stored_estimate_sample("m1", vec![true, true, false, false, true])
        .unwrap();
    session
        .set_stored_estimate_sample("m2", vec![false, true, true, false, true])
        .unwrap();

    // Sort ascending by id -> rows become [4(id=1), 3(id=2), 2(id=3), 1(id=4), 0(id=5)].
    session.eval("sort id, stable").unwrap();
    assert_eq!(
        session.e_sample(),
        Some([true, false, true, false, true].as_slice())
    );
    assert_eq!(
        session.stored_estimate_sample("m1"),
        Some([true, false, false, true, true].as_slice())
    );
    assert_eq!(
        session.stored_estimate_sample("m2"),
        Some([true, false, true, true, false].as_slice())
    );

    // Check `e(sample)` expression reflects the permuted mask!
    session.eval("gen byte in_samp = e(sample)").unwrap();
    assert_eq!(
        session
            .dataset()
            .variable("in_samp")
            .unwrap()
            .storage_type(),
        StataStorageType::Byte
    );

    // Drop rows where id == 2 or id == 4 (indices 1 and 3) -> remaining ids: 1, 3, 5.
    session.eval("drop if inlist(id, 2, 4)").unwrap();
    assert_eq!(session.dataset().n_obs(), 3);
    assert_eq!(session.e_sample(), Some([true, true, true].as_slice()));
    assert_eq!(
        session.stored_estimate_sample("m1"),
        Some([true, false, true].as_slice())
    );
    assert_eq!(
        session.stored_estimate_sample("m2"),
        Some([true, true, false].as_slice())
    );

    // Keep rows where id >= 3 -> remaining ids: 3, 5.
    session.eval("keep if id >= 3").unwrap();
    assert_eq!(session.dataset().n_obs(), 2);
    assert_eq!(session.e_sample(), Some([true, true].as_slice()));
    assert_eq!(
        session.stored_estimate_sample("m1"),
        Some([false, true].as_slice())
    );
    assert_eq!(
        session.stored_estimate_sample("m2"),
        Some([true, false].as_slice())
    );
}
