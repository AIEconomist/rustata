//! `mod()`, `irecode()`, `recode()` and `chop()`: values where rounding matters, cuts that are
//! equal, falling or missing, and every way an expression is evaluated.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

const DATA: &str = r#"
clear
set obs 120
generate double x = real(string((_n - 60) / 10, "%6.1f"))
generate double y = real(string(mod(_n, 7) / 10 + .1, "%4.1f"))
generate f = x
generate long whole = _n * 1000003
generate byte s = mod(_n, 5)
generate double holes = cond(mod(_n, 9) == 0, .b, cond(mod(_n, 11) == 0, ., x))
generate double low = cond(mod(_n, 13) == 0, ., -5)
generate double high = 5 - s
"#;

/// Compares the data that the case leaves and what it prints.
fn check(case: DiffCase) {
    let case = case.compare_dataset(true).compare_stdout(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{}: {err}", case.case_id));
}

#[test]
fn functions_of_cuts_and_remainders_by_row() {
    let script = format!(
        r#"{DATA}
local k 0
quietly foreach call in "mod(x, .1)" "mod(x, y)" "mod(f, .1)" "mod(whole, .7)" "mod(whole, 7)" "mod(holes, .3)" "mod(x[_n-1], .1)" "mod(sum(x), .1)" "floor(mod(x, .1) * 100)" "cond(mod(x, .1) < 0, 1, 0)" "irecode(x, -5, 0, 5)" "irecode(x, 0, 0, 5)" "irecode(x, 5, 0)" "irecode(x, low, high)" "irecode(x, 0, .)" "irecode(x, 0, ., .a)" "irecode(x, 0, .a, .)" "irecode(holes, 0, 5)" "recode(x, -5, 0, 5)" "recode(x, 0, 0, 5)" "recode(x, 5, 0)" "recode(x, low, high)" "recode(x, 0, .)" "recode(holes, 0, 5)" "recode(f, .1, .2, .3)" "recode(s, 1, 3)" "chop(x, .2)" "chop(x, y)" "chop(x + .05, .5)" "chop(holes, .3)" "chop(x, low)" "chop(x, -low)" "chop(f, .10000001)" "chop(x, 0)" {{
    local ++k
    generate double v`k' = `call'
}}
* @OBSERVE
"#
    );
    check(DiffCase::new(
        "functions_of_cuts_and_remainders_by_row",
        script,
    ));
}

#[test]
fn functions_of_cuts_and_remainders_everywhere() {
    let script = format!(
        r#"{DATA}
program value
    capture scalar one = `0'
    display `"`0' "' _rc
    if _rc == 0 display %21x one
end
value mod(1.7, .1)
value mod(-1.7, .1)
value mod(5, 0)
value mod(5, -3)
value mod(-1e-20, 1)
value mod(.a, 3)
value irecode(2, 1, 1)
value irecode(2, 3, 1)
value irecode(3, 2, .)
value irecode(.a, 1, 2)
value irecode(1)
value recode(1.5, 1, 2)
value recode(9, 1, 2)
value recode(.a, 1, 2)
value recode(1, 2)
value recode(3, 2, .a)
value recode(.a, 2, 1)
value chop(1.1, .2)
value chop(-1.9, .2)
value chop(1.5, .6)
value chop(2.5, .6)
value chop(-1.5, .6)
value chop(1.1, .)
value chop(1.1, -1)
value chop(.b, .1)
value chop(1.1)
count if mod(x, .1) < .05
count if recode(x, 0, 5) == 5
count if irecode(x, 0, 0, 5) == 2
count if chop(x, .2) == int(x)
quietly summarize f if mod(x, y) > y / 2 & s == 3
display %12.6f r(mean)
local text = mod(1.7, .1) >= 0
display "`text' " irecode(7, 1, 1, 9)
sort s x
by s: generate double inside = mod(x[_N], .1) + recode(x[1], -30, 0)
egen double most = max(mod(x, .1)), by(s)
replace x = chop(x, .15) in 1/60
mata: st_numscalar("m", sum(mod(st_data(., "x"), st_data(., "y"))))
display %12.6f scalar(m)
* @OBSERVE
"#
    );
    check(DiffCase::new(
        "functions_of_cuts_and_remainders_everywhere",
        script,
    ));
}
