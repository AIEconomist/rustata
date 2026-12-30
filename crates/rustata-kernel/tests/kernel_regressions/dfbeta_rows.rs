//! `dfbeta` against regressions without one row.

use rustata_kernel::StataSession;

#[test]
fn dfbeta_agrees_with_the_regression_without_the_row() {
    let script = r#"
clear
set seed 3
set obs 300
gen double x = rnormal()
gen double z = rnormal()
gen byte g = 1 + int(3 * runiform())
gen double y = x - z + g + rnormal()
quietly regress y x z i.g
scalar scale_x = _se[x] / e(rmse)
scalar scale_g = _se[3.g] / e(rmse)
scalar b_x = _b[x]
scalar b_g = _b[3.g]
dfbeta
foreach i in 1 255 256 257 300 {
  quietly regress y x z i.g if _n != `i'
  assert reldif(_dfbeta_1[`i'], (b_x - _b[x]) / (e(rmse) * scale_x)) < 1e-6
  assert reldif(_dfbeta_4[`i'], (b_g - _b[3.g]) / (e(rmse) * scale_g)) < 1e-6
}
"#;
    let mut session = StataSession::new(std::path::Path::new("."));
    session
        .run_script(script)
        .expect("the regressions without a row");
}
