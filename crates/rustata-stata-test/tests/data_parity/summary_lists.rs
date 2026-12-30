//! Lists of `summarize`, `correlate` and `svy: mean` with lags, marked groups and ranges, against
//! StataNow/SE 19.5.

use std::fmt::Write as _;

use crate::data_glue_fn_parity::{run, scalar_case};
use crate::repeated_variables::last_results;

const DATA: &str = "clear
set obs 60
gen id = ceil(_n / 6)
gen t = 1 + mod(_n - 1, 6)
gen x = mod(_n * 7, 11)
gen y = mod(_n * 5, 13) / 2
gen z = _n / 4
gen w = 1 + mod(_n, 4)
gen s = 1 + int((_n - 1) / 20)
gen g = 1 + mod(_n * _n + int(_n / 5), 3)
gen h = mod(int(_n / 2), 2)
gen str1 text = \"a\"
replace g = . in 13
replace x = . in 20
xtset id t
";

const LAGS: [(&str, &str); 31] = [
    ("summarize i.L.g", "mean"),
    ("summarize L.i.g", "mean"),
    ("summarize i.L2.g", "mean"),
    ("summarize i.F.g", "mean"),
    ("summarize 1.L.g", "mean"),
    ("summarize ib2.L.g", "mean"),
    ("summarize ib(last).L.g i.g", "mean"),
    ("summarize ib(freq).L.g", "mean"),
    ("summarize x i.L.g y", "mean"),
    ("summarize L.x i.L.g", "mean"),
    ("summarize i.L(1/2).g", "mean"),
    ("summarize L.(i.g x)", "mean"),
    ("summarize i.(L.g h)", "mean"),
    ("summarize i.L.g#c.L.x", "mean"),
    ("summarize c.L.x##i.g", "mean"),
    ("summarize i.L.g##i.h", "mean"),
    ("summarize c.L.x#c.L.x", "mean"),
    ("summarize c.D.x#i.g", "mean"),
    ("summarize i.L.g i.g L.g", "mean"),
    ("summarize 2.g 1.L.g", "mean"),
    ("summarize co.L.x", "mean"),
    ("summarize io2.L.g", "mean"),
    ("summarize i.L.g*", "mean"),
    ("summarize i.L.g if h == 1", "mean"),
    ("summarize i.L.g#c.x in 1/20", "mean"),
    ("summarize i.L.g [aw=w]", "mean"),
    ("summarize c.L.x#i.g [fw=w], detail", "p50"),
    ("summarize i.L.g, meanonly", "mean"),
    ("summarize i.D.g", "N"),
    ("summarize i.L.s", "N"),
    ("summarize i.L.nosuch", "N"),
];

const MARKS: [(&str, &str); 35] = [
    ("summarize L.(x o.y)", "mean"),
    ("summarize L.(o.x o.y)", "mean"),
    ("summarize L(1/2).(x o.y)", "mean"),
    ("summarize D.(o.x y)", "mean"),
    ("summarize c.L.(x o.y)", "mean"),
    ("summarize o1.(g h)", "mean"),
    ("summarize ib9o2.g", "mean"),
    ("summarize ib9o2.g if g < 3", "mean"),
    ("summarize ib9o2.g y", "mean"),
    ("summarize ib3o9.g if g < 3", "mean"),
    ("summarize ib3o2.g 1.g if g < 3", "mean"),
    ("summarize i.g ib9o2.g", "mean"),
    ("summarize io2.g ib9.g", "mean"),
    ("summarize ib9.g#i.g", "mean"),
    ("summarize 2.g#ib9.g", "mean"),
    ("summarize o.(x y)", "mean"),
    ("summarize O.(x y)", "mean"),
    ("summarize c.o.(x y)", "mean"),
    ("summarize o.c.(x y)", "mean"),
    ("summarize c.(x o.y)", "mean"),
    ("summarize c.(o.x)", "mean"),
    ("summarize c.(o.x o.y) [aw=w], detail", "p50"),
    ("summarize (x o.y)", "mean"),
    ("summarize (o.x)", "mean"),
    ("summarize c.(x o.y)#i.g", "mean"),
    ("summarize o.(x y)##c.w", "mean"),
    ("summarize ib(last)o3.g if g < 3", "mean"),
    ("summarize ib(first)o1.g if g > 1", "mean"),
    ("summarize io9.g ib(last).g", "mean"),
    ("summarize ib(last)o9.g i.g#i.h", "mean"),
    ("summarize ib(last)o3.g c.x i.g#c.x if g < 3", "mean"),
    ("summarize 1.g 2.g ib3.g", "mean"),
    ("summarize ib3.g 1.g 2.g", "mean"),
    ("summarize 1.g ib3.g#i.h", "mean"),
    ("summarize 1.g x ib2.g", "mean"),
];

const RANGES: [(&str, &str); 15] = [
    ("correlate x y, NOF", "rho"),
    ("correlate x y, noformat", "rho"),
    ("correlate x y, nowrap c", "cov_12"),
    ("correlate x y, covariance covariance", "rho"),
    ("correlate x y, covariance(1)", "rho"),
    ("correlate x y, nosuch", "rho"),
    ("correlate x - z", "rho"),
    ("correlate x- z", "rho"),
    ("correlate y x - z", "rho"),
    ("correlate x - y w - s if g > 1", "rho"),
    ("correlate (x y) z", "rho"),
    ("correlate x y s", "rho"),
    ("correlate x - z, nof", "rho"),
    ("correlate x - z [aw=w], covariance", "cov_12"),
    ("correlate x - nosuch", "rho"),
];

#[test]
fn factor_terms_may_have_lags() {
    last_results("summary_lists_lags", DATA, &LAGS);
    let unset = format!("{DATA}xtset, clear\n");
    let calls = [("summarize i.L.g", "N"), ("summarize i.g x", "mean")];
    last_results("summary_lists_lags_without_time", &unset, &calls);
}

/// The columns of the lags are gone after the command, also after an error.
#[test]
fn lags_leave_the_data_alone() {
    let calls = [
        "L(1/2)g#h",
        "L(1/2)g##h, detail",
        "h#L(1/2)g [aw=w], meanonly",
        "h#c.L(1/2)x",
        "L(1/2)x#i.x y",
        "L(1/2)text#h",
        "L(1/2)g#h if nosuch",
        "i.L(1/2).g",
    ];
    let mut script = format!("{DATA}save lags\n");
    for (i, call) in calls.iter().enumerate() {
        let _ = write!(
            script,
            "capture summarize {call}\nscalar code{i} = _rc\nscalar mean{i} = r(mean)\n\
             scalar width{i} = c(k)\nscalar changed{i} = c(changed)\n"
        );
    }
    let count = 4 * calls.len();
    run(&scalar_case("summary_lists_no_columns", count, &script));
}

#[test]
fn marks_before_groups_and_named_bases() {
    last_results("summary_lists_marks", DATA, &MARKS);
}

#[test]
fn correlate_reads_a_range_with_blanks() {
    last_results("summary_lists_ranges", DATA, &RANGES);
}

/// The matrices name a variable as often as the list does.
#[test]
fn survey_means_of_repeated_variables() {
    let calls = [
        "svy: mean x y x",
        "svy: mean x x",
        "svy: total x y x",
        "svy: mean x y x, over(h)",
        "svy, subpop(h): mean y x y",
    ];
    let mut script = format!("{DATA}svyset id [pw=w], strata(s)\n");
    for (i, call) in calls.iter().enumerate() {
        let _ = write!(
            script,
            "{call}
matrix V = e(V)
matrix b = e(b)
local list \"`e(varlist)'\"
local size = colsof(V)
scalar size{i} = `size'
scalar words{i} = wordcount(\"`list'\")
scalar mean{i} = b[1, `size']
scalar var{i} = V[`size', `size']
scalar cov{i} = V[`size', 1]
"
        );
    }
    script.push_str("version 15: mean x y x, over(h)\nscalar equations = e(k_eq)\n");
    let count = 5 * calls.len() + 1;
    run(&scalar_case("summary_lists_survey", count, &script));
}
