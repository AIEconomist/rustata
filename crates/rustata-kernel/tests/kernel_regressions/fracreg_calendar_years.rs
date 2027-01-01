//! `fracreg` with calendar years and their squares next to the constant. Stata 19.5 does not converge
//! there, so the same model in centred years is the reference.

use rustata_kernel::session::StataSession;

#[test]
fn standard_errors_do_not_depend_on_the_origin_of_the_years() {
    let mut session = StataSession::new(std::env::temp_dir());
    let script = r#"
clear
set seed 7
quietly set obs 480
generate double x = rnormal()
generate id = ceil(_n / 8)
generate w = 1e4 * (1 + mod(_n, 3))
generate year = 1970
generate double t = 0
generate double y = 0
foreach span in 44 50 60 {
    quietly replace year = 2020 - `span' + mod(_n * 7, `span')
    quietly replace t = year - 2020 + `span' / 2
    quietly replace y = invlogit(5 * t / `span' - 4 * (t / `span')^2 + .5 * x + .3 * rnormal())
    foreach link in logit probit {
        foreach options in " " ", vce(cluster id)" " [pw=w]" {
            quietly fracreg `link' y t c.t#c.t x`options'
            local error = _se[c.t#c.t]
            local chi2 = e(chi2)
            quietly fracreg `link' y year c.year#c.year x`options'
            assert e(converged) == 1 & _se[_cons] > 0
            assert abs(_se[c.year#c.year] / `error' - 1) < 1e-5
            assert reldif(e(chi2), `chi2') < 1e-5
        }
    }
}
generate double tiny = x * 1e-11
quietly fracreg logit y x
local z = _b[x] / _se[x]
quietly fracreg logit y tiny
assert reldif(_b[tiny] / _se[tiny], `z') < 1e-6
"#;
    session
        .run_script(script)
        .unwrap_or_else(|err| panic!("{err}"));
}
