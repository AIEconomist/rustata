//! `tabstat` had two engines, chosen by a `[` in the call. They disagreed on options,
//! refusals and percentiles.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, scalar_key};

const DATA: &str = r#"
clear
set obs 12
gen double x = _n^2 + mod(_n, 3)*.5
replace x = . in 10
gen double y = _n + 1
replace y = . in 1
gen str4 sv = "ab"
gen byte g = cond(_n <= 4, 1, cond(_n <= 8, 2, .))
replace g = .a in 12
label define gl 1 "Low" 2 "High one" .a "miss a"
label values g gl
gen w = 1 + mod(_n, 3)
"#;

fn run(case: DiffCase, matrices: &[&str], scalars: &[&str]) {
    let case = case
        .require_matrices(matrices.iter().copied())
        .require_scalars(scalars.iter().map(|s| scalar_key::scalar(s)));
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{}: {err}", case.case_id));
}

/// The return code of every call, and whether it left results behind. Each call runs without
/// weights, with a subscript in `if` (which used to select the other engine) and with weights.
#[test]
fn aie314_tabstat_options() {
    let options = [
        // statistics()
        "s(n,mean)",
        "s(n, mean)",
        "s(,mean)",
        "s(mean ,sd)",
        "s(mean , sd)",
        "s()",
        "s(,)",
        "s(foo)",
        "s(p2)",
        "s(m)",
        "s(c)",
        "s(se)",
        "s(mean mean n)",
        "s(\"mean sd\")",
        "s(`\"mean\"' \"sd\")",
        "s(MEAN Sd N Q)",
        "s(co me su ma mi r v sem sk k med)",
        "stats",
        "s(mean) stat(sd)",
        // columns()
        "columns(STATISTICS)",
        "columns(stats)",
        "c(v)",
        "c()",
        "c(\" \")",
        "c(\"s\")",
        "c(variabless)",
        "C(s)",
        // format(), widths
        "format(%9.2f)",
        "f",
        "nof",
        "format()",
        "format(\" \")",
        "format(%q)",
        "format(9.2f)",
        "format(%9.2f %9.0g)",
        "format(%dD_m_Y)",
        "format(%tg)",
        "format(%~9s)",
        "format(%tbfoo)",
        "la(8.0) va(1e1)",
        "la(8d0)",
        "la(-5)",
        "la()",
        "la(2.5)",
        "la(2147483648)",
        "va(a)",
        // flags
        "lo nosep",
        "longstub nolongstub",
        "not",
        "total",
        "case s(n)",
        "same s(n)",
        "nosame case s(n)",
        "sam",
        "nolabel",
        "foo",
        "save",
        "nosave",
        "nosav",
        "nosave save",
        "SAVE",
        // by()
        "by(g) s(n)",
        "by(g) not",
        "by(g) m s(n)",
        "by(g) nomissing",
        "by(g) by(g)",
        "by()",
        "by(\" \")",
        "by(\"g\")",
        "by(g sv)",
        "by(nosuch)",
    ];
    let mut script = format!(
        "{DATA}
capture program drop probe
program define probe
    local rc = _rc
    capture matrix T = r(StatTotal)
    matrix R = nullmat(R) \\ (`rc', rowsof(T), T[1, 1], T[rowsof(T), colsof(T)])
end
"
    );
    for option in options {
        for sample in ["", " if x[1] < .", " [fw=w]"] {
            script += &format!(
                "quietly summarize w\ncapture tabstat x y{sample}, {option} save\nprobe\n"
            );
        }
    }
    let calls = [
        "tabstat, save",
        "tabstat sv, save",
        "tabstat nosuch, save",
        "tabstat x x y, s(n) save",
        "tabstat y x*, s(n) save",
        "tabstat x if x < 0, save",
        "tabstat x if g >= ., by(g) save",
        "tabstat x in 10, s(n sum mean) save",
        "tabstat x, s(n) by(g) if x < 50, save",
        "tabstat x [iw=w], save",
        "tabstat x [aw=-w], save",
        "tabstat x [fw=w/2], save",
        "tabstat x [aw=0], save",
        "tabstat x",
    ];
    for call in calls {
        script += &format!("quietly summarize w\ncapture {call}\nprobe\n");
    }
    let case = DiffCase::new("aie314_tabstat_options", script);
    run(case, &["R"], &[]);
}

#[test]
fn aie314_tabstat_groups() {
    let script = format!(
        "{DATA}
gen strL lg = cond(_n <= 4, \"b x\", cond(_n <= 8, \"a\", \"\"))
gen str6 bg = cond(_n <= 4, \"b\" + char(233), \"a\" + char(200))
gen double fg = cond(_n <= 4, 1.5, cond(_n <= 8, .1, -3))
tabstat x y, by(g) s(n mean) missing save
matrix G1 = r(Stat1)
matrix G4 = r(Stat4)
matrix GT = r(StatTotal)
scalar g_names = \"`r(name1)'|`r(name2)'|`r(name3)'|`r(name4)'|`r(name5)'\"
tabstat x [aw=w], by(lg) s(n p50) save
matrix L2 = r(Stat2)
matrix LT = r(StatTotal)
scalar l_names = \"`r(name1)'|`r(name2)'|`r(name3)'\"
tabstat x, by(lg) s(n p50) missing save
matrix M1 = r(Stat1)
matrix M3 = r(Stat3)
scalar m_names = \"`r(name1)'|`r(name2)'|`r(name3)'\"
tabstat x, by(bg) s(n) save
scalar b_name = \"`r(name1)'\" == \"a\" + char(200)
matrix B2 = r(Stat2)
tabstat x if x[1] < ., by(fg) s(n) nototal save
scalar f_names = \"`r(name1)'|`r(name2)'|`r(name3)'\"
capture confirm matrix r(StatTotal)
scalar f_total = _rc
* @OBSERVE
"
    );
    run(
        DiffCase::new("aie314_tabstat_groups", script),
        &["G1", "G4", "GT", "L2", "LT", "M1", "M3", "B2"],
        &[
            "g_names", "l_names", "m_names", "f_names", "b_name", "f_total",
        ],
    );
}

/// Sums are compensated, so a constant .1 has a mean one bit off .1 and a skewness of -1. Percentiles
/// use the 1e-7 tolerance of weighted data only when a weight is given.
#[test]
fn aie314_tabstat_numbers() {
    let all = "s(n mean sum max min range sd var cv sem sk k p1 p5 p10 q p90 p95 p99 iqr)";
    let script = format!(
        "{DATA}
gen double c = .1
gen double big = 1e8 + _n/7
tabstat x y big, {all} save
matrix U = r(StatTotal)
tabstat x y big [aw=w], {all} save
matrix A = r(StatTotal)
tabstat x y big [fw=w], {all} save
matrix F = r(StatTotal)
matrix C = J(3, 4, .)
local i 0
foreach weight in \" \" \"[aw=w]\" \"[fw=w]\" {{
    local ++i
    tabstat c `weight', s(sd cv sk k) save
    matrix T = r(StatTotal)
    matrix C[`i', 1] = (T[1, 1]*1e17, T[2, 1]*1e16, T[3, 1], T[4, 1])
}}
tabstat x if x[1] < . in 2, s(sd sem sk iqr) save
matrix ONE = r(StatTotal)
clear
set obs 4
gen double x = cond(_n == 1, .1, cond(_n == 2, .2, cond(_n == 3, .7, 5)))
gen double w = 3
matrix S = J(4, 4, .)
forvalues i = 1/4 {{
    tabstat x in `i' [aw=w], s(sd sk k) save
    matrix T = r(StatTotal)
    quietly summarize x in `i' [aw=w], detail
    matrix S[`i', 1] = (T[2, 1], T[3, 1], r(skewness), r(kurtosis))
}}
tabstat x in 1 [fw=w], s(sd sk k) save
matrix S = S \\ (r(StatTotal)', .)
clear
set obs 100001
gen double x = _n
gen byte one = 1
tabstat x, s(p1 p50 p99) save
matrix P = r(StatTotal)
tabstat x if x[1] < ., s(p1 p50 p99) save
matrix P = P, r(StatTotal)
tabstat x [fw=one], s(p1 p50 p99) save
matrix P = P, r(StatTotal)
summarize x [fw=one], detail
matrix P = P, (r(p1) \\ r(p50) \\ r(p99))
* @OBSERVE
"
    );
    run(
        DiffCase::new("aie314_tabstat_numbers", script),
        &["U", "A", "F", "C", "ONE", "S", "P"],
        &[],
    );
}

/// Wrappers pass empty locals: `format("")` and `by("")` count as not given.
#[test]
fn aie314_tabstat_blank_arguments() {
    let script = r#"
clear
set obs 12
gen double x = _n
gen byte g = mod(_n, 2)
gen double w = 1 + mod(_n, 3)
matrix RC = J(1, 12, .)
local i 0
foreach option in `"format("")"' `"format(`""')"' `"format(" %9.2f ")"' `"format("%9.2f ")"' `"format(" ")"' `"format("%9.2f %9.0g")"' {
    foreach weight in "" "[aw=w]" {
        local ++i
        capture tabstat x `weight', `option' save
        matrix RC[1, `i'] = _rc
    }
}
matrix BY = J(1, 8, .)
local i 0
foreach option in `"by("")"' `"by(`""')"' `"by(" ")"' `"by(" g ")"' {
    foreach weight in "" "[aw=w]" {
        local ++i
        capture tabstat x `weight', `option' save
        matrix BY[1, `i'] = _rc
    }
}
* @OBSERVE
"#;
    run(
        DiffCase::new("aie314_tabstat_blank_arguments", script),
        &["RC", "BY"],
        &[],
    );
}
