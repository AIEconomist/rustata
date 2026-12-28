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

#[test]
fn results_are_those_of_the_last_variable() {
    let mut script = DATA.to_owned();
    for (i, (call, result)) in CALLS.iter().enumerate() {
        let _ = write!(
            script,
            "count if x > 1\ncapture {call}\nscalar code{i} = _rc\nscalar n{i} = r(N)\nscalar last{i} = r({result})\n"
        );
    }
    run(&scalar_case("repeated_variables", 3 * CALLS.len(), &script));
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
    ] {
        assert_eq!(rows(&mut session, command), expected, "{command}");
    }
}
