//! The limits of `tobit`, `metobit` and `xttobit`: which outcomes are censored, what `e()` holds,
//! and which limit the predictions take after the rows have moved.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

/// `line` prints the return code of a command, the stored limits, the counts and the fit.
const DATA: &str = r#"
clear
set seed 80
set obs 200
generate int id = ceil(_n / 10)
generate byte half = _n > 100
generate double u = runiform()
generate double x = rnormal()
generate double effect = rnormal() if mod(_n, 10) == 1
replace effect = effect[_n - 1] if missing(effect)
generate double y = 1.5 * x + effect + rnormal()
generate double weight = 1 + runiform()
generate double low = -1 + u
generate double high = 2 + u
generate double inf = low
generate float piled = max(.1, y)
generate float capped = min(.7, y)
generate double third = max(1/3, y)
sort y
generate double least_z = cond(_n == 1, ., weight)
generate double least_u = cond(_n <= 2, ., u)
generate int least_id = cond(_n == 1, ., id)
generate double crossed = cond(_n == 100, 5, low)
generate double some_low = cond(_n == 100, ., low)
generate double some_high = cond(_n == 200, ., high)
generate str4 text = "ab"
scalar number = .25
program line
    ereturn clear
    quietly summarize y
    capture `0'
    if _rc {
        display "r(" _rc ")"
        exit
    }
    display "[`e(llopt)'] [`e(ulopt)'] [`e(limit_l)'] [`e(limit_u)'] " _continue
    display e(N) " " e(N_unc) " " e(N_lc) " " e(N_rc) %9.3f _b[x] %9.3f _se[x] %9.3f e(ll)
end
"#;

/// Compares what the `commands` print.
fn check(case_id: &str, commands: &str) {
    let script = format!("quietly {{\n{DATA}}}\n{commands}\n* @OBSERVE\n");
    let case = DiffCase::new(case_id, script).compare_stdout(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
}

/// The least outcome passes through a macro with 16 digits. A limit below it censors nothing, also
/// if half of the rows are at the minimum.
#[test]
fn a_limit_from_the_data_is_a_number_with_16_digits() {
    let mut commands = String::new();
    for command in [
        "tobit y x, ll",
        "tobit y x, ll ul",
        "tobit piled x, ll",
        "tobit capped x, ul",
        "tobit third x, ll",
        "tobit piled x [pweight = weight], ll vce(cluster id)",
        "tobit y x if half, ll ul",
        "bysort half: tobit y x, ll",
        "tobit y x least_z, ll",
        "tobit y x, ll offset(least_u)",
        "tobit y x, ll vce(cluster least_id)",
        "metobit y x || id:, ll ul",
        "metobit piled x || id:, ll",
        "metobit y x least_z || id:, ll",
        "metobit y x || least_id:, ll",
        "xttobit piled x, i(id) ll",
        "xttobit y x least_z, i(id) ll",
        "xttobit y x, i(least_id) ll",
    ] {
        commands += &format!("line {command}\n");
    }
    check("tobit_limits_from_the_data", &commands);
}

/// A limit is a number, a variable or an expression that is worked out once.
#[test]
fn a_limit_is_a_number_a_variable_or_an_expression() {
    let mut commands = String::new();
    for options in [
        "ll(0.10)",
        "ll(-.5) ul(5.25)",
        "ll()",
        "ll(.)",
        "ll(.) ul(1)",
        "ll(1/3)",
        "ll(ln(2))",
        "ll(number)",
        "ll(r(min) + 1) ul(r(max))",
        "ll(low)",
        "ll(inf)",
        "ll(low) ul(high)",
        "ll(some_low)",
        "ul(some_high)",
        "ll(crossed) ul(high)",
        "ll(2) ul(1)",
        "ll(100)",
        "ul(-100)",
        "ll ll(1)",
        "ll(text)",
        "ll(nosuch)",
        "ll(.a)",
    ] {
        commands += &format!("line tobit y x, {options}\nline metobit y x || id:, {options}\n");
    }
    commands += "line tobit y x, ll(1) ul(1)\n";
    check("tobit_limits_of_every_form", &commands);
}

/// The limit belongs to the fit: rows that move, go or come do not change it.
#[test]
fn predictions_of_metobit_take_the_limit_of_the_fit() {
    let moves = r#"
program predictions
    foreach statistic in reffects mu {
        capture drop new
        quietly predict double new, `statistic'
        quietly summarize new
        display r(N) %9.3f r(sum) %9.3f r(sd)
    }
end
quietly save moves
foreach limits in "ll" "ul" "ll ul" "ll(.1)" "ll(low) ul" {
    use moves, clear
    quietly metobit y x if u > .3 || id:, `limits'
    predictions
    sort x
    predictions
    gsort -u
    predictions
    quietly drop in 1/20
    predictions
    quietly keep if !e(sample)
    predictions
    use moves, clear
    predictions
}
"#;
    check("tobit_limits_in_predictions", moves);
}

/// Black-box: `ll` and `ll()` can stand together, and any other pair is refused. A lower limit that
/// is missing is above every number.
#[test]
fn a_limit_is_given_once() {
    let mut commands = String::new();
    for options in [
        "ll ll()",
        "ll() ll",
        "ll() ll()",
        "ll() ll(1)",
        "ll(.) ll",
        "ll(1) ll()",
        "ll ll() ll()",
        "ul() ul ll()",
        "ll(some_low) ul(3)",
        "ll(some_low) ul(some_high)",
    ] {
        commands += &format!("line tobit y x, {options}\nline metobit y x || id:, {options}\n");
    }
    for options in ["ll(-1) ll(1)", "ll ll(1)", "ul ul"] {
        commands += &format!("line xttobit y x, i(id) {options}\n");
    }
    check("tobit_limits_given_twice", &commands);
}

/// Rows without an upper limit are not censored, also in the scores of the fit.
#[test]
fn unconditional_margins_of_tobit_take_open_limits() {
    let mut commands = String::from(
        r#"
program unconditional
    quietly `0'
    quietly margins, dydx(x) vce(unconditional)
    matrix b = r(b)
    matrix V = r(V)
    display %9.3f b[1, 1] %9.3f sqrt(V[1, 1])
end
"#,
    );
    for fit in [
        "tobit y x, ul(some_high) vce(robust)",
        "tobit y x, ll(low) ul(some_high) vce(cluster id)",
        "tobit y x [pweight = weight], ul(some_high)",
        "tobit y x, ll(inf) vce(robust)",
        "tobit y x, ll ul(inf) vce(robust)",
        "tobit y x if u > .2, ll(ln(.5)) ul(3) vce(robust)",
    ] {
        commands += &format!("unconditional {fit}\n");
    }
    check("tobit_limits_in_unconditional_margins", &commands);
}

/// The variable of a limit can be missing, changed or gone when the predictions are made.
#[test]
fn predictions_of_metobit_need_their_limits() {
    let commands = r#"
program predictions
    syntax [if]
    foreach statistic in reffects mu {
        capture drop new
        capture predict double new `if', `statistic'
        if _rc display "r(" _rc ")"
        else {
            quietly summarize new
            display r(N) %9.3f r(sum) %9.3f r(sd)
        }
    }
end
quietly replace some_low = . if id == 3 & u < .5
quietly save changes
quietly metobit y x if !missing(some_low) || id:, ll(some_low)
predictions
predictions if e(sample)
predictions if id == 2
predictions if id == 3
quietly replace x = . if missing(some_low)
predictions
use changes, clear
quietly metobit y x || id:, ul(some_high)
quietly replace some_high = . in 1/20
predictions
quietly tostring some_high, replace force
predictions
use changes, clear
quietly metobit y x || id:, ll(inf)
rename inf other
predictions
"#;
    check("tobit_limits_changed_after_the_fit", commands);
}
