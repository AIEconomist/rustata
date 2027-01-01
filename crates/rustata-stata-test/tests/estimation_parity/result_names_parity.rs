//! Clean-room parity tests on made-up data: a name has one result in `e()` and in `r()`, whatever
//! its kind.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

#[track_caller]
fn same_output(id: &str, script: &str) {
    let case = DiffCase::new(format!("result_names_{id}"), script).compare_stdout(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{id}: Stata and Rustata must give the same: {err}"));
}

/// Prints what `class'(`name') is.
const KINDS: &str = r#"
program kinds
    args class name
    local text ``class'(`name')'
    capture confirm scalar `class'(`name')
    display "  <`text'> " _rc _continue
    foreach kind in scalars macros matrices {
        local all : `class'(`kind')
        local found : list name in all
        display " `found'" _continue
    }
    display
end
"#;

#[test]
fn a_new_result_replaces_the_one_of_the_same_name() {
    let kinds = [
        ("scalar", "scalar a = 5"),
        ("local", "local a \"77\""),
        ("number", "local a = 7 + 1"),
        ("function", "local a : word 2 of c d"),
        ("empty", "local a \"\""),
        ("matrix", "matrix a = M"),
    ];
    let mut script = format!("clear all\n{KINDS}");
    for (class, command) in [("e", "ereturn"), ("r", "return")] {
        for (before, first) in kinds {
            for (after, second) in kinds {
                script += &format!(
                    "program {before}_{after}_{class}, {class}class\n\
                     matrix M = (1, 2)\n{command} clear\n{command} {first}\n\
                     matrix M = (3, 4)\n{command} {second}\nend\n\
                     {before}_{after}_{class}\n\
                     display \"{class} {before} {after}\"\nkinds {class} a\n"
                );
            }
        }
    }
    same_output("kinds", &script);
}

/// The matrices `e(b)`, `e(V)` and `e(Cns)` stay, and the commands behind a fit still work.
#[test]
fn a_new_result_replaces_one_of_a_fit() {
    let script = format!(
        r#"
clear all
{KINDS}
set obs 50
gen x = mod(_n*7, 11)
gen y = x + mod(_n*29, 31)/7
program change, eclass
    quietly regress y x
    ereturn `0'
end
foreach name in N b V depvar cmd {{
    foreach result in "scalar `name' = 5" "local `name' 77" "local `name'" {{
        display `"`result'"'
        change `result'
        kinds e `name'
        quietly test x
        display "  " %9.0g r(F) " " %9.0g _b[x] " " %9.0g _se[x]
    }}
}}
program count_of_rows, eclass
    tempname b V
    quietly regress y x in 1/20
    local rows = e(N)
    quietly regress y x
    ereturn local N `rows'
    local rows `e(N)'
    matrix `b' = e(b)
    matrix `V' = e(V)
    ereturn post `b' `V', obs(`rows')
end
count_of_rows
display e(N)
"#
    );
    same_output("of_a_fit", &script);
}

/// Commands that take `e(df_r)` from the model do so from a text too.
#[test]
fn residual_degrees_of_freedom_as_a_text() {
    let script = r#"
clear all
set obs 40
gen x = _n - 20.5
gen z = mod(_n*3, 7) - 3
gen g = mod(_n, 3)
gen y = 1 + 0.15*x + 0.5*z + mod(_n*11, 13) - 6
program change, eclass
    args command value
    quietly `command'
    if "`value'" == "same" local value = e(df_r)
    ereturn local df_r `value'
end
foreach command in "regress y x z i.g" "areg y x z, absorb(g)" {
    foreach value in same 8 8.5 {
        display "`command', `value'"
        foreach what in "test x" "testparm x z" {
            change "`command'" `value'
            quietly `what'
            display "  `what' " %9.0g r(F) " " r(df_r) " " %9.0g r(p)
        }
        change "`command'" `value'
        quietly margins, dydx(x)
        matrix T = r(table)
        display "  margins " r(df_r) " " %9.0g T[4, 1] " " %9.0g T[5, 1]
    }
}
change "regress y x z i.g" 8
quietly pwcompare g
matrix T = r(table_vs)
display r(df_r) " " %9.0g T[4, 1] " " %9.0g T[5, 1]
constraint 1 x + z = 1
program change_constrained, eclass
    quietly cnsreg y x z, constraints(1)
    ereturn `0'
end
foreach result in "scalar Cns = 5" "local Cns text" "local Cns" {
    change_constrained `result'
    matrix C = e(Cns)
    display "`result' " colsof(C) " " C[1, 4]
}
"#;
    same_output("df_r", script);
}

/// `outreg2` leaves the number of observations blank when it is a text.
/// For a live run, set `RUSTATA_REFERENCE_PLUS_DIR` to a `PLUS` folder with outreg2.
#[test]
fn outreg2_with_the_observations_as_a_text() {
    let script = r#"
clear all
set obs 60
gen x = mod(_n*7, 11)
gen y = x + mod(_n*29, 31)/7
program change, eclass
    quietly regress y x
    ereturn local N 40
end
change
quietly outreg2 using t1.txt, replace
"#;
    let mut case = DiffCase::new("result_names_outreg2", script)
        .capture_output_files(["t1.txt"])
        .with_reference_ssc_packages(["outreg2"]);
    if let Some(dir) = std::env::var_os("RUSTATA_REFERENCE_PLUS_DIR") {
        case = case.with_reference_plus_dir(dir);
    }
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("Stata and Rustata must give the same: {err}"));
}
