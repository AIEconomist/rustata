//! `estat summarize`, which reads the design once for all its columns, against `summarize` of
//! dummies.

use rustata_kernel::StataSession;

#[test]
fn estat_summarize_agrees_with_summarize_of_the_dummies() {
    let script = r#"
clear
set seed 5
set obs 700
gen double x = rnormal()
gen byte g = 1 + int(5 * runiform())
gen byte h = 1 + (runiform() < .3)
gen byte f = 1 + int(3 * runiform())
gen double y = x + g * h + rnormal()
gen double g3x = (g == 3) * x
gen byte g4h2 = g == 4 & h == 2
gen byte g5 = g == 5
quietly regress y x i.g##i.h c.x#i.g [fw=f] if x < 1.5
quietly estat summarize
matrix S = r(stats)
foreach pair in "x x" "3.g#c.x g3x" "4.g#2.h g4h2" "5.g g5" {
  gettoken name dummy : pair
  local row = rownumb(S, "`name'")
  assert `row' > 0 & `row' < .
  quietly summarize `dummy' [fw=f] if x < 1.5
  assert reldif(S[`row', 1], r(mean)) < 1e-12
  assert reldif(S[`row', 2], r(sd)) < 1e-12
  assert S[`row', 3] == r(min) & S[`row', 4] == r(max)
}
quietly replace x = . in 1/20
capture estat summarize
assert _rc == 498
"#;
    let mut session = StataSession::new(std::path::Path::new("."));
    session
        .run_script(script)
        .expect("the statistics of the dummies");
}
