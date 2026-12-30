//! `mean` and `total` with `over()`: groups without observations or without weight, against
//! StataNow/SE 19.5.

use crate::tabulate_summarize::printed_for;

/// Prints what depends on the groups, a line for each column.
const RESULTS: &str = r#"
program results
    display e(N) " " e(N_over) " " e(df_r) " " e(rank) " " e(N_clust) " " e(N_psu)
    foreach name in over_namelist OVER_NAMELIST {
        display "`name'"
        foreach group in `e(`name')' {
            display "  `group'"
        }
    }
    local names : e(matrices)
    local names : list sort names
    foreach name of local names {
        matrix M = e(`name')
        display "`name' " rowsof(M) " " colsof(M)
        local terms : colfullnames M
        forvalues j = 1/`= colsof(M)' {
            gettoken term terms : terms
            display "  `term' " %10.0g round(M[1, `j'], 1e-7) %10.0g round(M[rowsof(M), `j'], 1e-7)
        }
    }
    quietly count if e(sample)
    display "sample " r(N)
end"#;

const DATA: &str = r#"clear
set obs 60
generate x = mod(_n * 7, 11)
generate y = mod(_n * 5, 13) / 2
generate zero = 0
generate g = 1 + mod(_n, 3)
generate h = mod(_n, 2)
generate one = 4
generate w = 1 + mod(_n, 4)
generate light = cond(g == 2, 0, w)
generate first = cond(g == 1, 0, w)
generate nothing = 0
generate empty = g == 2 & h == 1
generate stratum = 1 + int((_n - 1) / 20)
generate unit = 1 + int((_n - 1) / 5)
generate fraction = cond(g == 2, 2.5, g)
"#;

#[test]
fn groups_without_observations() {
    let calls = r#"
quietly mean x if !empty, over(g h)
results
quietly total x y if !(g == 1 & h == 0), over(g h)
results
quietly mean x if !empty, over(g one h)
results
quietly mean x zero, over(g)
results
quietly mean x [aw=light], over(g h)
results
"#;
    let data = format!("{DATA}{RESULTS}\n");
    printed_for(&data, "over_groups_empty", calls);
}

#[test]
fn groups_without_weight() {
    let calls = r#"
quietly mean x [fw=light], over(g)
results
quietly mean x [fw=light], over(g)
matrix T = r(table)
display T[1, 1] " " T[1, 2] " " T[2, 2] " " T[7, 2]
quietly mean x [fw=light]
results
quietly total x y [iw=light] if h, over(g) vce(cluster unit)
results
quietly total x [iw=first], over(g)
results
quietly mean x [fw=light] if !(g == 1 & h == 1), over(g h)
results
"#;
    let data = format!("{DATA}{RESULTS}\n");
    printed_for(&data, "over_groups_zero_weight", calls);
}

#[test]
fn survey_groups() {
    let calls = r#"
quietly svyset unit [pw=w], strata(stratum)
quietly svy: mean x if !empty, over(g h)
results
quietly svy: total x if !(g == 1 & h == 1), over(g h)
results
quietly svyset unit [pw=light], strata(stratum)
quietly svy: mean x, over(g)
results
quietly svy: total x if !(g == 1 & h == 1), over(g h)
results
"#;
    let data = format!("{DATA}{RESULTS}\n");
    printed_for(&data, "over_groups_survey", calls);
}

#[test]
fn empty_subpopulations() {
    let calls = r#"
quietly svyset unit [pw=light], strata(stratum)
generate second = g == 2
foreach call in "mean x" "total x, over(h)" "regress x h" "proportion h" "logit h x" {
    foreach part in nothing second {
        capture svy, subpop(`part'): `call'
        display "`part' `call': " _rc
    }
}
capture svy: mean x if x > 99
display _rc
capture svy: mean x, over(fraction)
display _rc
"#;
    printed_for(DATA, "over_groups_empty_subpopulations", calls);
}

#[test]
fn empty_cells_dropped() {
    let calls = r#"
set emptycells drop
quietly mean x if !empty, over(g h)
results
quietly svyset unit [pw=w], strata(stratum)
quietly svy: mean x if !(g == 1 & h == 0), over(g h)
results
quietly mean x if g == 2, over(g h)
results
set emptycells keep
"#;
    let data = format!("{DATA}{RESULTS}\n");
    printed_for(&data, "over_groups_dropped", calls);
}

/// Version 15 has no groups without observations.
#[test]
fn old_version() {
    let calls = r#"
version 15: quietly mean x if !empty, over(g h)
matrix b = e(b)
display "`: colfullnames b'"
display b[1, 1] " " b[1, 4] " " e(N_over) " `e(over_namelist)'"
"#;
    printed_for(DATA, "over_groups_version_15", calls);
}

#[test]
fn coefficients_of_groups() {
    let calls = r#"
quietly mean x if !empty, over(g h)
display _b[c.x@3.g#1.h] " " _b[c.x@2.g#1.h] " " _se[c.x@2.g#1.h]
quietly lincom _b[c.x@2.g#0.h] - _b[c.x@1.g#0.h]
display %9.6f r(estimate) %9.6f r(se)
quietly test _b[c.x@2.g#0.h] = _b[c.x@1.g#0.h]
display r(df) %9.6f r(F)
"#;
    printed_for(DATA, "over_groups_coefficients", calls);
}
