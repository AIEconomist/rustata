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

/// The matrices `e(b)` and `e(V)` stay, and the commands behind a fit still work.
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
