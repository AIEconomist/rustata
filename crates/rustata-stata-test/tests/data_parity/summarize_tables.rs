//! The tables that `summarize` prints and the results that `svy: mean` and `svy: total` leave,
//! against StataNow/SE 19.5.

use crate::tabulate_summarize::printed_for;

const DATA: &str = r#"clear
set obs 60
generate x = mod(_n * 7, 11)
generate y = mod(_n * 5, 13) / 2
generate g = 1 + mod(_n, 3)
generate w = 1 + mod(_n, 4)
generate wr = w / 3
generate double income_household_2015 = 1e6 * x + 1234.5
generate huge = 1e30 * (x - 5)
generate tiny = 1e-7 * y
generate day = mdy(1, x + 1, 2020)
format day %td
format y %12.3fc
format tiny %9.2e
generate str3 text = "abc"
generate gaps = x if g > 1
generate none = .
generate one = 1 in 7
label variable x "Hours of work"
label variable y "A label of a variable that is so long that it takes more than one line"
"#;

#[test]
fn tables_without_weights() {
    let calls = r#"
summarize
summarize x y day income_household_2015 tiny, format
summarize x, separator(3)
summarize x-huge, separator(2)
summarize x-gaps, sep(0)
summarize none one text
summarize x if x > 99
summarize x x y x gaps none x
summarize x, meanonly
"#;
    printed_for(DATA, "summarize_tables_plain", calls);
}

#[test]
fn tables_with_weights() {
    let calls = r#"
summarize x-tiny [aw=wr]
summarize x-tiny gaps none text [fw=w]
summarize x income_household_2015 huge [iw=wr]
summarize day y [aw=w], format
generate long millions = 1234567
summarize x [fw=millions]
summarize x [aw=millions]
"#;
    printed_for(DATA, "summarize_tables_weighted", calls);
}

#[test]
fn details() {
    let calls = r#"
summarize x y, detail
summarize gaps text none one, detail
summarize y day, detail format
summarize income_household_2015 [fw=w], detail
summarize x tiny [aw=wr], detail
summarize huge in 1/3, detail
"#;
    printed_for(DATA, "summarize_tables_detail", calls);
}

/// Prints all that an estimation leaves in `e()`. Matrices have few digits: the last ones depend on
/// the order of the sums.
const RESULTS: &str = r#"
program results
    foreach kind in scalars macros matrices {
        local names : e(`kind')
        local names : list sort names
        foreach name of local names {
            if "`kind'" == "scalars" display "`name' = " e(`name')
            if "`kind'" == "macros" display "`name' = `e(`name')'"
            if "`kind'" != "matrices" continue
            matrix M = e(`name')
            display "`name': `: colfullnames M'"
            forvalues i = 1/`= rowsof(M)' {
                forvalues j = 1/`= colsof(M)' {
                    display " " %10.0g round(M[`i', `j'], 1e-7) _continue
                }
                display ""
            }
        }
    }
end"#;

/// All that a survey mean or total leaves in `e()`.
#[test]
fn survey_results() {
    let variables = r#"
generate stratum = 1 + int((_n - 1) / 20)
generate unit = int((_n - 1) / 5)
generate part = mod(int(_n / 4), 2)
generate rate = cond(stratum == 1, 1, 0.1)
generate alone = cond(_n > 55, 4, stratum)
generate zero = 0
generate units = cond(stratum == 1, 4, 20)
generate light = cond(stratum == 2 | unit == 1, 0, w)
replace gaps = . in 7
"#;
    let calls = r#"
quietly svyset unit [pw=w], strata(stratum)
quietly svy: mean x y
results
quietly svy: total x gaps, over(g)
results
quietly svy, subpop(part): total y  x, level(90)
results
quietly svy, subpop(if unit > 5 & part): mean x, over(g part)
results
quietly svyset unit [pw=w], strata(stratum) fpc(rate)
quietly svy: total x zero, over(part)
results
quietly svyset unit [pw=light], strata(stratum) fpc(units)
quietly svy, subpop(if y > 1): mean x, over(part)
results
quietly svyset _n [pw=light], strata(stratum)
quietly svy: total x, over(part)
results
quietly svyset _n, strata(alone) singleunit(centered)
quietly svy: mean zero if alone < 4 | _n == 60
results
"#;
    let data = format!("{DATA}{RESULTS}{variables}");
    printed_for(&data, "summarize_tables_survey_results", calls);
}

/// `format` uses the format of `x` for `L.x`, and a negative `separator()` is like a positive one.
#[test]
fn lags_and_separators() {
    let calls = r#"
summarize L.day, format detail
summarize F2.y, format detail
summarize D.day, format detail
summarize x y day x y, separator(-1)
summarize x y day x y, separator(-3)
foreach options in SEPARATOR(2) FORMAT "format format" "sep(2) separator(2)" separator(1.5) separator(x) {
    capture summarize x, `options'
    display "`options': " _rc
}
"#;
    let data = format!("{DATA}generate t = _n\ntsset t\n");
    printed_for(&data, "summarize_tables_lags_and_separators", calls);
}

/// The sum of analytic weights in the table of `detail`.
#[test]
fn sums_of_weights() {
    let calls = r#"
foreach total in 1000 1000.25 12345.678 999999.5 1234567.89 12345678.9 99999999 123456789.5 1234567890.5 {
    quietly generate double share = `total' / 60
    summarize x [aw=share], detail
    drop share
}
"#;
    printed_for(DATA, "summarize_tables_sums_of_weights", calls);
}

/// With a list, `describe` shows only the table, and runs of blanks in a label as one.
#[test]
fn described_lists() {
    let calls = r#"
describe x
describe g x day text
describe income_household_2015 x, short
"#;
    let data = format!("{DATA}label variable g \"two  blanks   and    more\"\n");
    printed_for(&data, "describe_lists", calls);
}
