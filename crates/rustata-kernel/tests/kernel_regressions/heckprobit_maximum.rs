//! `heckprobit` of a small sample, where the first steps of Stata 19.5 overshoot to a correlation of
//! 1 and nothing is left of the information about it. The maximum has a correlation of -1.

use rustata_kernel::session::StataSession;

fn run(checks: &str) {
    let mut session = StataSession::new(std::env::temp_dir());
    let script = format!("{DATA}{checks}");
    session
        .run_script(&script)
        .unwrap_or_else(|err| panic!("{err}"));
}

#[test]
fn the_maximum_is_found_when_the_correlation_overshoots() {
    run(r#"
quietly heckprobit d x, select(s = x z)
assert reldif(e(ll), -60.25857) < 1e-6 & e(rho) < -.99999
assert reldif(_b[x], .8125) < 1e-3
"#);
}

/// With strict tolerances no point counts as the maximum. The fit at the wrong end, which is lower
/// than the two probits without a correlation, must not be reported as one. Stata: r(430), -60.2585671.
#[test]
fn a_fit_at_the_wrong_end_is_not_reported_as_converged() {
    run(r#"
foreach strict in "nrtol(1e-10)" "tol(1e-10) ltol(1e-10) nrtol(1e-10)" {
    capture heckprobit d x, select(s = x z) `strict'
    assert _rc == 430 & e(converged) == 0
    assert reldif(e(ll), -60.2585671) < 1e-6 & e(ll) > e(ll_c)
    assert e(rho) < -.99999 & reldif(_b[x], .8126) < 1e-3
}
"#);
}

const DATA: &str = r#"
clear
set seed 3021
quietly set obs 100
generate double x = rnormal()
generate double z = rnormal()
generate double e = rnormal()
generate double u = rnormal()
generate double v = -.85 * e + sqrt(1 - .85^2) * rnormal()
generate byte s = .5 + .25 * z + .6 * x + v > 0
generate byte d = -1.2 + .9 * x + e > 0 if s
"#;
