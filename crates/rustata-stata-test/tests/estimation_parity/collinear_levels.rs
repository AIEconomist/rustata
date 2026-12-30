//! `_rmcoll` and `_rmdcoll` on factor variables with many levels: which terms are omitted when
//! factors are nested, cells are empty, and numbers are nearly collinear.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

#[test]
fn terms_omitted_beside_many_levels() {
    let script = r#"
clear
set obs 900
generate int g = 1 + mod(_n * 7, 36)
generate byte few = mod(floor(_n / 36), 4)
generate byte region = floor((g - 1) / 6)
generate int twin = 100 + g
generate byte rare = _n == 17
generate double x = sin(_n) + mod(_n, 5)
generate double z = 1e6 * cos(3 * _n) + 5e6
generate double near = x + 1e-7 * cos(_n)
generate double apart = x + 1e-2 * cos(_n)
generate double sum = 2 * x - z
generate double level = g^2 / 7
generate double y = x + g / 9 + sin(5 * _n)
generate double w = 1 + mod(_n, 7) / 3
replace x = . in 5
replace g = .a in 9
program check
    capture `0'
    display _rc " " r(k_omitted)
    local list `r(varlist)'
    forvalues at = 1(60)`=strlen("`list'")' {
        display substr("`list'", `at', 60)
    }
end
check _rmcoll i.g x, expand
check _rmcoll ibn.g x, expand
check _rmcoll ibn.g x, expand noconstant
check _rmcoll i.region i.g x, expand
check _rmcoll i.g i.region x, expand
check _rmcoll i.g i.twin level, expand
check _rmcoll level i.g, expand
check _rmcoll x near apart z sum i.g, expand
check _rmcoll i.g#i.few, expand
check _rmcoll i.region##i.few x near, expand
check _rmcoll i.g##c.x i.region#c.x, expand
check _rmcoll i.g i.rare c.x#i.rare x, expand
check _rmcoll i.g x sum z [aweight = w], expand
check _rmcoll i.g x if few != 2 & g != 7, expand
check _rmcoll i.g i.region x
check _rmdcoll y i.g x
check _rmdcoll y i.region i.g x near [aweight = w]
check _rmdcoll level i.g x
check _rmdcoll sum i.g x z
* @OBSERVE
"#;
    let case = DiffCase::new("terms_omitted_beside_many_levels", script).compare_stdout(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{}: {err}", case.case_id));
}
