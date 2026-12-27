//! Regression locks for the Milestone W2-B Adversarial Review #1 kernel findings
//! and Review #2 kernel findings (`r2_p1_*`).
//!
//! Every expected value below was observed by black-box differential runs against live
//! Stata/SE 19.5 (with `estout` for the `estpost`/`esttab`/`eststo` cases).

use rustata_kernel::session::{MatrixCell, StataMatrix, StataScalar, StataSession};

fn session_in(dir: &std::path::Path, script: &str) -> StataSession {
    let mut session = StataSession::new(dir);
    if let Err(err) = session.run_script(script) {
        panic!("script failed: {err}\n{script}");
    }
    session
}

fn session_with(script: &str) -> StataSession {
    session_in(std::path::Path::new("."), script)
}

fn num(value: Option<&StataScalar>) -> Option<f64> {
    match value {
        Some(StataScalar::Float(x)) => Some(*x),
        _ => None,
    }
}

fn e_num(s: &StataSession, key: &str) -> Option<f64> {
    num(s.e_returns().get_scalar(key))
}

fn r_num(s: &StataSession, key: &str) -> Option<f64> {
    num(s.r_returns().get_scalar(key))
}

fn sc(s: &StataSession, name: &str) -> Option<f64> {
    num(s.scalar(name))
}

fn sc_str(s: &StataSession, name: &str) -> String {
    match s.scalar(name) {
        Some(StataScalar::String(t)) => t.clone(),
        other => panic!("scalar {name} is not a string: {other:?}"),
    }
}

fn cell(m: &StataMatrix, r: usize, c: usize) -> Option<f64> {
    match m.values[r * m.cols + c] {
        MatrixCell::Finite(x) => Some(x),
        MatrixCell::Missing(_) => None,
    }
}

fn names(stripes: &[(String, String)]) -> Vec<String> {
    stripes
        .iter()
        .map(|(eq, t)| {
            if eq.is_empty() {
                t.clone()
            } else {
                format!("{eq}:{t}")
            }
        })
        .collect()
}

#[track_caller]
fn assert_close(actual: Option<f64>, expected: f64, tol: f64) {
    let a = actual.unwrap_or_else(|| panic!("expected {expected}, got missing"));
    let scale = expected.abs().max(1.0);
    assert!(
        (a - expected).abs() <= tol * scale,
        "expected {expected}, got {a}"
    );
}

fn e_matrix<'a>(s: &'a StataSession, name: &str) -> &'a StataMatrix {
    s.e_returns()
        .get_matrix(name)
        .unwrap_or_else(|| panic!("e({name}) missing"))
}

fn r_matrix<'a>(s: &'a StataSession, name: &str) -> &'a StataMatrix {
    s.r_returns()
        .get_matrix(name)
        .unwrap_or_else(|| panic!("r({name}) missing"))
}

const TABLE_DATA: &str = "clear all\n\
    set obs 40\n\
    gen double x = mod(_n*7, 13)/3\n\
    gen double z = mod(_n*5, 11)/2\n\
    gen g = mod(_n, 4)+1\n\
    gen double y = 1 + 0.5*x - 0.25*z + g/3 + mod(_n*3,7)/4\n\
    gen byte yb = y > 3.2\n";

const BY_DATA: &str = "clear all\n\
    set obs 30\n\
    gen g = ceil(_n/10)\n\
    sort g\n\
    gen double x = mod(_n*7,11)\n\
    gen double y = 2 + 0.5*x + mod(_n*3,5)\n";

// --- P0 #6 ------------------------------------------------------------------------------------

#[test]
fn p0_6_single_observation_mean_posts_finite_zero_spread() {
    let s = session_with("clear all\nset obs 1\ngen x = 2\nmean x\n");
    assert_eq!(cell(e_matrix(&s, "b"), 0, 0), Some(2.0));
    assert_eq!(cell(e_matrix(&s, "V"), 0, 0), Some(0.0));
    assert_eq!(cell(e_matrix(&s, "sd"), 0, 0), Some(0.0));
    assert_eq!(e_num(&s, "rank"), Some(0.0));
    assert_eq!(e_num(&s, "N"), Some(1.0));
    assert_eq!(e_num(&s, "df_r"), Some(0.0));
    let t = r_matrix(&s, "table");
    assert_eq!((t.rows, t.cols), (9, 1));
    assert_eq!(cell(t, 0, 0), Some(2.0));
    for row in [1, 2, 3, 4, 5, 7] {
        assert_eq!(cell(t, row, 0), None, "row {row} must be missing");
    }
    assert_eq!(cell(t, 6, 0), Some(0.0));
    assert_eq!(cell(t, 8, 0), Some(0.0));
    assert_eq!(r_num(&s, "level"), Some(95.0));
}

// --- P0 #7 + P1 #22 -----------------------------------------------------------------------------

#[test]
fn p0_7_log_append_preserves_existing_non_utf8_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keep.log");
    let original: &[u8] = &[0xff, 0xfe, b'o', b'l', b'd', b'\n', 0x80];
    std::fs::write(&path, original).unwrap();
    session_in(
        dir.path(),
        "log using keep.log, text append\ndisplay \"hello\"\nlog close\n",
    );
    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(original), "existing bytes were rewritten");
    let tail = String::from_utf8_lossy(&bytes[original.len()..]);
    assert!(tail.contains("hello"), "appended text missing: {tail:?}");
}

#[test]
fn p1_22_named_logs_track_status_and_return_values() {
    let dir = tempfile::tempdir().unwrap();
    let s = session_in(
        dir.path(),
        r#"
log using one.txt, text name(l1) replace
scalar a_name = "`r(name)'"
scalar a_status = "`r(status)'"
scalar a_type = "`r(type)'"
log using two.smcl, name(l2) replace
scalar b_type = "`r(type)'"
log off l1
scalar d_status = "`r(status)'"
display "while-off"
log query l1
scalar e_status = "`r(status)'"
scalar e_file = substr("`r(filename)'", -7, .)
log on l1
scalar f_status = "`r(status)'"
display "while-on"
capture log using three.txt, text name(l1)
scalar h_rc = _rc
log close l2
capture log query l2
scalar j_rc = _rc
log using four.txt, text replace
scalar k_name = "`r(name)'"
capture log using five.txt, text replace
scalar l_rc = _rc
log query
scalar m_name = "`r(name)'"
log close _all
capture log close
scalar q_rc = _rc
capture log off nosuch
scalar r_rc = _rc
"#,
    );
    assert_eq!(sc_str(&s, "a_name"), "l1");
    assert_eq!(sc_str(&s, "a_status"), "on");
    assert_eq!(sc_str(&s, "a_type"), "text");
    assert_eq!(sc_str(&s, "b_type"), "smcl");
    assert_eq!(sc_str(&s, "d_status"), "off");
    assert_eq!(sc_str(&s, "e_status"), "off");
    assert_eq!(sc_str(&s, "e_file"), "one.txt");
    assert_eq!(sc_str(&s, "f_status"), "on");
    assert_eq!(sc(&s, "h_rc"), Some(604.0));
    assert_eq!(sc(&s, "j_rc"), Some(111.0));
    assert_eq!(sc_str(&s, "k_name"), "<unnamed>");
    assert_eq!(sc(&s, "l_rc"), Some(604.0));
    assert_eq!(sc_str(&s, "m_name"), "<unnamed>");
    assert_eq!(sc(&s, "q_rc"), Some(606.0));
    assert_eq!(sc(&s, "r_rc"), Some(111.0));
    let one = std::fs::read_to_string(dir.path().join("one.txt")).unwrap();
    assert!(one.contains("while-on"));
    assert!(!one.contains("while-off"), "log off must suspend logging");
    assert!(dir.path().join("two.smcl").exists());
}

// --- areg ---------------------------------------------------------------------------

#[test]
fn p1_1_areg_auxiliary_fit_excludes_absorbed_collinear_regressors() {
    let s = session_with(
        "clear all\nset obs 48\ngen g = mod(_n,6)\ngen x = g\n\
         gen y = 50*g + mod(3*_n,11)\ngen z = mod(_n*5,7)\n\
         areg y x, absorb(g)\nscalar a_r2c = e(r2_c)\nscalar a_Fa = e(F_absorb)\n\
         scalar a_dfm = e(df_m)\nareg y x z, absorb(g)\n",
    );
    assert_close(sc(&s, "a_r2c"), 0.0, 1e-12);
    assert_close(sc(&s, "a_Fa"), 6_243.203_994_673_7, 1e-9);
    assert_eq!(sc(&s, "a_dfm"), Some(0.0));
    assert_close(e_num(&s, "r2_c"), 0.000_818_127_3, 1e-6);
    assert_close(e_num(&s, "F_absorb"), 6_236.294_232_412, 1e-9);
}

#[test]
fn p1_2_clustered_areg_df_m_reflects_rank_deficient_cluster_vce() {
    let s = session_with(
        "clear all\nset obs 48\ngen g = mod(_n,6)\ngen double x1 = mod(_n*7,13)/3\n\
         gen double x2 = mod(_n*5,11)/2\n\
         gen double y = 1 + x1 - 0.5*x2 + g + mod(_n*13,19)/7\ngen cl = mod(_n,2)\n\
         areg y x1 x2, absorb(g) vce(cluster cl)\n",
    );
    assert_eq!(e_num(&s, "rank"), Some(1.0));
    assert_eq!(e_num(&s, "df_m"), Some(1.0));
    assert_eq!(e_num(&s, "rank_mb"), Some(3.0));
    assert_eq!(e_num(&s, "N_clust"), Some(2.0));
}

// --- estpost margins ----------------------------------------------------------------

const MARGINS_DATA: &str = "clear all\nset obs 30\ngen g = mod(_n,3)\n\
    gen double x = mod(_n*7,11)/3\n\
    gen double y = 1 + 0.4*x - 0.3*(g==1)*x + 0.2*(g==0)*x + mod(_n*3,5)/4\n";

#[test]
fn p1_3_margins_keeps_explicit_base_of_interaction_only_factor() {
    let s = session_with(&format!(
        "{MARGINS_DATA}regress y ib2.g#c.x\nestpost margins, dydx(g)\n"
    ));
    let b = e_matrix(&s, "b");
    assert_eq!(names(&b.col_stripes), ["0.g", "1.g", "2b.g"]);
    assert_close(cell(b, 0, 0), 0.441_850_50, 1e-7);
    assert_close(cell(b, 0, 1), -0.473_567_96, 1e-7);
    assert_eq!(cell(b, 0, 2), Some(0.0));
}

#[test]
fn p1_4_margins_posts_the_margins_sample_size() {
    let s = session_with(&format!(
        "{MARGINS_DATA}regress y x\nreplace x = . in 3\nestpost margins, dydx(x)\n"
    ));
    assert_eq!(e_num(&s, "N"), Some(29.0));
    assert_eq!(cell(e_matrix(&s, "_N"), 0, 0), Some(29.0));
}

// --- by prefix ----------------------------------------------------------------------

#[test]
fn p1_5_by_regress_skips_empty_groups_with_dataset_wide_n() {
    let s = session_with(&format!(
        "{BY_DATA}capture noisily by g: regress y x if _n<=5\nscalar a_rc = _rc\n\
         scalar a_N = e(N)\n\
         capture noisily by g: regress y x if _n>_N-4\nscalar b_rc = _rc\n\
         eststo clear\ncapture noisily by g: eststo: regress y x if _n<=5\n\
         scalar e_rc = _rc\ncapture estimates restore est1\nscalar e1_rc = _rc\n\
         scalar e1_N = e(N)\ncapture estimates restore est2\nscalar e2_rc = _rc\n\
         regress y x\ncapture noisily by g: regress y x if g==1 | _n==30\n\
         scalar i_rc = _rc\nscalar i_N = e(N)\n"
    ));
    assert_eq!(sc(&s, "a_rc"), Some(0.0));
    // The last group's empty sample (r(2000)) clears regress's e().
    assert_eq!(sc(&s, "a_N"), None);
    assert_eq!(sc(&s, "b_rc"), Some(0.0));
    assert_eq!(sc(&s, "e_rc"), Some(0.0));
    assert_eq!(sc(&s, "e1_rc"), Some(0.0));
    assert_eq!(sc(&s, "e1_N"), Some(5.0));
    assert_eq!(sc(&s, "e2_rc"), Some(111.0));
    // Group 2 is empty (r(2000) clears e()); group 3's single row is r(2001), which keeps
    // that (cleared) state: still rc 0 overall.
    assert_eq!(sc(&s, "i_rc"), Some(0.0));
    assert_eq!(sc(&s, "i_N"), None);

    let s = session_with(&format!("{BY_DATA}by g: regress y x if _n>_N-4\n"));
    assert_eq!(e_num(&s, "N"), Some(4.0));
    let b = e_matrix(&s, "b");
    assert_close(cell(b, 0, 0), 0.970_967_741_9, 1e-9);
}

#[test]
fn p1_6_by_mean_is_rc_190_but_by_eststo_mean_runs() {
    let s = session_with(&format!(
        "{BY_DATA}capture by g: mean y\nscalar c_rc = _rc\ncapture bysort g: mean y\n\
         scalar c2_rc = _rc\neststo clear\nby g: eststo: mean y\n\
         scalar d_names = \"`e(_estimates_name)'\"\n"
    ));
    assert_eq!(sc(&s, "c_rc"), Some(190.0));
    assert_eq!(sc(&s, "c2_rc"), Some(190.0));
    assert_eq!(sc_str(&s, "d_names"), "est3");
    assert_close(cell(e_matrix(&s, "b"), 0, 0), 6.35, 1e-12);
}

// --- P1 #7 - #10, P2 #1 (qreg / rreg) -----------------------------------------------------------

#[test]
fn p1_7_qreg_rejects_a_perfect_fit() {
    // Supersedes the Review #1 fixture: Stata/SE 19.5 answers this exact fit
    // with r(498) (its own rounding lets some other sizes through, e.g. N = 30).
    let s = session_with(
        "clear all\nset obs 20\ngen double x = _n\ngen double y = 2*x + 3\n\
         capture qreg y x\nscalar rc = _rc\n",
    );
    assert_eq!(sc(&s, "rc"), Some(498.0));
}

#[test]
fn p1_8_qreg_omits_a_negligible_regressor() {
    let s = session_with(
        "clear all\nset obs 20\ngen double x = _n\ngen double xs = x*1e-12\n\
         gen double y = 35 + mod(_n*7,5)\nqreg y xs\n",
    );
    let b = e_matrix(&s, "b");
    assert_eq!(names(&b.col_stripes), ["o.xs", "_cons"]);
    assert_eq!(cell(b, 0, 0), Some(0.0));
    assert_close(cell(b, 0, 1), 37.0, 1e-12);
}

#[test]
fn p1_9_qreg_rejects_time_series_operators() {
    let s = session_with(
        "clear all\nset obs 20\ngen t = _n\ngen double x = _n\ngen double y = 2*x\n\
         tsset t\ncapture qreg y L.x\nscalar ql_rc = _rc\n",
    );
    assert_eq!(sc(&s, "ql_rc"), Some(101.0));
}

#[test]
fn p1_10_rreg_iterate_must_be_positive_and_p2_1_intercept_only_has_no_beta() {
    let s = session_with(
        "clear all\nset obs 20\ngen double x = _n\ngen double y = 2*x + mod(_n*3,7)\n\
         capture rreg y x, iterate(0)\nscalar rr0_rc = _rc\n\
         capture rreg y x, iterate(-1)\nscalar rrm_rc = _rc\n\
         capture rreg y x, iterate(1)\nscalar rr1_rc = _rc\nrreg y\n",
    );
    assert_eq!(sc(&s, "rr0_rc"), Some(198.0));
    assert_eq!(sc(&s, "rrm_rc"), Some(198.0));
    assert_eq!(sc(&s, "rr1_rc"), Some(0.0));
    assert!(s.e_returns().get_matrix("beta").is_none());
    assert!(s.e_returns().get_matrix("b").is_some());
}

// --- level / r(table) -------------------------------------------------------------

#[track_caller]
fn assert_table_column(t: &StataMatrix, col: usize, expected: [Option<f64>; 9]) {
    for (row, want) in expected.into_iter().enumerate() {
        match want {
            Some(v) => assert_close(cell(t, row, col), v, 1e-7),
            None => assert_eq!(cell(t, row, col), None, "row {row} must be missing"),
        }
    }
}

#[test]
fn p1_12_regress_posts_stata_r_table_even_when_quiet() {
    let s = session_with(&format!("{TABLE_DATA}quietly regress y x z\n"));
    let t = r_matrix(&s, "table");
    assert_eq!(
        names(&t.row_stripes),
        ["b", "se", "t", "pvalue", "ll", "ul", "df", "crit", "eform"]
    );
    assert_eq!(names(&t.col_stripes), ["x", "z", "_cons"]);
    assert_table_column(
        t,
        0,
        [
            Some(0.461_631_95),
            Some(0.102_820_64),
            Some(4.489_681_52),
            Some(0.000_067_39),
            Some(0.253_297_53),
            Some(0.669_966_36),
            Some(37.0),
            Some(2.026_192_46),
            Some(0.0),
        ],
    );
}

#[test]
fn p1_11_level_option_drives_r_level_and_r_table() {
    let s = session_with(&format!("{TABLE_DATA}regress y x z, level(90)\n"));
    assert_eq!(r_num(&s, "level"), Some(90.0));
    let t = r_matrix(&s, "table");
    assert_close(cell(t, 4, 0), 0.288_163_90, 1e-7);
    assert_close(cell(t, 5, 0), 0.635_100_00, 1e-7);
    assert_close(cell(t, 7, 0), 1.687_093_62, 1e-7);

    let s = session_with(&format!("{TABLE_DATA}mean y x, level(80)\n"));
    assert_eq!(r_num(&s, "level"), Some(80.0));
    let t = r_matrix(&s, "table");
    assert_table_column(
        t,
        0,
        [
            Some(2.956_25),
            Some(0.173_478_26),
            Some(17.041_040_07),
            Some(0.0),
            Some(2.730_097_04),
            Some(3.182_402_96),
            Some(39.0),
            Some(1.303_638_59),
            Some(0.0),
        ],
    );

    let s = session_with(&format!("{TABLE_DATA}probit yb x z, level(85)\n"));
    assert_eq!(r_num(&s, "level"), Some(85.0));
    let t = r_matrix(&s, "table");
    assert_eq!(names(&t.row_stripes)[2], "z");
    assert_eq!(names(&t.col_stripes), ["yb:x", "yb:z", "yb:_cons"]);
    assert_eq!(cell(t, 6, 0), None, "probit df is missing");
    assert_close(cell(t, 7, 0), 1.439_531_47, 1e-7);
    assert_close(cell(t, 4, 0), 0.404_081_00, 1e-6);

    let s = session_with(&format!(
        "{TABLE_DATA}quietly areg y x z, absorb(g) level(90)\n"
    ));
    assert_eq!(r_num(&s, "level"), Some(90.0));
    let t = r_matrix(&s, "table");
    assert_eq!(cell(t, 6, 0), Some(34.0));
    assert_close(cell(t, 7, 0), 1.690_924_26, 1e-7);
    assert_close(cell(t, 4, 0), 0.325_782_82, 1e-7);

    // qreg's Hall-Sheather bandwidth uses the level too, so the standard errors move.
    let s = session_with(&format!("{TABLE_DATA}quietly qreg y x z, level(90)\n"));
    assert_eq!(r_num(&s, "level"), Some(90.0));
    let t = r_matrix(&s, "table");
    assert_close(cell(t, 1, 0), 0.155_330_95, 1e-6);
    assert_close(cell(t, 4, 0), 0.147_664_37, 1e-6);

    let s = session_with(&format!("{TABLE_DATA}quietly rreg y x z, level(90)\n"));
    assert_eq!(r_num(&s, "level"), Some(90.0));
    let t = r_matrix(&s, "table");
    assert_close(cell(t, 7, 0), 1.687_093_62, 1e-7);
    assert_close(cell(t, 4, 0), 0.265_432_75, 1e-6);

    let s = session_with(&format!(
        "{TABLE_DATA}regress y x z\nestpost margins, dydx(x z) level(90)\n"
    ));
    assert_eq!(e_num(&s, "level"), Some(90.0));
    assert_eq!(r_num(&s, "level"), None, "estpost margins leaves r() empty");
    let t = e_matrix(&s, "table");
    assert_close(cell(t, 4, 0), 0.288_163_90, 1e-7);
    assert_close(cell(t, 7, 0), 1.687_093_62, 1e-7);

    let s = session_with(&format!(
        "{TABLE_DATA}capture regress y x, level(5)\nscalar bad_rc = _rc\n\
         capture regress y x, level(99.995)\nscalar bad2_rc = _rc\n\
         regress y x, level(99.99)\n"
    ));
    assert_eq!(sc(&s, "bad_rc"), Some(198.0));
    assert_eq!(sc(&s, "bad2_rc"), Some(198.0));
    assert_eq!(r_num(&s, "level"), Some(99.99));
}

// --- RNG -------------------------------------------------------------------------------

#[test]
fn p1_13_degenerate_rng_arguments_do_not_consume_draws() {
    let s = session_with(
        "set seed 1\nscalar a1 = rnormal(8,0)\nscalar a2 = runiform()\n\
         set seed 1\nscalar c1 = runiform(2,1)\nscalar c2 = runiform()\n\
         set seed 1\nscalar c3 = runiform(.,1)\nscalar c4 = runiform()\n\
         set seed 1\nscalar c7 = rnormal(8,-1)\nscalar c8 = runiform()\n\
         set seed 1\nscalar c11 = rnormal(1,.)\nscalar c12 = runiform()\n",
    );
    assert_eq!(sc(&s, "a1"), Some(8.0));
    for name in ["c1", "c3", "c7", "c11"] {
        assert_eq!(sc(&s, name), None, "{name} must be missing");
    }
    for name in ["a2", "c2", "c4", "c8", "c12"] {
        assert_close(sc(&s, name), 0.133_876_644_0, 1e-9);
    }
}

// --- estpost tabstat --------------------------------------------------------------

#[test]
fn p1_14_estpost_tabstat_missing_adds_missing_value_groups() {
    let s = session_with(
        "clear all\nset obs 8\n\
         gen g = cond(_n<=2, 1, cond(_n<=4, 2, cond(_n<=6, ., .a)))\n\
         gen double x = _n\ngen double y = 10*_n\n\
         estpost tabstat x, by(g) missing\nscalar n1 = e(N)\nmatrix m1 = e(mean)\n\
         estpost tabstat x y, by(g) missing statistics(mean count)\n",
    );
    let m1 = s.matrix("m1").expect("m1");
    assert_eq!(
        names(&m1.col_stripes),
        ["1", "2", "_missing_", "_missing_a", "Total"]
    );
    let means: Vec<_> = (0..5).map(|c| cell(m1, 0, c).unwrap()).collect();
    assert_eq!(means, [1.5, 3.5, 5.5, 7.5, 4.5]);
    assert_eq!(sc(&s, "n1"), Some(8.0));
    let mx = e_matrix(&s, "x");
    assert_eq!(
        names(&mx.col_stripes),
        [
            "1:mean",
            "1:count",
            "2:mean",
            "2:count",
            "_missing_:mean",
            "_missing_:count",
            "_missing_a:mean",
            "_missing_a:count",
            "Total:mean",
            "Total:count"
        ]
    );
}

#[test]
fn p1_15_estpost_tabstat_n_counts_rows_with_any_requested_value() {
    let s = session_with(
        "clear all\nset obs 3\ngen double x = cond(_n==1, 5, .)\n\
         gen double y = cond(_n==2, 7, .)\nestpost tabstat x y\nscalar n6 = e(N)\n\
         estpost tabstat x\nscalar n9 = e(N)\ngen g = _n\nestpost tabstat x y, by(g)\n",
    );
    assert_eq!(sc(&s, "n6"), Some(2.0));
    assert_eq!(sc(&s, "n9"), Some(1.0));
    assert_eq!(e_num(&s, "N"), Some(2.0));
    // Group 3 holds no requested value, so it is not a column.
    assert_eq!(names(&e_matrix(&s, "x").col_stripes), ["1", "2", "Total"]);
}

// --- P1 #16 - #18 (esttab) ----------------------------------------------------------------------

const ESTTAB_DATA: &str = "clear all\nset obs 40\ngen g = mod(_n,2)+1\n\
    gen double x = mod(_n*7,13)/3\ngen double y = 1 + 2*x + mod(_n*5,11)/20\n";

/// Join lines with a trailing newline each (as esttab writes them).
fn lines(rows: &[&str]) -> String {
    rows.iter().map(|r| format!("{r}\n")).collect()
}

fn read(dir: &tempfile::TempDir, name: &str) -> String {
    std::fs::read_to_string(dir.path().join(name)).unwrap()
}

#[test]
fn p1_16_esttab_keeps_equation_groups() {
    let dir = tempfile::tempdir().unwrap();
    let s = session_in(
        dir.path(),
        &format!(
            "{ESTTAB_DATA}estpost tabstat x y, by(g) statistics(mean sd) columns(statistics)\n\
             esttab using t1b.tex, replace cells(\"mean sd\")\n"
        ),
    );
    let expected = lines(&[
        "{",
        r"\def\sym#1{\ifmmode^{#1}\else\(^{#1}\)\fi}",
        r"\begin{tabular}{l*{1}{cc}}",
        r"\hline\hline",
        r"            &\multicolumn{2}{c}{(1)}  \\",
        r"            &\multicolumn{2}{c}{}     \\",
        r"            &        mean&          sd\\",
        r"\hline",
        r"1           &            &            \\",
        r"x           &    1.766667&    1.155207\\",
        r"y           &    4.805833&    2.218103\\",
        r"\hline",
        r"2           &            &            \\",
        r"x           &        2.25&    1.319556\\",
        r"y           &      5.7425&    2.545237\\",
        r"\hline",
        r"Total       &            &            \\",
        r"x           &    2.008333&    1.248332\\",
        r"y           &    5.274167&    2.403733\\",
        r"\hline",
        r"\(N\)       &          40&            \\",
        r"\hline\hline",
        r"\end{tabular}",
        "}",
    ]);
    assert_eq!(read(&dir, "t1b.tex"), expected);
    let coefs = r_matrix(&s, "coefs");
    assert_eq!(
        names(&coefs.row_stripes),
        ["1:x", "1:y", "2:x", "2:y", "Total:x", "Total:y"]
    );
    assert_eq!(names(&coefs.col_stripes), ["active:mean", "active:sd"]);
    assert_close(cell(coefs, 2, 0), 2.25, 1e-12);
}

#[test]
fn p1_17_esttab_fragment_emits_only_the_table_body() {
    let dir = tempfile::tempdir().unwrap();
    session_in(
        dir.path(),
        &format!(
            "{ESTTAB_DATA}regress y x\neststo m1\n\
             esttab m1 using t2.tex, replace fragment\n\
             esttab m1 using t2b.tex, replace fragment booktabs\n"
        ),
    );
    let expected = lines(&[
        r"            &\multicolumn{1}{c}{(1)}\\",
        r"            &\multicolumn{1}{c}{y}\\",
        r"\hline",
        r"x           &       1.923\sym{***}\\",
        r"            &    (117.22)         \\",
        "[1em]",
        r"\_cons      &       1.412\sym{***}\\",
        r"            &     (36.54)         \\",
        r"\hline",
        r"\(N\)       &          40         \\",
    ]);
    assert_eq!(read(&dir, "t2.tex"), expected);
    let booktabs = read(&dir, "t2b.tex");
    assert!(booktabs.contains("\\midrule\n") && booktabs.contains("\\addlinespace\n"));
    for absent in [
        "tabular",
        "toprule",
        "bottomrule",
        "footnotesize",
        "\\def\\sym",
    ] {
        assert!(
            !booktabs.contains(absent),
            "fragment must not contain {absent}"
        );
    }
}

#[test]
fn p1_18_esttab_honors_significant_digit_g_formats() {
    let dir = tempfile::tempdir().unwrap();
    session_in(
        dir.path(),
        &format!(
            "{ESTTAB_DATA}regress y x\neststo m1\n\
             esttab m1 using t3.tex, replace b(%12.2g) se(%12.2g)\n\
             esttab m1 using t3b.tex, replace b(%9.3g) se(%7.1g)\n"
        ),
    );
    let t3 = read(&dir, "t3.tex");
    assert!(t3.contains(&lines(&[
        r"x           &         1.9\sym{***}\\",
        r"            &      (.016)         \\",
    ])));
    assert!(t3.contains(&lines(&[
        r"\_cons      &         1.4\sym{***}\\",
        r"            &      (.039)         \\",
    ])));
    assert!(t3.contains("Standard errors in parentheses"));
    let t3b = read(&dir, "t3b.tex");
    assert!(t3b.contains(&lines(&[
        r"x           &        1.92\sym{***}\\",
        r"            &      (.016)         \\",
    ])));
    assert!(t3b.contains(&lines(&[r"\_cons      &        1.41\sym{***}\\"])));
}

// --- eststo / estadd --------------------------------------------------------------

#[test]
fn p1_19_restoring_an_existing_eststo_name_keeps_the_counter() {
    let s = session_with(&format!(
        "{ESTTAB_DATA}regress y x\neststo clear\neststo a\neststo a\neststo\n"
    ));
    assert_eq!(s.global_macro("eststo"), Some("a est2"));
}

#[test]
fn p1_20_estadd_to_the_active_stored_set_updates_e() {
    let s = session_with(&format!(
        "{ESTTAB_DATA}regress y x\neststo a\nestadd scalar foo = 5 : a\nscalar now = e(foo)\n\
         regress y\nestimates restore a\nscalar stored = e(foo)\n"
    ));
    assert_eq!(sc(&s, "now"), Some(5.0));
    assert_eq!(sc(&s, "stored"), Some(5.0));
}

// --- levelsof --------------------------------------------------------------------------

#[test]
fn p1_21_levelsof_without_nonmissing_values_succeeds() {
    let s = session_with(
        "clear all\nset obs 3\ngen x = .\ngen y = _n\n\
         levelsof x, local(lx)\nscalar a_r = r(r)\nscalar a_N = r(N)\n\
         scalar a_l = \"[`lx'][`r(levels)']\"\n\
         capture levelsof y if 0\nscalar c_rc = _rc\n",
    );
    assert_eq!(sc(&s, "a_r"), Some(0.0));
    assert_eq!(sc(&s, "a_N"), Some(0.0));
    assert_eq!(sc_str(&s, "a_l"), "[][]");
    assert_eq!(sc(&s, "c_rc"), Some(0.0));
}

// --- %w.dg -----------------------------------------------------------------------------

#[test]
fn p1_23_significant_digit_g_format_never_exceeds_width() {
    let s = session_with(
        "scalar f1 = string(0.0000001234, \"%8.6g\")\n\
         scalar f2 = string(123456789, \"%8.6g\")\n\
         scalar f3 = string(-0.0000001234, \"%8.6g\")\n\
         scalar f4 = string(0.0000001234, \"%9.6g\")\n\
         scalar f5 = string(1234567, \"%7.3g\")\n\
         scalar f6 = string(0.00001234, \"%6.2g\")\n",
    );
    for (name, want) in [
        ("f1", "1.2e-07"),
        ("f2", "1.2e+08"),
        ("f3", "-1.2e-07"),
        ("f4", "1.23e-07"),
        ("f5", "1.2e+06"),
        ("f6", "1.2e-05"),
    ] {
        assert_eq!(sc_str(&s, name), want, "{name}");
    }
}

// --- macros -----------------------------------------------------------------------

#[test]
fn p1_24_nested_braced_global_references_expand() {
    let s = session_with("global k x\nglobal prex hello\nscalar g1 = \"${pre${k}}\"\n");
    assert_eq!(sc_str(&s, "g1"), "hello");
}

#[test]
fn p1_25_macro_drop_all_drops_locals_and_globals() {
    let s = session_with("local x 1\nglobal gg 2\nmacro drop _all\nscalar d1 = \"[`x'][$gg]\"\n");
    assert_eq!(sc_str(&s, "d1"), "[][]");
}

// --- e(scalars) order -------------------------------------------------------------------

#[test]
fn p2_2_e_scalars_list_follows_stata_posting_order() {
    let s = session_with(&format!(
        "{TABLE_DATA}regress y x z\nlocal sc : e(scalars)\nscalar reg = \"`sc'\"\n\
         mean y x\nlocal sc : e(scalars)\nscalar mn = \"`sc'\"\n"
    ));
    assert_eq!(
        sc_str(&s, "reg"),
        "N sum_w df_m df_r F r2 rmse mss rss r2_a ll ll_0 rank"
    );
    assert_eq!(sc_str(&s, "mn"), "df_r N_over N version k_eq rank");
}

#[test]
fn w2_5_summarize_empty_sample_posts_r_sum_zero() {
    let s = session_with(
        "clear\nset obs 3\ngen x = .\ngen w = 2\n\
         summarize x\nscalar s1 = r(sum)\nscalar n1 = r(N)\nscalar sw1 = r(sum_w)\n\
         summarize x, meanonly\nscalar s2 = r(sum)\n\
         summarize x [aw=w], meanonly\nscalar s3 = r(sum)\nscalar sw3 = r(sum_w)\n\
         summarize x, detail\nscalar s4 = r(sum)\n",
    );
    assert_eq!(sc(&s, "n1"), Some(0.0));
    assert_eq!(sc(&s, "sw1"), Some(0.0));
    assert_eq!(sc(&s, "s1"), Some(0.0));
    assert_eq!(sc(&s, "s2"), Some(0.0));
    assert_eq!(sc(&s, "s3"), Some(0.0));
    assert_eq!(sc(&s, "sw3"), Some(0.0));
    assert_eq!(sc(&s, "s4"), Some(0.0));
}

// =================================================================================================
// W2-B Adversarial Review #2 (P1 #1 - #8)
// =================================================================================================

/// Every `r()` entry as `s:name` (scalar), `m:name` (macro) or `x:name` (matrix).
fn r_keys(s: &StataSession) -> Vec<String> {
    let r = s.r_returns();
    let mut out: Vec<String> = r.scalars.keys().map(|k| format!("s:{k}")).collect();
    out.extend(r.macros.keys().map(|k| format!("m:{k}")));
    out.extend(r.matrices.keys().map(|k| format!("x:{k}")));
    out
}

/// Relative closeness (exact zero when `expected` is zero).
#[track_caller]
fn assert_rel(actual: Option<f64>, expected: f64, tol: f64) {
    let a = actual.unwrap_or_else(|| panic!("expected {expected:e}, got missing"));
    if expected == 0.0 {
        assert_eq!(a, 0.0, "expected 0, got {a:e}");
        return;
    }
    assert!(
        ((a - expected) / expected).abs() <= tol,
        "expected {expected:e}, got {a:e}"
    );
}

// --- qreg ----------------------------------------------------------------------------

#[test]
fn r2_p1_1_qreg_large_outcome_offset_keeps_sparsity_and_se() {
    let s = session_with(
        "clear all\nset obs 100\ngen double x = _n\n\
         gen double y = 1e9 + 2*x + mod(_n*13,23)/1000\nqreg y x\n",
    );
    let b = e_matrix(&s, "b");
    assert_rel(cell(b, 0, 0), 2.0, 1e-12);
    assert_rel(cell(b, 0, 1), 1000000000.011, 1e-15);
    assert_rel(e_num(&s, "sparsity"), 0.023887300111750963, 1e-9);
    assert_rel(e_num(&s, "bwidth"), 0.20931604694700315, 1e-12);
    let se = cell(e_matrix(&s, "V"), 0, 0).map(f64::sqrt);
    assert_rel(se, 4.1376086305236346e-05, 1e-9);
}

#[test]
fn r2_p1_1_qreg_exact_fits_are_r498_and_display_options_are_rejected() {
    let s = session_with(
        "clear all\nset obs 20\ngen double x = _n\ngen double y = x\n\
         capture qreg y x\nscalar rc_identity = _rc\n\
         replace y = 5\ncapture qreg y x\nscalar rc_constant = _rc\n\
         replace y = 2*x + 3\ncapture qreg y x, quantile(.25)\nscalar rc_q25 = _rc\n\
         replace y = mod(_n*7,5)\n\
         capture qreg y x, nocoef\nscalar rc_nocoef = _rc\n\
         capture qreg y x, notable\nscalar rc_notable = _rc\n\
         capture qreg y x, noheader\nscalar rc_noheader = _rc\n",
    );
    for key in ["rc_identity", "rc_constant", "rc_q25"] {
        assert_eq!(sc(&s, key), Some(498.0), "{key}");
    }
    for key in ["rc_nocoef", "rc_notable", "rc_noheader"] {
        assert_eq!(sc(&s, key), Some(198.0), "{key}");
    }
}

// --- p-values ------------------------------------------------------------------------

#[test]
fn r2_p1_2_r_table_p_values_keep_their_tails() {
    let s = session_with(&format!("{ESTTAB_DATA}regress y x\n"));
    let t = r_matrix(&s, "table");
    assert_rel(cell(t, 2, 0), 117.22007316310686, 1e-12);
    assert_rel(cell(t, 3, 0), 3.025417088283565e-50, 1e-11);
    assert_rel(cell(t, 3, 1), 3.2769589779827563e-31, 1e-11);
    let s = session_with(&format!("{ESTTAB_DATA}mean y x\n"));
    let t = r_matrix(&s, "table");
    assert_rel(cell(t, 3, 0), 1.1373635908463274e-16, 1e-11);
    assert_rel(cell(t, 3, 1), 1.5618984136920552e-12, 1e-11);
}

#[test]
fn r2_p1_2_two_sided_tails_match_stata_ttail_and_normal() {
    use rustata_kernel::estimation::result::two_sided_tail;
    // `2*ttail(df, t)` for df in rows and t in columns.
    let ts = [0.5, 2.0, 10.0, 30.273_736, 117.0, 1000.0, 100_000.0, 1e10];
    let grid: [(f64, [f64; 8]); 6] = [
        (
            1.0,
            [
                0.7048327646991336,
                0.2951672353008664,
                0.06345103486110712,
                0.021021138038733747,
                0.005441062145880268,
                0.0006366195601611177,
                6.366197723463607e-06,
                6.366197723675813e-11,
            ],
        ),
        (
            3.0,
            [
                0.651447964848151,
                0.1393259685588431,
                0.0021283990584141494,
                7.917159785311324e-05,
                1.3765720890043397e-06,
                2.2053076425765997e-09,
                2.2053155808932506e-15,
                2.205315581687153e-30,
            ],
        ),
        (
            10.0,
            [
                0.6278936057429729,
                0.07338803477074039,
                1.5895531755964102e-06,
                3.621078425450566e-11,
                5.1025631938113764e-17,
                2.4608247101732647e-26,
                2.4609374887207093e-46,
                2.460937500000002e-96,
            ],
        ),
        (
            38.0,
            [
                0.6199583140362965,
                0.052685070967667044,
                3.4141259406934424e-12,
                3.293953975013783e-28,
                3.2487366540815403e-50,
                1.3328277061868245e-85,
                1.3337661688585805e-161,
                0.0,
            ],
        ),
        (
            200.0,
            [
                0.6176247523164607,
                0.04685318618707099,
                2.3774831444207506e-19,
                1.2895542252879133e-76,
                3.889575395596311e-186,
                0.0,
                0.0,
                0.0,
            ],
        ),
        (
            100_000.0,
            [
                0.617076177654418,
                0.045502963457506436,
                1.56330153002074e-23,
                2.0586604039466985e-200,
                0.0,
                0.0,
                0.0,
                0.0,
            ],
        ),
    ];
    for (df, row) in grid {
        for (t, expected) in ts.iter().zip(row) {
            assert_rel(Some(two_sided_tail(*t, Some(df))), expected, 1e-9);
            assert_rel(Some(two_sided_tail(-*t, Some(df))), expected, 1e-9);
        }
    }
    // `2*normal(-z)`.
    let normal = [
        (0.5, 0.6170750774519739),
        (2.0, 0.045500263896358424),
        (5.0, 5.733031437583878e-07),
        (10.0, 1.5239706048321054e-23),
        (20.0, 5.5072482372124675e-89),
        (30.0, 9.813427854296374e-198),
        (37.0, 1.1451142445049154e-299),
        (38.0, 0.0),
        (38.5, 0.0),
    ];
    for (z, expected) in normal {
        assert_rel(Some(two_sided_tail(z, None)), expected, 1e-13);
    }
    assert!(two_sided_tail(f64::NAN, None).is_nan());
    assert_eq!(two_sided_tail(f64::INFINITY, Some(5.0)), 0.0);
    assert_eq!(two_sided_tail(f64::INFINITY, None), 0.0);
}

// --- estimates restore / drop / clear ------------------------------------------------

#[test]
fn r2_p1_3_estimates_restore_replaces_r_with_r_names() {
    let base = format!(
        "{ESTTAB_DATA}regress y x\nestimates store a\nregress y\nestimates store b\nregress y x\n"
    );
    let s = session_with(&format!("{base}estimates restore a\n"));
    assert_eq!(r_keys(&s), ["m:names"]);
    assert_eq!(s.r_returns().get_macro("names"), Some("a"));
    // Restoring the set that is already active still posts `r(names)`.
    let s = session_with(&format!(
        "{base}estimates restore b\nsummarize x\nestimates restore b\n"
    ));
    assert_eq!(r_keys(&s), ["m:names"]);
    assert_eq!(s.r_returns().get_macro("names"), Some("b"));
    // A failed restore (unknown or missing name) is r(111) and leaves `r()` empty.
    for arg in ["zz", ""] {
        let s = session_with(&format!(
            "{base}summarize x\ncapture estimates restore {arg}\nscalar rc = _rc\n"
        ));
        assert_eq!(sc(&s, "rc"), Some(111.0), "restore {arg:?}");
        assert!(r_keys(&s).is_empty(), "restore {arg:?}: {:?}", r_keys(&s));
    }
}

#[test]
fn r2_p1_3_estimates_drop_clear_and_dir_post_r_names() {
    let base =
        format!("{ESTTAB_DATA}regress y x\nestimates store a\nregress y\nestimates store b\n");
    let s = session_with(&format!("{base}estimates dir\n"));
    assert_eq!(s.r_returns().get_macro("names"), Some("a b"));
    let s = session_with(&format!("{base}summarize x\nestimates drop b\n"));
    assert_eq!(r_keys(&s), ["m:names"]);
    assert_eq!(s.r_returns().get_macro("names"), Some("b"));
    let s = session_with(&format!("{base}summarize x\nestimates clear\n"));
    assert_eq!(s.r_returns().get_macro("names"), Some("a b"));
    let s = session_with(&format!(
        "{base}estimates clear\nsummarize x\nestimates dir\n"
    ));
    assert!(r_keys(&s).is_empty());
    // Dropping (or clearing) the active set removes `e(_estimates_name)`.
    for (store, tail) in [
        ("estimates store d", "estimates drop d"),
        ("estimates store d", "estimates clear"),
        ("eststo d", "eststo clear"),
    ] {
        let s = session_with(&format!("{base}regress y x\n{store}\n{tail}\n"));
        assert_eq!(
            s.e_returns().get_macro("_estimates_name"),
            None,
            "after {tail}"
        );
    }
}

// --- nocoef / notable / noheader -----------------------------------------------------

#[test]
fn r2_p1_4_nocoef_and_notable_post_no_r_table() {
    for opt in ["nocoef", "notable", "nocoef noheader", "nocoef level(90)"] {
        let s = session_with(&format!("{TABLE_DATA}probit yb x z, {opt}\n"));
        assert_eq!(r_keys(&s), ["s:is_svysum"], "probit, {opt}");
        assert_eq!(r_num(&s, "is_svysum"), Some(0.0));
    }
    for opt in ["nocoef", "notable"] {
        let s = session_with(&format!("{TABLE_DATA}logit yb x z, {opt}\n"));
        assert_eq!(r_keys(&s), ["s:is_svysum"], "logit, {opt}");
    }
    for cmd in [
        "regress y x z, notable",
        "regress y x z, notab",
        "regress y x z, notabl",
    ] {
        let s = session_with(&format!("{TABLE_DATA}summarize x\n{cmd}\n"));
        assert!(r_keys(&s).is_empty(), "{cmd}: {:?}", r_keys(&s));
    }
    let s = session_with(&format!(
        "{TABLE_DATA}summarize x\nquietly regress y x z, notable noheader\n"
    ));
    assert!(r_keys(&s).is_empty());
    for opt in ["noheader", "noh", "nohe", "nohea"] {
        let s = session_with(&format!("{TABLE_DATA}regress y x z, {opt}\n"));
        assert_eq!(r_matrix(&s, "table").cols, 3, "regress, {opt}");
    }
    let s = session_with(&format!("{TABLE_DATA}probit yb x z, nohe\n"));
    assert_eq!(r_matrix(&s, "table").cols, 3);
    let s = session_with(&format!("{TABLE_DATA}mean y x, notable\n"));
    assert_eq!(r_keys(&s), ["s:is_svysum"]);
}

#[test]
fn r2_p1_4_unknown_display_abbreviations_are_r198() {
    let s = session_with(&format!(
        "{TABLE_DATA}capture regress y x z, not\nscalar r1 = _rc\n\
         capture regress y x z, nocoef\nscalar r2 = _rc\n\
         capture probit yb x z, notab\nscalar r3 = _rc\n\
         capture probit yb x z, nocoe\nscalar r4 = _rc\n\
         capture probit yb x z, noco\nscalar r5 = _rc\n"
    ));
    for key in ["r1", "r2", "r3", "r4", "r5"] {
        assert_eq!(sc(&s, key), Some(198.0), "{key}");
    }
}

// --- estpost tabstat weights ---------------------------------------------------------

const WEIGHT_DATA: &str =
    "clear all\nset obs 8\ngen double x = cond(_n==3, ., _n)\ngen double y = 10*_n\n";

#[test]
fn r2_p1_5_estpost_tabstat_validates_weights_of_in_sample_rows() {
    // (weight values, weight type, qualifier, expected rc)
    let cases = [
        ("cond(_n==3, -1, 2)", "fw", "", 402.0),
        ("cond(_n==3, -1, 2)", "aw", "", 402.0),
        ("cond(_n==3, 0.5, 2)", "fw", "", 401.0),
        ("cond(_n==5, 0.5, 2)", "fw", "", 401.0),
        ("cond(_n==7, -1, 2)", "fw", "if _n != 7", 0.0),
        ("cond(_n==7, 0.5, 2)", "fw", "in 1/6", 0.0),
        ("cond(_n==3, 0.5, 2)", "aw", "", 0.0),
        ("2", "pw", "", 101.0),
        ("2", "iw", "", 101.0),
    ];
    for (w, kind, qual, rc) in cases {
        let s = session_with(&format!(
            "{WEIGHT_DATA}gen double w = {w}\n\
             capture estpost tabstat x [{kind}=w] {qual}\nscalar rc = _rc\n"
        ));
        assert_eq!(sc(&s, "rc"), Some(rc), "{kind}={w} {qual}");
    }
    // Zero or missing weights drop the row; `e(N)` counts rows.
    for (w, qual, n, mean) in [
        ("cond(_n==3, 0, 2)", "", 7.0, 33.0 / 7.0),
        ("cond(_n==5, 0, 2)", "", 6.0, 28.0 / 6.0),
        ("cond(_n==5, ., 2)", "", 6.0, 28.0 / 6.0),
        ("cond(_n==7, -1, 2)", "if _n != 7", 6.0, 26.0 / 6.0),
        ("cond(_n==7, -1, 2)", "in 1/6", 5.0, 3.6),
    ] {
        let s = session_with(&format!(
            "{WEIGHT_DATA}gen double w = {w}\nestpost tabstat x [fw=w] {qual}\n"
        ));
        assert_eq!(e_num(&s, "N"), Some(n), "{w} {qual}");
        assert_close(cell(e_matrix(&s, "mean"), 0, 0), mean, 1e-12);
    }
    // A bad weight on a row that only misses the requested values still fails.
    let s = session_with(
        "clear all\nset obs 8\ngen double y = cond(_n==4, ., 10*_n)\n\
         gen g = cond(_n==3, ., mod(_n,2))\ngen double w = cond(_n==3 | _n==4, -1, 2)\n\
         capture estpost tabstat y [fw=w] if g < .\nscalar rc = _rc\n",
    );
    assert_eq!(sc(&s, "rc"), Some(402.0));
}

// --- eststo counter ------------------------------------------------------------------

#[test]
fn r2_p1_6_eststo_counter_never_reuses_a_slot() {
    let steps = [
        ("eststo est2", "est2", "1", "est2"),
        ("eststo", "est2 est2", "2", "est2"),
        ("eststo", "est2 est3", "3", "est3"),
        ("eststo est2", "est2 est3", "3", "est2"),
        ("eststo", "est2 est3 est4", "4", "est4"),
        ("eststo clear", "", "", ""),
        ("eststo", "est1", "1", "est1"),
        ("eststo est1", "est1", "1", "est1"),
        ("eststo", "est1 est2", "2", "est2"),
        ("eststo est5", "est1 est2 est5", "3", "est5"),
        ("eststo", "est1 est2 est5 est4", "4", "est4"),
        ("eststo", "est1 est2 est5 est4 est5", "5", "est5"),
        ("eststo", "est1 est2 est5 est4 est6", "6", "est6"),
        ("eststo clear", "", "", ""),
        ("eststo foo", "foo", "1", "foo"),
        ("eststo", "foo est2", "2", "est2"),
        ("estimates store est2", "foo est2", "2", "est2"),
        ("eststo", "foo est2 est3", "3", "est3"),
        ("eststo clear", "", "", ""),
        ("estimates store est1", "", "", "est1"),
        ("eststo", "est1", "1", "est1"),
        ("eststo", "est1 est2", "2", "est2"),
    ];
    let mut script = format!("{ESTTAB_DATA}regress y x\n");
    for (i, (cmd, ..)) in steps.iter().enumerate() {
        script.push_str(&format!(
            "{cmd}\nscalar g{i} = \"$eststo\"\nscalar c{i} = \"$eststo_counter\"\n\
             scalar a{i} = \"`e(_estimates_name)'\"\n"
        ));
    }
    let s = session_with(&script);
    for (i, (cmd, names, counter, active)) in steps.iter().enumerate() {
        let got = (
            sc_str(&s, &format!("g{i}")),
            sc_str(&s, &format!("c{i}")),
            sc_str(&s, &format!("a{i}")),
        );
        assert_eq!(
            got,
            (names.to_string(), counter.to_string(), active.to_string()),
            "step {i}: {cmd}"
        );
    }
}

// --- esttab equations ----------------------------------------------------------------

/// Post `e(b)` / `e(V) = I` with the given column names and store them as `name`.
fn post_eqs(name: &str, cols: &str) -> String {
    let k = cols.split_whitespace().count();
    let vals: Vec<String> = (1..=k).map(|v| v.to_string()).collect();
    format!(
        "matrix b = ({})\nmatrix colnames b = {cols}\nmatrix V = I({k})\n\
         matrix rownames V = {cols}\nmatrix colnames V = {cols}\nereturn post b V\neststo {name}\n",
        vals.join(", ")
    )
}

/// Two equations (`eq1`, `eq2`) stored as `e1`, then `regress y x` stored as `r1`.
fn multi_eq_data() -> String {
    format!(
        "{ESTTAB_DATA}eststo clear\n{}regress y x\neststo r1\nregress x y\neststo r2\n",
        post_eqs("e1", "eq1:x eq1:_cons eq2:x eq2:y eq2:_cons")
    )
}

fn coef_rows(s: &StataSession) -> Vec<String> {
    names(&r_matrix(s, "coefs").row_stripes)
}

#[test]
fn r2_p1_7_esttab_merges_a_single_equation_model_into_the_first_equation() {
    let dir = tempfile::tempdir().unwrap();
    let s = session_in(
        dir.path(),
        &format!(
            "{ESTTAB_DATA}eststo clear\n\
             estpost tabstat x y, by(g) statistics(mean sd) columns(statistics) nototal\n\
             eststo m3\nestpost tabstat x y, statistics(mean sd) columns(statistics)\neststo m2\n\
             esttab m3 m2 using s4.tex, replace cells(\"mean sd\")\n"
        ),
    );
    let expected = lines(&[
        "{",
        r"\def\sym#1{\ifmmode^{#1}\else\(^{#1}\)\fi}",
        r"\begin{tabular}{l*{2}{cc}}",
        r"\hline\hline",
        r"            &\multicolumn{2}{c}{(1)}  &\multicolumn{2}{c}{(2)}  \\",
        r"            &\multicolumn{2}{c}{}     &\multicolumn{2}{c}{}     \\",
        r"            &        mean&          sd&        mean&          sd\\",
        r"\hline",
        r"main        &            &            &            &            \\",
        r"x           &    1.766667&    1.155207&    2.008333&    1.248332\\",
        r"y           &    4.805833&    2.218103&    5.274167&    2.403733\\",
        r"\hline",
        r"2           &            &            &            &            \\",
        r"x           &        2.25&    1.319556&            &            \\",
        r"y           &      5.7425&    2.545237&            &            \\",
        r"\hline",
        r"\(N\)       &          40&            &          40&            \\",
        r"\hline\hline",
        r"\end{tabular}",
        "}",
    ]);
    assert_eq!(read(&dir, "s4.tex"), expected);
    let coefs = r_matrix(&s, "coefs");
    assert_eq!((coefs.rows, coefs.cols), (4, 4));
    assert_eq!(coef_rows(&s), ["main:x", "main:y", "2:x", "2:y"]);
    assert_close(cell(coefs, 0, 2), 2.0083333333333333, 1e-12);
    assert_close(cell(coefs, 2, 0), 2.25, 1e-12);
    assert_eq!(cell(coefs, 2, 2), None);
}

#[test]
fn r2_p1_7_esttab_order_applies_within_each_equation() {
    let s = session_with(&format!(
        "{ESTTAB_DATA}eststo clear\n\
         estpost tabstat x y, by(g) statistics(mean sd) columns(statistics)\neststo m1\n\
         estpost tabstat x y, statistics(mean sd) columns(statistics)\neststo m2\n\
         esttab m1, cells(\"mean sd\") order(y x)\n"
    ));
    assert_eq!(
        coef_rows(&s),
        ["1:y", "1:x", "2:y", "2:x", "Total:y", "Total:x"]
    );
    let s = session_with(&format!(
        "{ESTTAB_DATA}eststo clear\n\
         estpost tabstat x y, by(g) statistics(mean sd) columns(statistics)\neststo m1\n\
         estpost tabstat x y, statistics(mean sd) columns(statistics)\neststo m2\n\
         esttab m1 m2, cells(\"mean sd\") order(y x)\n"
    ));
    assert_eq!(
        coef_rows(&s),
        ["main:y", "main:x", "2:y", "2:x", "Total:y", "Total:x"]
    );
    let coefs = r_matrix(&s, "coefs");
    assert_close(cell(coefs, 0, 2), 5.274_166_666_666_667, 1e-12);
    assert_eq!(cell(coefs, 2, 2), None);
}

#[test]
fn r2_p1_7_esttab_multi_equation_tables_match_estout() {
    let dir = tempfile::tempdir().unwrap();
    let s = session_in(
        dir.path(),
        &format!("{}esttab e1 r1 using s5.tex, replace\n", multi_eq_data()),
    );
    let expected = lines(&[
        "{",
        r"\def\sym#1{\ifmmode^{#1}\else\(^{#1}\)\fi}",
        r"\begin{tabular}{l*{2}{c}}",
        r"\hline\hline",
        r"            &\multicolumn{1}{c}{(1)}&\multicolumn{1}{c}{(2)}\\",
        r"            &\multicolumn{1}{c}{} &\multicolumn{1}{c}{y}\\",
        r"\hline",
        r"main        &                     &                     \\",
        r"x           &           1         &       1.923\sym{***}\\",
        r"            &      (1.00)         &    (117.22)         \\",
        "[1em]",
        r"\_cons      &           2\sym{*}  &       1.412\sym{***}\\",
        r"            &      (2.00)         &     (36.54)         \\",
        r"\hline",
        r"eq2         &                     &                     \\",
        r"x           &           3\sym{**} &                     \\",
        r"            &      (3.00)         &                     \\",
        "[1em]",
        r"y           &           4\sym{***}&                     \\",
        r"            &      (4.00)         &                     \\",
        "[1em]",
        r"\_cons      &           5\sym{***}&                     \\",
        r"            &      (5.00)         &                     \\",
        r"\hline",
        r"\(N\)       &                     &          40         \\",
        r"\hline\hline",
        r"\multicolumn{3}{l}{\footnotesize \textit{t} statistics in parentheses}\\",
        r"\multicolumn{3}{l}{\footnotesize \sym{*} \(p<0.05\), \sym{**} \(p<0.01\), \sym{***} \(p<0.001\)}\\",
        r"\end{tabular}",
        "}",
    ]);
    assert_eq!(read(&dir, "s5.tex"), expected);
    assert_eq!(
        coef_rows(&s),
        ["main:x", "main:_cons", "eq2:x", "eq2:y", "eq2:_cons"]
    );
    let coefs = r_matrix(&s, "coefs");
    assert_eq!(
        names(&coefs.col_stripes),
        ["e1:b", "e1:t", "e1:p", "r1:b", "r1:t", "r1:p"]
    );
    // Without `e(df_r)` estout's p is `2*(1-normal(|z|))`; with it, `2*ttail(df_r, |t|)`.
    assert_rel(cell(coefs, 4, 2), 5.733031438470704e-07, 1e-13);
    assert_rel(cell(coefs, 3, 2), 6.334248366623996e-05, 1e-13);
    assert_rel(cell(coefs, 0, 5), 3.025417088283565e-50, 1e-11);
    assert_eq!(cell(coefs, 2, 3), None);
}

#[test]
fn r2_p1_7_esttab_order_keep_and_drop_follow_estout() {
    let base = multi_eq_data();
    let cases: [(&str, &[&str]); 9] = [
        (
            "e1 r1, order(_cons x)",
            &["main:_cons", "main:x", "eq2:_cons", "eq2:x", "eq2:y"],
        ),
        (
            "e1 r1, order(eq2:y)",
            &["eq2:y", "main:x", "main:_cons", "eq2:x", "eq2:_cons"],
        ),
        (
            "e1 r1, order(eq2:y x)",
            &["eq2:y", "main:x", "main:_cons", "eq2:x", "eq2:_cons"],
        ),
        (
            "e1 r1, order(x eq2:y)",
            &["main:x", "main:_cons", "eq2:x", "eq2:y", "eq2:_cons"],
        ),
        (
            "e1 r1, order(_cons y)",
            &["main:_cons", "main:x", "eq2:_cons", "eq2:y", "eq2:x"],
        ),
        (
            "e1 r1, order(x z)",
            &["main:x", "main:_cons", "eq2:x", "eq2:y", "eq2:_cons", "z"],
        ),
        ("r1 r2, order(z x)", &["z", "x", "y", "_cons"]),
        ("e1 r1, keep(x)", &["main:x", "eq2:x"]),
        ("e1 r1, drop(_cons)", &["main:x", "eq2:x", "eq2:y"]),
    ];
    for (args, rows) in cases {
        let s = session_with(&format!("{base}esttab {args}\n"));
        assert_eq!(coef_rows(&s), rows, "esttab {args}");
    }
    // The display table (no `using`) accepts equation-qualified patterns too.
    let s = session_with(&format!("{base}esttab e1 r1, keep(main:x eq2:y)\n"));
    assert_eq!(coef_rows(&s), ["main:x", "eq2:y"]);
    // Patterns must match: `eq1` became `main`, and `drop()` needs a match as well.
    for args in [
        "e1 r1, keep(eq1:x)",
        "r1, drop(zzz)",
        "r1 using d.tex, replace drop(x zzz)",
    ] {
        let dir = tempfile::tempdir().unwrap();
        let s = session_in(
            dir.path(),
            &format!("{base}capture esttab {args}\nscalar rc = _rc\n"),
        );
        assert_eq!(sc(&s, "rc"), Some(111.0), "esttab {args}");
    }
    let s = session_with(&format!("{base}esttab r1, drop(_cons) noconstant\n"));
    assert_eq!(coef_rows(&s), ["x"]);
    // A qualified `order()` pattern splits its equation group.
    let dir = tempfile::tempdir().unwrap();
    session_in(
        dir.path(),
        &format!("{base}esttab e1 r1 using v2.tex, replace order(eq2:y)\n"),
    );
    let tex = read(&dir, "v2.tex");
    assert!(tex.contains(&lines(&[
        r"\hline",
        r"eq2         &                     &                     \\",
        r"y           &           4\sym{***}&                     \\",
        r"            &      (4.00)         &                     \\",
        r"\hline",
        r"main        &                     &                     \\",
    ])));
}

#[test]
fn r2_p1_7_esttab_equation_matching_rules() {
    let s = session_with(&format!(
        "{ESTTAB_DATA}eststo clear\n{}{}{}{}esttab A B\nmatrix AB = r(coefs)\nesttab B A\n\
         matrix BA = r(coefs)\nesttab S T\n",
        post_eqs("A", "eqX:x eqY:x"),
        post_eqs("B", "eqY:x eqZ:x"),
        post_eqs("S", "eqS:y eqS:_cons"),
        post_eqs("T", "eqY:x")
    ));
    let rows = |m: &str| names(&s.matrix(m).unwrap().row_stripes);
    // B lacks A's first equation, so B's first equation joins it as `main`.
    assert_eq!(rows("AB"), ["main:x", "eqY:x", "eqZ:x"]);
    let ab = s.matrix("AB").unwrap();
    assert_eq!(cell(ab, 0, 3), Some(1.0));
    assert_eq!(cell(ab, 1, 3), None);
    // A has B's first equation (eqY), so equations match by name; eqX is appended.
    assert_eq!(rows("BA"), ["eqY:x", "eqZ:x", "eqX:x"]);
    // New terms go before a trailing `_cons`.
    assert_eq!(coef_rows(&s), ["main:y", "main:x", "main:_cons"]);
}

#[test]
fn r2_p1_7_esttab_names_single_named_equations_and_drops_empty_rows() {
    let dir = tempfile::tempdir().unwrap();
    let s = session_in(
        dir.path(),
        &format!(
            "{TABLE_DATA}eststo clear\nprobit yb x\neststo p1\nregress y x\neststo r1\n\
             esttab p1 using w1.tex, replace\nmatrix P = r(coefs)\nesttab p1 r1\n"
        ),
    );
    assert_eq!(
        names(&s.matrix("P").unwrap().row_stripes),
        ["yb:x", "yb:_cons"]
    );
    assert!(read(&dir, "w1.tex").contains(&lines(&[
        r"\hline",
        r"yb          &                     \\",
    ])));
    assert_eq!(coef_rows(&s), ["main:x", "main:_cons"]);
    // A regression contributes no rows to a `cells(mean sd)` table.
    let s = session_with(&format!(
        "{ESTTAB_DATA}eststo clear\nregress y x\neststo r1\n\
         estpost tabstat x y, by(g) statistics(mean sd) columns(statistics)\neststo m1\n\
         esttab m1 r1, cells(\"mean sd\")\n"
    ));
    assert_eq!(
        coef_rows(&s),
        ["main:x", "main:y", "2:x", "2:y", "Total:x", "Total:y"]
    );
}

// --- log query -----------------------------------------------------------------------

#[test]
fn r2_p1_8_log_types_follow_the_extension_and_query_all_numbers_logs() {
    let dir = tempfile::tempdir().unwrap();
    let s = session_in(
        dir.path(),
        "log using one.log, name(one)\nscalar t1 = \"`r(type)'\"\n\
         log using two.smcl, name(two)\nscalar t2 = \"`r(type)'\"\n\
         log using three, name(three) text\nscalar t3 = \"`r(type)'\"\n\
         scalar f3 = substr(\"`r(filename)'\", -9, .)\n\
         log using four, name(four)\nscalar t4 = \"`r(type)'\"\n\
         scalar f4 = substr(\"`r(filename)'\", -9, .)\n\
         log using five.log, name(five) smcl\nscalar t5 = \"`r(type)'\"\n\
         log using six.smcl, name(six) text\nscalar t6 = \"`r(type)'\"\n\
         log using seven.LOG, name(seven)\nscalar t7 = \"`r(type)'\"\n\
         log using eight.txt, name(eight)\nscalar t8 = \"`r(type)'\"\n\
         log off two\nlog using u.txt\n\
         capture log query nosuch\nscalar rc_nosuch = _rc\nscalar k_nosuch = \"`r(name)'\"\n\
         log query _all\n",
    );
    for (key, ty) in [
        ("t1", "text"),
        ("t2", "smcl"),
        ("t3", "text"),
        ("t4", "smcl"),
        ("t5", "smcl"),
        ("t6", "text"),
        ("t7", "text"),
        ("t8", "smcl"),
    ] {
        assert_eq!(sc_str(&s, key), ty, "{key}");
    }
    assert_eq!(sc_str(&s, "f3"), "three.log");
    assert_eq!(sc_str(&s, "f4"), "four.smcl");
    assert_eq!(sc(&s, "rc_nosuch"), Some(111.0));
    assert_eq!(sc_str(&s, "k_nosuch"), "");
    let r = s.r_returns();
    assert_eq!(r_num(&s, "numlogs"), Some(9.0));
    let m = |k: &str| r.get_macro(k).unwrap_or_default().to_string();
    // Numbered from the most recently opened log.
    assert_eq!(m("name1"), "<unnamed>");
    assert_eq!(m("type1"), "smcl");
    assert!(m("filename1").ends_with("u.txt"));
    assert_eq!(m("name2"), "eight");
    assert_eq!(m("name8"), "two");
    assert_eq!(m("status8"), "off");
    assert_eq!(m("status9"), "on");
    assert_eq!(m("name9"), "one");
    assert_eq!(m("type9"), "text");
    assert!(m("filename9").ends_with("one.log"));
    assert_eq!(r.get_macro("name"), None);
    // Nothing open: `r()` stays empty.
    let s = session_in(
        dir.path(),
        "clear\nset obs 1\ngen x = 1\nsummarize x\nlog query _all\n",
    );
    assert!(r_keys(&s).is_empty());
}

#[test]
fn r3_p1_esttab_using_csv_never_reports_success_when_export_fails() {
    let dir = tempfile::tempdir().unwrap();
    // Scenario 1: `esttab using results.csv` with no active estimates must return r(301)
    // rather than reporting rc=0 without writing the file.
    let s = session_in(
        dir.path(),
        "clear\nset obs 5\ngen x = _n\n\
         capture esttab using results.csv, replace\n\
         scalar rc_missing = _rc\n",
    );
    assert_eq!(sc(&s, "rc_missing"), Some(301.0));
    assert!(!dir.path().join("results.csv").exists());
    assert!(s.r_returns().get_matrix("coefs").is_none());

    // Scenario 2: pre-existing regression CSV must not be silently reported as replaced
    // when a subsequent CSV export fails (e.g. after `ereturn clear`).
    let s = session_in(
        dir.path(),
        "clear\nset obs 10\ngen x = _n\ngen y = 2*x + mod(_n, 3)\n\
         regress y x\n\
         esttab using existing.csv, replace\n\
         ereturn clear\n\
         capture esttab using existing.csv, replace\n\
         scalar rc_stale = _rc\n",
    );
    assert_eq!(sc(&s, "rc_stale"), Some(301.0));
    assert!(dir.path().join("existing.csv").exists());

    // Scenario 3: `rc=111` (equation-qualified pattern unsupported by CSV renderer) with
    // `using` must also fail instead of returning rc=0 without creating the file.
    let s = session_in(
        dir.path(),
        "clear\nset obs 10\ngen x = _n\ngen y = 2*x + mod(_n, 3)\n\
         regress y x\n\
         capture esttab using eq_only.csv, replace keep(main:x)\n\
         scalar rc_eq = _rc\n",
    );
    assert_eq!(sc(&s, "rc_eq"), Some(111.0));
    assert!(!dir.path().join("eq_only.csv").exists());

    // Scenario 4: `estpost tabstat` CSV export is now supported (byte-for-byte
    // parity with Stata 19.5 verified in `crater_m2_estpost_and_esttab_options`) and writes
    // the file when `using` succeeds.
    let s = session_in(
        dir.path(),
        "clear\nset obs 5\ngen x = _n\n\
         estpost tabstat x, statistics(mean sd) columns(statistics)\n\
         esttab using estpost_ok.csv, replace cells(\"mean sd\")\n\
         esttab, cells(\"mean sd\")\n",
    );
    assert!(dir.path().join("estpost_ok.csv").exists());
    let csv = read(&dir, "estpost_ok.csv");
    assert!(csv.contains("=\"x\",=\"3\""), "unexpected csv: {csv}");
    assert!(s.r_returns().get_matrix("coefs").is_some());
}

#[test]
fn aie132_v_modelbased_regress_and_areg() {
    let s = session_with(
        "clear\n\
         set obs 40\n\
         gen double x1 = mod(_n * 7, 13) / 4 - 1.5\n\
         gen double x2 = mod(_n * 11, 17) / 5 - 1.2\n\
         gen int g = mod(_n, 5) + 1\n\
         replace g = 99 in 40\n\
         gen int cl = mod(_n, 8) + 1\n\
         gen double y = 1 + 2*x1 - 0.5*x2 + 0.3*g + mod(_n, 3) * 0.25\n\
         gen double w = 1 + mod(_n, 4) * 0.5\n\
         \n\
         regress y x1 x2\n\
         capture confirm matrix e(V_modelbased)\n\
         scalar has_reg_ols = (_rc == 0)\n\
         \n\
         regress y x1 x2, robust\n\
         mata: X = st_data(., (\"x1\", \"x2\")), J(40, 1, 1); Vmb = st_matrix(\"e(V_modelbased)\"); st_numscalar(\"d_reg_rob\", max(abs(Vmb - invsym(cross(X, X)))))\n\
         \n\
         regress y x1 x2 [pw=w]\n\
         mata: X = st_data(., (\"x1\", \"x2\")), J(40, 1, 1); w = st_data(., \"w\"); Vmb = st_matrix(\"e(V_modelbased)\"); st_numscalar(\"d_reg_pw\", max(abs(Vmb - invsym(cross(X, w, X)))))\n\
         \n\
         areg y x1 x2, absorb(g)\n\
         capture confirm matrix e(V_modelbased)\n\
         scalar has_areg_ols = (_rc == 0)\n\
         predict double r_areg, resid\n\
         scalar singleton_resid = r_areg[40]\n\
         matrix V0 = e(V)\n\
         scalar s2 = e(rss) / e(df_r)\n\
         \n\
         areg y x1 x2, absorb(g) robust\n\
         mata: Vmb = st_matrix(\"e(V_modelbased)\"); V0 = st_matrix(\"V0\"); s2 = st_numscalar(\"s2\"); st_numscalar(\"d_areg_rob\", max(abs(Vmb - V0/s2)))\n\
         \n\
         areg y x1 x2 [aw=w], absorb(g)\n\
         matrix V0w = e(V)\n\
         scalar s2w = e(rss) / e(df_r)\n\
         areg y x1 x2 [pw=w], absorb(g) vce(cluster cl)\n\
         mata: Vmb = st_matrix(\"e(V_modelbased)\"); V0 = st_matrix(\"V0w\"); s2 = st_numscalar(\"s2w\"); st_numscalar(\"d_areg_pw_cl\", max(abs(Vmb - V0/s2)))\n\
         areg y x1 x2 [pw=w], absorb(g) vce(cluster g)\n\
         mata: w = st_data(., \"w\"); sc = rows(w)/sum(w); Vmb = st_matrix(\"e(V_modelbased)\"); V0 = st_matrix(\"V0w\"); s2 = st_numscalar(\"s2w\"); st_numscalar(\"d_areg_pw_g\", max(abs(Vmb - (V0/s2)*sc)))\n",
    );
    assert_eq!(sc(&s, "has_reg_ols"), Some(0.0));
    assert_eq!(sc(&s, "has_areg_ols"), Some(0.0));
    assert_eq!(sc(&s, "singleton_resid"), Some(0.0));
    assert!(sc(&s, "d_reg_rob").unwrap() < 1e-12);
    assert!(sc(&s, "d_reg_pw").unwrap() < 1e-12);
    assert!(sc(&s, "d_areg_rob").unwrap() < 1e-12);
    assert!(sc(&s, "d_areg_pw_cl").unwrap() < 1e-12);
    assert!(sc(&s, "d_areg_pw_g").unwrap() < 1e-12);
}

#[test]
fn aie132_import_delimited_stringcols_and_numericcols() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("t.csv"),
        "a,b,c,d\n01,002,3,hello\n04,005,6,world\n",
    )
    .unwrap();
    let s = session_in(
        dir.path(),
        "import delimited using \"t.csv\", clear stringcols(1 2)\n\
         scalar ta = (\"`:type a'\" == \"str2\")\n\
         scalar tb = (\"`:type b'\" == \"str3\")\n\
         scalar tc = (\"`:type c'\" == \"byte\")\n\
         scalar a1_ok = (a[1] == \"01\")\n\
         import delimited using \"t.csv\", clear stringcols(1/3)\n\
         scalar tc_range = (\"`:type c'\" == \"str1\")\n\
         import delimited using \"t.csv\", clear stringcols(_all)\n\
         scalar n_all = _N\n\
         scalar tc_all = (\"`:type c'\" == \"str1\")\n\
         import delimited using \"t.csv\", clear numericcols(4)\n\
         scalar td_num = (\"`:type d'\" == \"double\")\n\
         scalar d1_miss = missing(d[1])\n\
         capture import delimited using \"t.csv\", clear stringcols(1 2) numericcols(2)\n\
         scalar rc_overlap = _rc\n\
         scalar tb_overlap_num = (substr(\"`:type b'\", 1, 3) != \"str\")\n",
    );
    assert_eq!(sc(&s, "ta"), Some(1.0));
    assert_eq!(sc(&s, "tb"), Some(1.0));
    assert_eq!(sc(&s, "tc"), Some(1.0));
    assert_eq!(sc(&s, "a1_ok"), Some(1.0));
    assert_eq!(sc(&s, "tc_range"), Some(1.0));
    assert_eq!(sc(&s, "n_all"), Some(2.0));
    assert_eq!(sc(&s, "tc_all"), Some(1.0));
    assert_eq!(sc(&s, "td_num"), Some(1.0));
    assert_eq!(sc(&s, "d1_miss"), Some(1.0));
    // Black-box Stata 19.5: overlapping `stringcols()` and `numericcols()` succeeds (`_rc = 0`)
    // with `numericcols()` taking precedence.
    assert_eq!(sc(&s, "rc_overlap"), Some(0.0));
    assert_eq!(sc(&s, "tb_overlap_num"), Some(1.0));
}

#[test]
fn aie132_esttab_matrix_mgroups_padding_and_title_inheritance() {
    let dir = tempfile::tempdir().unwrap();
    let s = session_in(
        dir.path(),
        "clear\n\
         set obs 20\n\
         gen double x = _n / 5\n\
         gen double y = 1 + 2*x + mod(_n, 3)\n\
         eststo clear\n\
         qui reg y x\n\
         estimates store m1, title(\"Inherited\")\n\
         estadd scalar extra = 42\n\
         eststo m2\n\
         esttab m1 m2 using \"titles.tex\", replace fragment label mlabels(, titles) varlabels(x \"Slope\", blist(x \"[1ex]\")) modelwidth(8) nostar mgroups(\"HDR\")\n\
         \n\
         matrix M = (26.39, 79.44 \\ 82.28, 71.44 \\ 1.234, 5.678)\n\
         esttab matrix(M, fmt(\"1 1 2\")) using \"mat.tex\", replace fragment nomtitles mgroups(\"\\multicolumn{2}{c}{All}\", span end(\"\") replace)\n\
         \n\
         clear\n\
         set obs 2\n\
         gen double v1 = _n\n\
         gen str20 rn = cond(_n == 1, \"eq1:row one.a\", \"eq2:row two\")\n\
         mkmat v1, matrix(R) rownames(rn) roweq(rn)\n\
         matrix P = (1, 2 \\ 0.1, 0.2)\n\
         coefplot matrix(P[1,]), se(2) nodraw\n",
    );
    let titles = std::fs::read_to_string(dir.path().join("titles.tex")).unwrap();
    // Both m1 (after estadd) and m2 (stored without title) inherit "Inherited".
    assert_eq!(titles.matches("Inherited").count(), 2, "{titles}");
    // Non-span mgroups pads cells to `modelwidth` (8 spaces) when `nostar`.
    assert!(titles.contains("     HDR&        \\\\"), "{titles}");
    // With `varlabels(...)`, `_cons` stays `_cons` (not "Constant"), and `blist` prefixes `x`.
    assert!(titles.contains("[1ex]Slope"), "{titles}");
    assert!(titles.contains("\\_cons"), "{titles}");

    let mat_tex = std::fs::read_to_string(dir.path().join("mat.tex")).unwrap();
    // Per-row format clamping: row 1 & 2 get 1 decimal, row 3 gets 2 decimals.
    assert!(
        mat_tex.contains("26.4") && mat_tex.contains("79.4"),
        "{mat_tex}"
    );
    assert!(
        mat_tex.contains("82.3") && mat_tex.contains("71.4"),
        "{mat_tex}"
    );
    assert!(
        mat_tex.contains("1.23") && mat_tex.contains("5.68"),
        "{mat_tex}"
    );
    // `mgroups(..., span end("") replace)` omits both trailing `&` and `\\`.
    let first_line = mat_tex.lines().next().unwrap();
    assert!(
        first_line.contains("\\multicolumn{2}{c}{All}"),
        "{first_line}"
    );
    assert!(!first_line.ends_with("\\\\"), "{first_line}");

    let rmat = s.matrix("R").unwrap();
    assert_eq!(rmat.row_stripes[0], ("eq1".into(), "row_one_a".into()));
    assert_eq!(rmat.row_stripes[1], ("eq2".into(), "row_two".into()));
}

#[test]
fn aie132_language_egen_postest_and_mata_helpers() {
    let dir = tempfile::tempdir().unwrap();
    let s = session_in(
        dir.path(),
        "clear\n\
         set obs 10\n\
         gen double x = _n\n\
         gen double z = mod(_n, 3)\n\
         gen double y = 1 + 2*x - 0.5*z + mod(_n, 4)\n\
         gen int g = cond(_n <= 5, 1, 2)\n\
         gen double w = 1 + mod(_n, 2)\n\
         scalar idx_ok = indexnot(\"aaab\", \"a\")\n\
         scalar ver_ok = (c(version) >= 18)\n\
         egen int ac = anycount(z), values(0 2)\n\
         egen int am = anymatch(z), values(1)\n\
         egen int av = anyvalue(z), values(2)\n\
         label language en, new\n\
         label var x \"English X\"\n\
         label language default\n\
         mean y [pw=w], over(g) vce(cluster g)\n\
         scalar mean_n = e(N)\n\
         regress y x z\n\
         test (x + z) = (2 * z)\n\
         scalar test_f = r(F)\n\
         ereturn display\n\
         scalar pt_rows = rowsof(r(table))\n\
         file open f1 using \"a.txt\", write replace\n\
         file write f1 \"hi\" _n\n\
         file close _all\n\
         mata:\n\
         pr = polyroots((6, -5, 1))\n\
         rs = runningsum((1, 2, 3, 4))\n\
         rg = range(1, 5, 2)\n\
         rgn = rangen(0, 1, 5)\n\
         st_numscalar(\"pr_sum\", sum(Re(pr)))\n\
         st_numscalar(\"rs4\", rs[4])\n\
         st_numscalar(\"rg_n\", rows(rg))\n\
         st_numscalar(\"rgn5\", rgn[5])\n\
         end\n",
    );
    assert_eq!(sc(&s, "idx_ok"), Some(4.0));
    assert_eq!(sc(&s, "ver_ok"), Some(1.0));
    assert_eq!(sc(&s, "mean_n"), Some(10.0));
    assert!(sc(&s, "test_f").unwrap().is_finite());
    assert!(sc(&s, "pt_rows").unwrap() >= 6.0);
    assert_close(sc(&s, "pr_sum"), 5.0, 1e-10);
    assert_eq!(sc(&s, "rs4"), Some(10.0));
    assert_eq!(sc(&s, "rg_n"), Some(3.0));
    assert_close(sc(&s, "rgn5"), 1.0, 1e-12);
}

#[test]
fn aie133_binary_predict_offsets_and_missing_outcome_score() {
    let s = session_with(
        "clear\n\
         set obs 10\n\
         gen y = mod(_n, 2)\n\
         replace y = . in 9\n\
         gen double x = (_n - 5) / 3\n\
         gen double off = 0.25 * (_n - 4)\n\
         replace off = . in 10\n\
         logit y x, offset(off)\n\
         predict double xb1, xb\n\
         predict double xb1_no, xb nooff\n\
         predict double pr1, pr\n\
         predict double pr1_no, pr nooffset\n\
         predict double sc1, score\n\
         capture predict double sc1_bad, score nooffset\n\
         scalar rc_sc_no = _rc\n\
         scalar d_xb1 = xb1[1] - (xb1_no[1] + off[1])\n\
         scalar xb10_miss = missing(xb1[10])\n\
         scalar pr10_miss = missing(pr1[10])\n\
         scalar sc10_miss = missing(sc1[10])\n\
         scalar sc9_val = sc1[9] - (1 - pr1[9])\n\
         probit y x, offset(off)\n\
         predict double pxb, xb\n\
         predict double pxb_no, xb nooff\n\
         predict double psc, score\n\
         scalar d_pxb1 = pxb[1] - (pxb_no[1] + off[1])\n\
         scalar psc9_pos = psc[9] > 0 & !missing(psc[9])\n\
         scalar psc10_miss = missing(psc[10])\n\
         clear\n\
         set obs 6\n\
         gen y = cond(_n <= 2, 0, cond(_n <= 5, 1, .))\n\
         logit y\n\
         predict double sc0, score\n\
         scalar sc0_6 = sc0[6]\n",
    );
    assert_eq!(sc(&s, "rc_sc_no"), Some(198.0));
    assert_close(sc(&s, "d_xb1"), 0.0, 1e-12);
    assert_eq!(sc(&s, "xb10_miss"), Some(1.0));
    assert_eq!(sc(&s, "pr10_miss"), Some(1.0));
    assert_eq!(sc(&s, "sc10_miss"), Some(1.0));
    assert_close(sc(&s, "sc9_val"), 0.0, 1e-12);
    assert_close(sc(&s, "d_pxb1"), 0.0, 1e-12);
    assert_eq!(sc(&s, "psc9_pos"), Some(1.0));
    assert_eq!(sc(&s, "psc10_miss"), Some(1.0));
    assert_close(sc(&s, "sc0_6"), 0.4, 1e-12);
}

#[test]
fn aie133_doc_fuzz_abbrevs_returns_rename_unicode_and_outreg2_append() {
    let dir = tempfile::tempdir().unwrap();
    let s = session_in(
        dir.path(),
        "clear\n\
         set obs 40\n\
         gen int t = _n\n\
         gen byte d = mod(_n, 3) != 0\n\
         gen double x = sin(_n * 0.3) * 2.0 + 0.1 * _n + 0.2 * mod(_n * 5, 7)\n\
         gen double z = cos(_n * 0.25) * 1.5 - 0.05 * _n + 0.15 * mod(_n * 7, 11)\n\
         gen double y = 1.0 + 1.4 * x - 0.6 * z + 0.25 * mod(_n * 3, 9)\n\
         gen int fw = 1 + mod(_n, 3)\n\
         stset t [fw=fw], f(d)\n\
         stcox x, bre\n\
         scalar stcox_eform = r(table)[9, 1]\n\
         stcox x, bre nohr\n\
         scalar stcox_nohr = r(table)[9, 1]\n\
         tsset t\n\
         replace y = y * 1e-8\n\
         gen double xs = x * 1e-8\n\
         newey y xs z, lag(2)\n\
         scalar newey_rk = e(rank)\n\
         scalar newey_rt = rowsof(r(table))\n\
         capture kdensity x, __bogus_opt nogr\n\
         scalar kd_bogus_rc = _rc\n\
         kdensity x [iw=fw], n(10) nogr g(kx kd)\n\
         scalar kd_has = !missing(kd[1])\n\
         lowess y x, bw(0.6) a nog gen(ly)\n\
         scalar lo_has = !missing(ly[1])\n\
         clear\n\
         set obs 2\n\
         gen café_1 = 1\n\
         gen café_2 = 2\n\
         rename café_* thé_*\n\
         rename thé_*, upper\n\
         capture confirm variable THé_1 THé_2\n\
         scalar ren_ok = (_rc == 0)\n\
         clear\n\
         set obs 40\n\
         gen x = mod(_n*7, 13) / 3\n\
         gen y = 1 + 0.5*x + mod(_n*11, 9)/4\n\
         regress y x\n\
         scalar reg_beta_cols = colsof(e(beta))\n\
         scalar reg_beta_val = e(beta)[1, 1]\n\
         summarize y\n\
         local sdy = r(sd)\n\
         summarize x\n\
         scalar reg_beta_diff = abs(reg_beta_val - _b[x] * r(sd) / `sdy')\n\
         gen byte grp = mod(_n, 3)\n\
         gen double c0 = 5\n\
         regress y x c0 i.grp, b\n\
         scalar reg_beta_c0_miss = missing(e(beta)[1, 2])\n\
         scalar reg_beta_base_zero = e(beta)[1, 3]\n\
         regress y x, vce(cluster grp)\n\
         capture confirm matrix e(beta)\n\
         scalar reg_beta_clust_rc = _rc\n\
         capture regress y x, vce(cluster grp) beta\n\
         scalar reg_beta_clust_opt_rc = _rc\n\
         regress y x\n\
         outreg2 using \"t1.xls\", replace addtext(\"P\",\"y\",`\"A, B\"',\"\")\n\
         outreg2 using \"t1.xls\", append addtext(\"P\",\"z\",`\"A, B\"',\"w\")\n\
         outreg2 using \"t2.xls\", replace addtext(\"FE\", \"Yes\", \"Other, A\", \"No\")\n\
         outreg2 using \"t2.xls\", append addtext(\"FE\", \"No\", \"Other, A\", \"Yes\")\n",
    );
    assert_eq!(sc(&s, "stcox_eform"), Some(1.0));
    assert_eq!(sc(&s, "stcox_nohr"), Some(0.0));
    assert_eq!(sc(&s, "newey_rk"), Some(2.0));
    assert_eq!(sc(&s, "newey_rt"), Some(9.0));
    assert_eq!(sc(&s, "kd_bogus_rc"), Some(198.0));
    assert_eq!(sc(&s, "kd_has"), Some(1.0));
    assert_eq!(sc(&s, "lo_has"), Some(1.0));
    assert_eq!(sc(&s, "ren_ok"), Some(1.0));
    assert_eq!(sc(&s, "reg_beta_cols"), Some(1.0));
    assert_close(sc(&s, "reg_beta_diff"), 0.0, 1e-12);
    assert_eq!(sc(&s, "reg_beta_c0_miss"), Some(1.0));
    assert_eq!(sc(&s, "reg_beta_base_zero"), Some(0.0));
    assert_eq!(sc(&s, "reg_beta_clust_rc"), Some(111.0));
    assert_eq!(sc(&s, "reg_beta_clust_opt_rc"), Some(184.0));

    let t1 = std::fs::read_to_string(dir.path().join("t1.txt")).unwrap();
    assert_eq!(
        t1.lines().filter(|l| l.starts_with("A, B\t")).count(),
        1,
        "A, B must merge across append without duplicating:\n{t1}"
    );
    assert!(t1.contains("A, B\t\tw\n"), "{t1}");
    let t2 = std::fs::read_to_string(dir.path().join("t2.txt")).unwrap();
    assert!(
        t2.contains("Yes\t\t\nNo\t\t\n"),
        "both lone addtext items must survive append in Stata order:\n{t2}"
    );
}

#[test]
fn phase1_milestone_review_p0_p1_regressions() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("lead_blank.csv"), "\na,b\n1,2\n3,4\n5,6\n").unwrap();

    let s = session_in(
        dir.path(),
        "clear\n\
         * 1. frmttable RTF with empty ctitles + ragged merge + wide ctitles + matching addrows\n\
         matrix A = (1, 2 \\ 3, 4)\n\
         matrix B = (5 \\ 6)\n\
         frmttable using \"f_no_ct.doc\", statmat(A) replace\n\
         frmttable, statmat(B) store(t_rag)\n\
         frmttable, statmat(A) append(t_rag) store(t_rag)\n\
         frmttable, statmat(B) merge(t_rag)\n\
         frmttable, statmat(A) ctitles(\"\",\"a\",\"b\",\"c\",\"d\") addrows(\"Note\",\"x\",\"y\") store(t_wide)\n\
         frmttable, statmat(A) addrows(\"Note\",\"p\",\"q\") merge(t_wide)\n\
         * 2. cem treatment colliding with cem_matched + k2k + unbounded cutpoint guard\n\
         clear\n\
         set obs 40\n\
         gen double x = mod(_n * 7, 13)\n\
         gen byte tr = mod(_n, 2)\n\
         cem x, treatment(tr)\n\
         cem x, treatment(cem_matched) k2k\n\
         capture cem x (#4000000000000000000), treatment(tr)\n\
         scalar cem_huge_k_rc = _rc\n\
         gen double xx = 1 + _n * 1e-7\n\
         replace xx = 1e9 in 40\n\
         capture cem xx (fd), treatment(tr)\n\
         scalar cem_fd_rc = _rc\n\
         * 3. Mata rbeta dimension overflow returns r(3900) instead of panicking\n\
         capture mata: _m = rbeta(4294967296, 4294967296, 1, 1)\n\
         scalar mata_rbeta_rc = _rc\n\
         * 4. import delimited huge column selection + leading blank line with varnames(1) rowrange(:4)\n\
         capture import delimited using \"lead_blank.csv\", stringcols(1/10000000000000000) clear\n\
         scalar imp_huge_col_rc = _rc\n\
         import delimited using \"lead_blank.csv\", varnames(1) rowrange(:4) clear\n\
         scalar imp_n = _N\n\
         scalar imp_a1 = a[1]\n\
         * 5. logit residuals with differing offsets are invariant to row order\n\
         clear\n\
         set obs 10\n\
         gen int id = _n\n\
         gen byte x = mod(_n, 2)\n\
         gen double off = cond(_n <= 5, 0.2, -0.5)\n\
         gen byte y = mod(_n, 3) > 0\n\
         logit y x, offset(off)\n\
         predict double r1, residuals\n\
         sort off x id\n\
         predict double r2, residuals\n\
         gen double rdiff = abs(r1 - r2)\n\
         summarize rdiff\n\
         scalar logit_res_maxdiff = r(max)\n\
         * 6. Repeated 3-column outreg2 append preserves stats after promoted lone addtext\n\
         clear\n\
         set obs 30\n\
         gen double x = mod(_n * 5, 11) / 3\n\
         gen double y = 1 + 0.5 * x + mod(_n * 7, 9) / 4\n\
         regress y x\n\
         outreg2 using \"rep3.xls\", replace addtext(\"P\",\"1\",\"Lone\",\"\")\n\
         outreg2 using \"rep3.xls\", append addtext(\"P\",\"2\",\"Lone\",\"\",\"Tail\",\"v2\")\n\
         outreg2 using \"rep3.xls\", append addtext(\"P\",\"3\",\"Tail\",\"v3\")\n\
         * 7. stcox weighted/offset predict + weight revalidation after stset\n\
         clear\n\
         set obs 8\n\
         gen int t = cond(_n <= 3, 2, cond(_n <= 6, 5, 8))\n\
         gen byte d = inlist(_n, 1, 2, 4, 5, 7)\n\
         gen double x = mod(_n, 3) * 0.5\n\
         gen double off = 0.2 * mod(_n, 2)\n\
         gen double fw = 1 + mod(_n, 3)\n\
         stset t [fw=fw], fail(d)\n\
         stcox x, breslow offset(off)\n\
         predict double ch_w, basechazard\n\
         predict double xb_w, xb\n\
         predict double xb_no, xb nooffset\n\
         scalar cox_off_diff = abs((xb_w[1] - xb_no[1]) - off[1])\n\
         scalar cox_ch_w1 = ch_w[1]\n\
         expand fw\n\
         stset t, fail(d)\n\
         stcox x, breslow offset(off)\n\
         predict double ch_exp, basechazard\n\
         scalar cox_ch_diff = abs(cox_ch_w1 - ch_exp[1])\n\
         clear\n\
         set obs 8\n\
         gen int t = _n\n\
         gen byte d = mod(_n, 2)\n\
         gen double x = _n * 0.2\n\
         gen double fw = 2\n\
         stset t [fw=fw], fail(d)\n\
         replace fw = 1.5 in 1\n\
         capture stcox x, breslow\n\
         scalar cox_frac_fw_rc = _rc\n\
         replace fw = -1 in 1\n\
         capture stcox x, breslow\n\
         scalar cox_neg_fw_rc = _rc\n\
         * 8. regress e(beta) does not overflow/underflow at 1e100 / 1e-100\n\
         clear\n\
         set obs 20\n\
         gen double u = _n - 10.5\n\
         gen double x_hi = u * 1e100\n\
         gen double y_lo = u * 1e-100\n\
         regress y_lo x_hi\n\
         scalar beta_hi_lo = e(beta)[1, 1]\n\
         regress x_hi y_lo\n\
         scalar beta_lo_hi = e(beta)[1, 1]\n",
    );

    assert!(dir.path().join("f_no_ct.doc").exists());
    assert_eq!(sc(&s, "cem_huge_k_rc"), Some(198.0));
    assert_eq!(sc(&s, "cem_fd_rc"), Some(198.0));
    assert_eq!(sc(&s, "mata_rbeta_rc"), Some(3900.0));
    assert_eq!(sc(&s, "imp_huge_col_rc"), Some(123.0));
    assert_eq!(sc(&s, "imp_n"), Some(2.0));
    assert_eq!(sc(&s, "imp_a1"), Some(1.0));
    assert_close(sc(&s, "logit_res_maxdiff"), 0.0, 1e-12);
    assert_close(sc(&s, "cox_off_diff"), 0.0, 1e-12);
    assert_close(sc(&s, "cox_ch_diff"), 0.0, 1e-12);
    assert_eq!(sc(&s, "cox_frac_fw_rc"), Some(401.0));
    assert_eq!(sc(&s, "cox_neg_fw_rc"), Some(402.0));
    assert_close(sc(&s, "beta_hi_lo"), 1.0, 1e-12);
    assert_close(sc(&s, "beta_lo_hi"), 1.0, 1e-12);

    let rep3 = std::fs::read_to_string(dir.path().join("rep3.txt")).unwrap();
    assert!(
        rep3.contains("Tail\t\tv2\tv3\n"),
        "repeated outreg2 append must preserve Tail values after empty promoted Lone row:\n{rep3}"
    );
}

#[test]
fn phase1_round2_review_regressions() {
    let dir = tempfile::tempdir().unwrap();
    // 1. Truncated/malformed outreg2 `.txt` tables fail gracefully with r(198), and a
    //    single-variable `sum(log)` table followed by repeated regression appends never panics.
    std::fs::write(dir.path().join("trunc1.txt"), "VARIABLES\t(1)\n").unwrap();
    std::fs::write(
        dir.path().join("trunc2.txt"),
        "\t(1)\nVARIABLES\ty\n\t\nx\t1.000\n",
    )
    .unwrap();
    let s = session_in(
        dir.path(),
        "clear\n\
         set obs 10\n\
         gen double x = _n\n\
         gen double y = 2 * x + 1\n\
         regress y x\n\
         capture outreg2 using \"trunc1.txt\", append\n\
         scalar rc_trunc1 = _rc\n\
         capture outreg2 using \"trunc2.txt\", append\n\
         scalar rc_trunc2 = _rc\n\
         outreg2 using \"sum1.txt\", sum(log) keep(x) replace\n\
         regress y x, nocons\n\
         outreg2 using \"sum1.txt\", append\n\
         regress y x\n\
         outreg2 using \"sum1.txt\", append\n\
         * 2. cem excludes out-of-sample treatment values from group_set.\n\
         clear\n\
         set obs 5\n\
         gen double x = 1\n\
         gen byte tr = cond(_n <= 2, 0, cond(_n <= 4, 1, 2))\n\
         cem x if _n <= 4, treatment(tr)\n\
         scalar cem_g = r(n_groups)\n\
         scalar cem_m = r(n_matched)\n\
         * 3. Failed cem (e.g. breaks(fd) overflow) preserves prior cem_* variables.\n\
         clear\n\
         set obs 40\n\
         gen double xx = 1 + _n * 1e-7\n\
         replace xx = 1e9 in 40\n\
         gen byte tr = mod(_n, 2)\n\
         cem xx (#2), treatment(tr)\n\
         gen double prev_s = cem_strata\n\
         gen double prev_m = cem_matched\n\
         gen double prev_w = cem_weights\n\
         capture cem xx (#2), treatment(tr) breaks(fd)\n\
         scalar cem_fail_rc = _rc\n\
         count if cem_strata != prev_s | cem_matched != prev_m | cem_weights != prev_w\n\
         scalar cem_diff_n = r(N)\n\
         * 4. cem when ONLY cem_* variables remain in the dataset preserves _N.\n\
         keep cem_strata cem_matched\n\
         cem cem_strata, treatment(cem_matched)\n\
         scalar cem_only_n = _N\n\
         scalar cem_only_s = r(n_strata)\n\
         keep cem_strata\n\
         cem cem_strata\n\
         scalar cem_coarsen_only_n = _N\n",
    );
    assert_eq!(sc(&s, "rc_trunc1"), Some(198.0));
    assert_eq!(sc(&s, "rc_trunc2"), Some(198.0));
    assert_eq!(sc(&s, "cem_g"), Some(2.0));
    assert_eq!(sc(&s, "cem_m"), Some(4.0));
    assert_eq!(sc(&s, "cem_fail_rc"), Some(198.0));
    assert_eq!(sc(&s, "cem_diff_n"), Some(0.0));
    assert_eq!(sc(&s, "cem_only_n"), Some(40.0));
    assert_eq!(sc(&s, "cem_only_s"), Some(1.0));
    assert_eq!(sc(&s, "cem_coarsen_only_n"), Some(40.0));
}
