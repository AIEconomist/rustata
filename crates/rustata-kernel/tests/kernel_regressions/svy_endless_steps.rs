//! `svy:` fits with a level that predicts the outcome, or almost.

use rustata_kernel::StataSession;
use rustata_kernel::session::StataScalar;

/// 100 rows with a varying outcome and 100 without a success, except a last one of weight `last`.
fn session(size: f64, last: f64) -> StataSession {
    let script = format!(
        r#"
set obs 200
gen byte g = _n > 100
gen byte d = cond(g, _n == 200, mod(_n, 2))
gen double c = cond(g, _n == 200, 1 + mod(_n, 2))
gen double w = {size} * cond(_n == 200, {last}, 1)
if {last} == 0 {{
    replace w = {size} in 200
    replace d = 0 in 200
    replace c = 0 in 200
}}
svyset [pw=w]
"#
    );
    let mut session = StataSession::new(std::path::Path::new("."));
    session.run_script(&script).expect("the data");
    session
}

/// The coefficient is far out, but it has an end: the steps to it must not be cut short.
#[test]
fn a_success_of_little_weight_ends_the_steps() {
    let normal = |p| {
        statrs::distribution::ContinuousCDF::inverse_cdf(
            &statrs::distribution::Normal::standard(),
            p,
        )
    };
    for size in [1.0, 1e5] {
        for last in [1.0, 1e-3, 1e-6] {
            let mut session = session(size, last);
            let mean: f64 = last / (99.0 + last);
            for (fit, want) in [
                ("logit d", (last / 99.0).ln()),
                ("probit d", normal(mean)),
                ("poisson c", (mean / 1.5).ln()),
            ] {
                session
                    .run_script(&format!("svy: {fit} i.g\nscalar b = _b[1.g]"))
                    .unwrap_or_else(|e| panic!("{fit}, {size}, {last}: {e:?}"));
                let Some(StataScalar::Float(b)) = session.scalar("b") else {
                    panic!("no coefficient");
                };
                assert!(
                    (b / want - 1.0).abs() < 1e-9,
                    "{fit}, {size}, {last}: {b} {want}"
                );
            }
        }
    }
}

/// Without that count there is no end.
#[test]
fn a_level_without_any_count_is_refused() {
    for size in [1.0, 1e5] {
        let mut session = session(size, 0.0);
        let refused = session.run_script("svy: poisson c i.g");
        assert_eq!(refused.expect_err("a fit").rc(), 430, "{size}");
    }
}
