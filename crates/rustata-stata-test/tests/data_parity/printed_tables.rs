//! `tabstat, by()` prints its groups; `poisson, irr`, `ologit, or` and `mlogit, rrr` print ratios.

use std::fmt::Write as _;

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

use crate::tabulate_summarize::printed_for;

const RATIOS: &str = r#"clear
set obs 240
gen x = mod(_n * 7, 11) / 5 - 1
gen z = mod(_n * 5, 13) / 6 - 1
gen y = mod(_n * 3, 5) + (x > 0.4) * mod(_n, 4)
gen c = 1 + (x + mod(_n * 11, 17) / 6 > 1) + (x + mod(_n * 5, 19) / 6 > 2.5)
gen w = 1 + mod(_n, 3)
gen half = mod(_n, 2)
"#;

/// The numbers that a table prints in the first two rows of `x`: ratio, standard error, statistic,
/// p-value and limits. The engines lay the table out differently, so only the numbers count.
const READER: &str = r#"
program printed
    capture log close own
    quietly log using printed.txt, text replace name(own)
    `0'
    quietly log close own
    tempname f
    file open `f' using printed.txt, read text
    file read `f' line
    local row 0
    matrix row = J(1, 12, -1)
    while r(eof) == 0 {
        local first : word 1 of `line'
        local second : word 2 of `line'
        if "`first'" == "x" & "`second'" == "|" & `row' < 2 {
            forvalues j = 1/6 {
                local number : word `=`j' + 2' of `line'
                matrix row[1, `=6 * `row' + `j''] = real("`number'")
            }
            local ++row
        }
        file read `f' line
    }
    file close `f'
    matrix P = nullmat(P) \ row
end
"#;

/// Two engines print the same numbers, up to the digits that both show.
#[track_caller]
fn same_numbers(id: &str, calls: &[&str]) {
    let mut script = format!("{RATIOS}{READER}");
    for call in calls {
        writeln!(script, "printed {call}").unwrap();
    }
    script += "* @OBSERVE\n";
    // Stata shows seven digits at most, and two or three decimals of the statistic.
    let case = DiffCase::new(id, script)
        .require_matrices(["P"])
        .tolerances(2e-6, 2e-6);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{id}: the printed ratios differ: {err}"));
}

#[test]
fn ratio_options_print_ratios() {
    same_numbers(
        "printed_ratio_tables",
        &[
            "poisson y x z, irr",
            "poisson y x z [pw=w], irr level(90) vce(robust)",
            "poisson y i.half x if z > -0.9, irr exposure(w) noconstant",
            "poisson y x z",
            "ologit c x z, or",
            "ologit c x z [fw=w], or level(99)",
            "ologit, or",
            "ologit",
            "ologit c x, vce(cluster w)",
            "mlogit c x z, rrr",
            "mlogit c x z, rrr baseoutcome(3) level(80)",
            "mlogit, rrr",
            "mlogit",
            "bysort half: ologit c x, or",
            "nbreg y x z, irr",
        ],
    );
}

const GROUPS: &str = r#"clear
set obs 24
gen g = 1 + mod(_n - 1, 3)
gen x = mod(_n * 7, 11) + 0.25
gen price = 1000 * mod(_n * 5, 13) + 3
gen part = x if g != 2
gen a_very_long_variable_name = x / 7
forvalues j = 1/12 {
gen v_name_`j' = x * `j'
}
gen str12 region = cond(g == 1, "north", cond(g == 2, "", "south-east 9"))
gen str3 tiny = cond(g == 1, "abc", "de")
gen gaps = g
replace gaps = . in 1/4
replace gaps = .a in 5
label define gaps 3 "three" .a "refused"
gen refused = gaps
label values refused gaps
gen income = g
label define income 1 "Low" 2 "A label that is quite long indeed" 3 "High"
label values income income
label variable income "Income group of the household in the year of the survey, before all taxes"
gen short = g
label define short 1 "a" 2 "bb" 4 "never used"
label values short short
gen part_of = g * 1234.5678
gen day_of_survey = mdy(1, g, 2020)
format day_of_survey %td
gen month = mdy(g, 1, 2020)
format month %tdMonth_DD,_CCYY
format price %14.2fc
format x %8.3f
gen w = 1 + mod(_n, 4)
gen strL text = "Émile " + word("a b c", g) + " " + 20000 * "é"
"#;

#[test]
fn tabstat_prints_its_groups() {
    let calls = r#"
tabstat x, by(g) statistics(mean n)
tabstat x, by(g) statistics(mean n) nototal
tabstat x price, by(g) statistics(mean sd n)
tabstat x price part, by(g)
tabstat x part, by(g) columns(statistics) statistics(mean sd n)
tabstat x, by(g) columns(variables) statistics(mean sd)
tabstat x price, by(g) statistics(mean sd) nototal nosep
tabstat x price, by(g) c(s) statistics(q iqr) nosep
tabstat x [aw=w], by(g) statistics(mean n sum)
tabstat x price [fw=w] if g != 2, by(g) statistics(cv semean skewness)
tabstat x x, by(g)
tabstat x price, nototal
quietly tabstat x, by(g)
"#;
    printed_for(GROUPS, "tabstat_printed_groups", calls);
}

#[test]
fn tabstat_names_its_groups() {
    let calls = r#"
tabstat x, by(income)
tabstat x price, by(income) longstub statistics(mean sd)
tabstat x, by(income) labelwidth(40)
tabstat x, by(income) labelwidth(10)
tabstat x price, by(income) c(s) longstub labelwidth(5) varwidth(3)
tabstat x, by(region)
tabstat x, by(region) missing
tabstat x price, by(region) missing longstub
tabstat x, by(tiny)
tabstat x, by(text)
tabstat x, by(gaps)
tabstat x price, by(gaps) missing
tabstat x, by(refused) missing
tabstat x, by(short)
tabstat x, by(part_of)
tabstat x, by(day_of_survey) longstub
tabstat x, by(day_of_survey)
tabstat x, by(month)
tabstat x, by(a_very_long_variable_name)
"#;
    printed_for(GROUPS, "tabstat_printed_group_names", calls);
}

#[test]
fn tabstat_fits_its_columns() {
    let calls = r#"
tabstat v_name_*, by(g)
tabstat v_name_*, by(g) c(s)
tabstat v_name_*
tabstat x, by(g) statistics(mean n sum max min range sd variance cv semean p1 p99)
tabstat x price, by(g) format
tabstat x price day_of_survey, by(g) format c(s) longstub
tabstat x price, by(g) format(%14.3f)
tabstat x price, by(g) format(%3.0f)
tabstat x price, by(g) format(%-12.2f)
tabstat x price, by(g) format()
tabstat x price, by(g) format(%12s) statistics(mean sd)
tabstat x price, format(%-5s) statistics(mean sd)
tabstat x a_very_long_variable_name, by(g) c(s) varwidth(20)
tabstat x price, by(g) labelwidth(50) varwidth(3) nolongstub
tabstat x a_very_long_variable_name, c(s) varwidth(30)
tabstat x a_very_long_variable_name
tabstat x
tabstat x, columns(variables) statistics(mean sd)
set linesize 60
tabstat v_name_*, by(g) longstub
"#;
    printed_for(GROUPS, "tabstat_printed_columns", calls);
}
