//! Variable lists that name a variable twice, as in `summarize x y x`.
//!
//! In Stata/SE 19.5 the descriptive commands go through such a list as it stands, so `r()` holds
//! the results of the last variable, repeated or not. The golden compares return codes and `r()`.
//! The tables are laid out differently in Rustata, so the second test only checks the rows, in the
//! order that Stata prints.

use std::fmt::Write as _;

use rustata_kernel::StataSession;

use crate::data_glue_fn_parity::{run, scalar_case};

const DATA: &str = "clear
set seed 4711
set obs 60
gen g = 1 + mod(_n, 3)
gen h = 1 + (runiform() < .4)
gen one = 1
gen w = 1 + floor(3 * runiform())
gen str3 s = \"a\" + string(g)
gen double x = rnormal()
gen double y = 2 + 3 * runiform()
gen double zlong = x * y
gen double part = x if x > 0
sort g h x
";

/// Commands, each with the result of the last variable that tells it from the others.
const CALLS: [(&str, &str); 29] = [
    ("summarize x y x", "mean"),
    ("summarize x x", "mean"),
    ("summarize x-zlong x", "mean"),
    ("summarize zl y zlong y", "mean"),
    ("summarize y s y", "mean"),
    ("summarize y x s", "N"),
    ("summarize x y x, meanonly", "mean"),
    ("summarize x y x [aw=w] if h == 1, detail", "p50"),
    ("summarize i.g x i.g", "mean"),
    ("summarize x i.g x i.g x", "mean"),
    ("summarize 2.g x 1.g 2.g", "mean"),
    ("summarize i.g 1.g", "mean"),
    ("summarize i.g#i.h x 1.h#2.g", "mean"),
    ("summarize 2.g#i.h i.h#i.g", "mean"),
    ("summarize c.x#c.y y c.y#c.x", "mean"),
    ("by g: summarize x y x", "mean"),
    ("by g: summarize y x x, detail", "p50"),
    ("by g: summarize i.h x y i.h x", "mean"),
    ("by one, sort: summarize x y x", "mean"),
    ("ci means x y x", "mean"),
    ("ci variances x y x", "Var"),
    ("by g, sort: ci means x y x", "mean"),
    ("centile x y x, centile(25)", "c_1"),
    ("ameans x y x", "mean_g"),
    ("sktest x y x", "P_chi2"),
    ("swilk x y x", "W"),
    ("inspect x y x", "N_neg"),
    ("misstable summarize part x part", "N_eq_dot"),
    ("summarize x nosuch x", "N"),
];

const MORE_DATA: &str = "gen id = ceil(_n / 6)
bysort id (g h x): gen t = _n
gen none = .
gen z = w - 1
xtset id t
sort g h x
gen heavy = cond(g == 3, 9, 1)
gen gap = heavy if _n > 1
gen gaps = one if _n > 1 & _n < 59
gen codes = cond(_n == 1, ., cond(_n == 60, .a, 1))
";

const FACTOR_CALLS: [(&str, &str); 49] = [
    // Two terms of the same factor variables are one list of cells.
    ("summarize 1.g#i.h i.g#1.h", "mean"),
    ("summarize i.h#i.g 2.g#i.h", "mean"),
    ("summarize i.g#i.h#i.one 2.g#1.h#1.one", "mean"),
    ("summarize 2.g#c.x i.g#c.x", "mean"),
    ("summarize 1.g#2.g", "mean"),
    ("summarize i.g#2.g", "mean"),
    ("summarize ib2.g 3.g", "mean"),
    ("summarize ib(last).g 1.g", "mean"),
    ("summarize i.g 1o.g", "mean"),
    ("summarize 1b.g", "N"),
    ("summarize 1.g 7.g", "mean"),
    ("summarize x o.x", "mean"),
    ("summarize ib3.g#i.h i.h", "mean"),
    ("summarize ib3.g", "mean"),
    ("summarize ib3.g i.h i.g#i.h", "mean"),
    ("summarize ib3.g#i.h i.g#1.h", "mean"),
    ("summarize ib3.g#ib2.h 1.g#i.h", "mean"),
    ("summarize 3b.g#2b.h 1.g#1.h", "mean"),
    ("summarize ib3.g#ib2.h#c.x i.g#c.x", "mean"),
    ("summarize ib(last).g ib3.g", "N"),
    ("summarize 1.g#1.y", "N"),
    ("summarize i.g if x > 99", "sum"),
    ("summarize 1.g#i.h i.g#1.h [aw=w], detail", "p50"),
    // `c.g` beside `1.g` does not stand for the levels of `g`.
    ("summarize 1.g#c.g", "mean"),
    ("summarize 1.g##c.g", "mean"),
    ("summarize i(1 2).g#c.g", "mean"),
    ("summarize i.g#c.g 2.g#c.g", "mean"),
    ("summarize 2.g#i.h#c.g, detail", "mean"),
    // The most frequent level is the one with the largest sum of weights. A missing one is
    // above every number.
    ("summarize ib(freq).g [fw=heavy]", "mean"),
    ("summarize i.h ib(freq).g#i.h [aw=heavy]", "mean"),
    ("summarize ib(freq).g [aw=gap]", "mean"),
    ("summarize ib(freq).g [fw=gaps]", "mean"),
    ("summarize ib(freq).g [aw=codes]", "mean"),
    // The only level of the sample has a row, unless the list names it as the base.
    ("summarize ib(freq).g if g == 3", "mean"),
    ("by g, sort: summarize ib(last).g", "mean"),
    ("summarize ib(first).one##i.h if h == 2 [aw=w]", "mean"),
    ("summarize i.h ib(last).one, detail", "mean"),
    ("summarize ib3.g if g == 3", "mean"),
    ("summarize ib(last).g 1.g 3.g", "mean"),
    ("summarize ib(last).g 1.g 2.g", "mean"),
    ("summarize i.h 1.g ib(last).g#i.h", "mean"),
    // `ib7.g` adds a row for a level that is not in the data only as the first term with `g`.
    ("summarize i.g ib7.g", "mean"),
    ("summarize 3.g ib7.g", "mean"),
    ("summarize 1.g ib7.g 3.g", "sum"),
    ("summarize 3.g 7b.g", "mean"),
    ("summarize ib7.g i.g#i.h", "mean"),
    ("summarize ib7.g##i.h", "mean"),
    ("summarize o.(x y)", "mean"),
    ("summarize x o.s", "N"),
];

const MORE_CALLS: [(&str, &str); 33] = [
    ("pwcorr x y x", "rho"),
    ("pwcorr y s x", "rho"),
    ("pwcorr x s", "rho"),
    ("spearman x zlong y", "rho"),
    ("spearman x y zlong, sidak", "p_l"),
    ("spearman x none", "rho"),
    ("spearman x y in 1", "rho"),
    ("tab1 g h g", "r"),
    ("by one, sort: tab1 g h g", "r"),
    ("tab2 g h g, chi2", "chi2"),
    ("xtsum x y x", "sd_w"),
    ("xtsum x s", "sd_w"),
    ("ds x y x", "N"),
    ("mean x y x", "N"),
    // Rows with a weight of zero are not in the table.
    ("tabulate g [aw=z]", "N"),
    ("tabulate g h [fw=z]", "N"),
    ("tabulate g if z == 0 [iw=z]", "r"),
    // String variables, and variables without values.
    ("ci variances x s y, sd", "Var"),
    ("ci variances x, sd", "Var_se"),
    ("ci means x none", "mean"),
    ("ci proportions one x", "proportion"),
    ("centile x s y, centile(25)", "c_1"),
    ("centile x none", "c_1"),
    ("ameans y s", "mean_h"),
    ("ameans y none", "mean_h"),
    ("ameans x", "ub_h"),
    ("swilk x s", "W"),
    ("swilk s x", "W"),
    ("swilk x if _n < 3", "p"),
    ("sktest x s", "P_chi2"),
    ("sktest s x", "P_chi2"),
    ("summarize 1.g#i.s", "N"),
    ("summarize ib1.g ib2.g", "N"),
];

/// What `calls` leave: the return code, `r(N)` and the result that the call names.
pub(crate) fn last_results(name: &str, data: &str, calls: &[(&str, &str)]) {
    let mut script = data.to_owned();
    for (i, (call, result)) in calls.iter().enumerate() {
        let _ = write!(
            script,
            "count if x > 1\ncapture {call}\nscalar code{i} = _rc\nscalar n{i} = r(N)\nscalar last{i} = r({result})\n"
        );
    }
    run(&scalar_case(name, 3 * calls.len(), &script));
}

#[test]
fn results_are_those_of_the_last_variable() {
    last_results("repeated_variables", DATA, &CALLS);
}

#[test]
fn tables_and_cells_follow_the_list() {
    let data = format!("{DATA}{MORE_DATA}");
    last_results("repeated_variables_in_factor_lists", &data, &FACTOR_CALLS);
    last_results("repeated_variables_in_tables", &data, &MORE_CALLS);
}

#[test]
fn matrices_name_a_variable_as_often_as_the_list() {
    let calls = [
        ("pwcorr x y x, sig", "r(sig)"),
        ("spearman x y x, bonferroni", "r(P)"),
        ("mean x y x", "e(V)"),
        ("total x y x [pw=w]", "e(V)"),
        ("mean x y x, over(h)", "e(V)"),
    ];
    let mut script = DATA.to_owned();
    for (i, (call, matrix)) in calls.iter().enumerate() {
        let _ = write!(
            script,
            "{call}
matrix M = {matrix}
local names : colnames M
scalar size{i} = colsof(M)
scalar named{i} = strpos(\"`names'\", \"x y x\") > 0
scalar second{i} = M[2, 1]
scalar third{i} = M[3, 2]
"
        );
    }
    script.push_str("mean x y x\nscalar rank = e(rank)\nds x y x\nlocal list \"`r(varlist)'\"\nscalar listed = \"`list'\" == \"x y x\"\n");
    let count = 4 * calls.len() + 2;
    run(&scalar_case(
        "repeated_variables_in_matrices",
        count,
        &script,
    ));
}

/// The first words of the table rows that `command` prints.
fn rows(session: &mut StataSession, command: &str) -> String {
    session.take_output();
    session.run_script(&format!("{command}\n")).unwrap();
    let text = session.take_output();
    let names = text.lines().filter_map(|line| line.split_once('|'));
    let names = names.map(|(name, _)| name.trim());
    let names: Vec<&str> = names.filter(|name| *name != "Variable").collect();
    names.join(" ")
}

#[test]
fn rows_are_in_the_order_of_the_list() {
    let mut session = StataSession::new(std::env::temp_dir());
    session.run_script(DATA).unwrap();
    for (command, expected) in [
        ("summarize x y x", "x y x"),
        ("summarize x~ zl x*", "x zlong x"),
        ("forvalues i = 1/3 {\nsummarize x x\n}", "x x x x x x"),
        ("by g: summarize x y x", "x y x x y x y"),
        ("by g: summarize 1.h x 1.h x", "1.h x x 1.h x x 1.h x x"),
        ("summarize 2.g x 1.g 2.g y", "1.g 2.g x y"),
        ("summarize 1.g x i.g y 1.g", "1.g x y"),
        ("summarize x 1.g#2.h x 2.h#1.g", "x 1.g#2.h x"),
        (
            "summarize i.h i.g##i.h if g < 3 & h < 2",
            "1.h 1.g 2.g 1.g#1.h 2.g#1.h",
        ),
        ("summarize 1.g#i.h i.g#1.h", "0.g#1.h 1.g#0.h"),
        ("summarize i.h#i.g 2.g#i.h x", "0.h#1.g 0.h#2.g 0.h#3.g x"),
        (
            "summarize ib3.g#i.h i.h",
            "1.g#1.h 1.g#2.h 2.g#1.h 2.g#2.h 1.h 2.h",
        ),
        ("summarize ib2.g 3.g o.x x", "3.g x x"),
        ("summarize 3b.g#2b.h 1.g#1.h", "1.g#1.h"),
        ("summarize ib(last).g 1.g 7.g", "1.g 7.g"),
    ] {
        assert_eq!(rows(&mut session, command), expected, "{command}");
    }
}
