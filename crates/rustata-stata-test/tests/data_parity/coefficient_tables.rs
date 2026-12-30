//! `r(table)` from posted results and after `mi estimate, post`, and names of terms in
//! `estimates table`, against StataNow/SE 19.5.

use crate::tabulate_summarize::printed_for;

const DATA: &str = r#"clear
set obs 60
generate x = mod(_n * 7, 11)
generate y = mod(_n * 5, 13) / 2
generate g = 1 + mod(_n, 3)
generate h = mod(_n, 2)
generate w = 1 + mod(_n, 4)
generate light = cond(g == 2, 0, w)
generate unit = 1 + int((_n - 1) / 5)
generate z = cond(mod(_n, 7) == 0, ., 2 * x + mod(_n * 3, 7))
svyset unit [pw=w]
program table_of
    matrix T = r(`0')
    local terms : colfullnames T
    local rows : rowfullnames T
    forvalues i = 1/`= rowsof(T)' {
        gettoken row rows : rows
        local line
        forvalues j = 1/`= colsof(T)' {
            local cell : display %10.0g T[`i', `j']
            local line `line' `cell'
        }
        display "`row': `line'"
    }
end
"#;

#[test]
fn error_codes_of_posted_results() {
    let program = r"
program post_with, eclass
    matrix B = (1, 5, 3)
    matrix V = (.25, 0, 0 \ 0, .16, 0 \ 0, 0, .5)
    matrix colnames B = a b c
    matrix colnames V = a b c
    matrix rownames V = a b c
    ereturn post B V
    matrix E = `0'
    ereturn matrix error = E
    ereturn local cmd custom
end
program post_df, eclass
    post_with (0, 3, 1)
    matrix D = `0'
    ereturn matrix df_mi = D
    ereturn local mi mi
end
";
    let calls = r#"
foreach code of numlist 0/5 8 {
    post_with (0, `code', 0)
    quietly ereturn display
    display `code'
    table_of table
}
foreach codes in (3) (3,0) (3\0\0) (0,3,0,0) (0,3,0\0,0,0) {
    post_with `codes'
    capture ereturn display
    display _rc " " r(level)
}
foreach df in (4,5,6) (4\5\6) (4,5) (4,5,6\1,2,3) (1e17,5,6) (3e17,5,6) (1e300,5,6) {
    post_df `df'
    foreach command in "ereturn display" _coef_table {
        capture `command'
        display "`df' " _rc " " r(level)
        if !_rc display %10.0g el(r(table), 4, 1)
    }
}
"#;
    printed_for(&format!("{DATA}{program}"), "posted_error_codes", calls);
}

#[test]
fn imputed_degrees_of_freedom() {
    let data = format!(
        "{DATA}
mi set wide
mi register imputed z
mi impute regress z x y, add(3) rseed(31)
mi svyset unit [pw=w]
"
    );
    let calls = r#"
foreach call in "regress y z x i.g" "logit h z" "mean z, over(g)" "total z [fw=light], over(g)" "svy: regress y z" {
    foreach options in "" ", nosmall" {
        display "`call'`options'"
        quietly mi estimate, post `=subinstr("`options'", ",", "", 1)': `call'
        quietly ereturn display
        table_of table
        quietly ereturn display, level(90)
        display %9.0g r(table)[5, 1] %9.0g r(table)[6, 1]
    }
}
"#;
    printed_for(&data, "imputed_degrees_of_freedom", calls);
}

#[test]
fn groups_without_weight_in_some_imputations() {
    let data = format!(
        "{DATA}
generate part = 1 + mod(_n, 4)
generate zero = cond(part == 3, 0, x)
generate double heavy = cond(part == 3 & mod(_n, 3) == 0, 0, w)
generate member = 1
replace member = . if part == 3 & mod(_n, 3) != 0
mi set flong
mi register imputed member
mi set M = 3
replace member = 1 if _mi_m > 0 & member == .
generate varying = member
replace varying = 0 if _mi_m == 2 & part == 3 & mod(_n, 3) != 0
"
    );
    let calls = r#"
foreach member in member varying {
    foreach command in mean total {
        foreach name in zero x {
            capture mi estimate, post esampvaryok: `command' `name' [fw=heavy] if `member' == 1, over(part)
            display "`member' `command' `name' " _rc
            if !_rc display %9.0g e(b)[1, 1] %9.0g e(b)[1, 3] %9.0g e(V)[3, 3]
        }
    }
}
"#;
    printed_for(&data, "groups_without_weight_in_some_imputations", calls);
}

#[test]
fn levels_of_posted_terms() {
    let program = r"
program post_names, eclass
    matrix B = (`1')
    matrix V = diag((`2'))
    matrix colnames B = `3'
    matrix colnames V = `3'
    matrix rownames V = `3'
    ereturn post B V
    ereturn local cmd custom
end
program values
    quietly estimates table `0'
    table_of coef
end
";
    let calls = r#"
post_names "1.5, 2.5, 3.5" ".1, .2, .3" "2.h@2vs1.g 2.h@3vs1.g 3.h@2vs1.g"
estimates store pairs
post_names "0, 5, 2" "0, 1, 1" "c.x@2.g co.x@4o.g c.x@5.g"
estimates store marked
values pairs marked
post_names "1, 0, 2" "1, 0, 1" "c.x@2.g co.x@4o.g c.x@5.g"
estimates store empty
values marked empty
post_names "0, 0, 0, 0, 1" "0, 0, 0, 0, 1" "1b.g 2o.g 1b.g#1o.h o.x y"
estimates store by_hand
values by_hand pairs
"#;
    printed_for(&format!("{DATA}{program}"), "levels_of_posted_terms", calls);
}

#[test]
fn random_numbers_in_a_condition() {
    let calls = r#"
foreach call in "mean x [fw=light]" "mean x [fw=w]" "mean x [aw=light]" "total x y [fw=light]" "total x y [iw=w]" {
    gettoken command weight : call, parse("[")
    set seed 42
    quietly `command' `weight' if runiform() < 0.6, over(g)
    quietly count if e(sample)
    display "`call' " r(N) " " e(N) " " %21x runiform()
}
"#;
    printed_for(DATA, "random_numbers_in_a_condition", calls);
}

#[test]
fn refused_groups() {
    let data = format!(
        "{DATA}
generate double large = cond(g == 2, 2147483647, g)
generate double larger = cond(g == 2, 2147483648, g)
generate double huge = g * 1e20
generate missing = .
generate outside = cond(h, ., x)
generate double fraction = cond(g == 2 & h, 1 + 1e-13, g)
generate part = 1 + (unit > 4) + (unit > 8)
generate within = cond(part == 2 & h, -1, g)
generate beside = cond(part == 2 & !h, -1, g)
generate late = cond(part == 2 & h, ., x)
generate only = cond(part == 1, x, .)
generate wrong = cond(inlist(_n, 3, 25, 50), -1, h)
generate partly = cond(inlist(_n, 3, 25, 50), ., g)
generate nowhere = cond(part == 1, .a, g)
generate first = cond(inlist(_n, 3, 25, 50), 0, w)
"
    );
    let calls = r#"
foreach command in "mean x" "total x" "svy: mean x" "svy: total x" "proportion h" {
    foreach group in large larger huge {
        capture `command', over(`group')
        display "`command' `group' " _rc
    }
}
foreach name in missing outside {
    capture svy, subpop(h): mean `name'
    display "`name' " _rc
}
foreach command in "proportion larger" "proportion h fraction" "mean x, over(larger)" "total y, over(h fraction)" {
    foreach members in "if g != 2" "if !h" "if x > 99" {
        capture svy, subpop(`members'): `command'
        display "`members' `command' " _rc
    }
}
foreach design in "unit [pw=w], strata(part)" "unit [pw=light], strata(part)" "_n, strata(part)" {
    quietly svyset `design'
    foreach members in "if part == 1" "if part < 3" "if part == 2 & h" {
        foreach group in within beside {
            foreach command in "mean x" "total late" "mean x late" {
                capture svy, subpop(`members'): `command', over(`group')
                display "`members' `command' `group' " _rc
            }
        }
    }
}
foreach design in "unit [pw=w], strata(part)" "unit [pw=first], strata(part)" "_n [pw=first]" {
    quietly svyset `design'
    foreach members in "" ", subpop(if part == 1)" ", subpop(if part < 3)" ", subpop(if part == 2 & h)" {
        foreach group in "partly wrong" "wrong partly" "partly within" "g wrong" "nowhere wrong" {
            foreach command in "mean x" "total late" "mean only" "total missing" {
                capture svy`members': `command', over(`group')
                display "`members' `command' `group' " _rc
            }
        }
    }
}
foreach design in "[pw=w]" "[pw=light]" "[pw=missing]" {
    quietly svyset unit `design'
    foreach members in h missing "if g == 2" "if x > 99" {
        foreach name in missing outside x {
            capture svy, subpop(`members'): regress y `name'
            display "`design' `members' `name' " _rc
        }
        capture svy, subpop(`members'): poisson g x if x > 99
        display "`design' `members' " _rc
    }
}
"#;
    printed_for(&data, "refused_groups", calls);
}

#[test]
fn clusters_of_long_strings() {
    let data = format!(
        "{DATA}
generate strL place = \"unit \" + string(unit)
replace place = \"\" if unit == 3
"
    );
    let calls = r#"
foreach command in "mean x" "total x y" "mean x [pw=w]" {
    quietly `command', over(g) vce(cluster place)
    display "`command' " e(N) " " e(N_clust) " " e(df_r)
    table_of table
}
"#;
    printed_for(&data, "clusters_of_long_strings", calls);
}

#[test]
fn cells_without_estimates() {
    let program = r"
program constant_first, eclass
    matrix B = (1, 2, 3)
    matrix V = I(3)
    matrix colnames B = _cons x h
    matrix colnames V = _cons x h
    matrix rownames V = _cons x h
    ereturn post B V
    ereturn local cmd custom
end
generate twice = 2 * x
program values
    quietly estimates table `0'
    table_of coef
end
";
    let calls = r"
quietly regress y i.g##i.h if !(g == 2 & h)
estimates store cells
quietly regress y x twice i.g
estimates store omitted
quietly regress y i.g#i.h if g != 1 | h
estimates store empty
quietly logit h ib2.g##c.x twice
values .
estimates store logit
quietly nbreg unit twice i.g
estimates store ancillary
quietly mean x if g != 2 | h, over(g h)
values
estimates store means
foreach models in cells omitted empty logit {
    values `models'
}
values cells omitted
values omitted cells
values empty means omitted
values ancillary logit cells
constant_first
estimates store first
values first
values first cells
values ancillary first
drop _all
values cells
values empty logit
";
    printed_for(
        &format!("{DATA}{program}"),
        "cells_without_estimates",
        calls,
    );
}

#[test]
fn names_and_order_of_rows() {
    let program = r#"
generate day = _n
quietly tsset day
program names_of
    quietly estimates table `0'
    local rows : rowfullnames r(coef)
    display `"`0' (`r(names)')"'
    foreach row of local rows {
        display "    `row'"
    }
end
"#;
    let calls = r#"
quietly regress y L.x z
estimates store one
quietly regress y F.x x L2.x i.h
estimates store two
quietly regress y iL.g i.g cL.x#c.z
estimates store lags
quietly regress y 2.g##c.x
estimates store single
quietly regress y i.g#i.h x z
estimates store Active
quietly sureg (y L.x z) (z x h)
estimates store system
quietly sureg (y z D.x) (z L.x h S2.x)
estimates store other
foreach models in "one two" "two one" "one lags single" "single lags two" "lags Active" "Active single" "system other" "other one system" {
    names_of `models'
}
foreach options in "drop(1.g)" "drop(1.g 2.g)" "keep(2.g 3.g x)" "keep(_cons i.g x x)" "keep(2.g#1.h 3.g#0.h)" "drop(1.g#0.h _cons)" {
    names_of Active single lags, `options'
}
quietly regress y 3.g#c.x
estimates store third
quietly regress y 2.g 3L.g
estimates store second
foreach models in "third lags" "lags third" "second lags" "Active third lags" "third second lags" {
    foreach options in "keep(i.g)" "keep(3.g i.g 1.g)" {
        names_of `models', `options'
    }
}
quietly sureg (y 2.g x) (z i.g)
estimates store parts
foreach options in "keep(i.g x)" "drop(i.g)" "keep(z:i.g)" {
    names_of parts third, `options'
}
quietly regress y 2.g 3.g#c.x
estimates store mixed
foreach options in "keep(i.g)" "drop(i.g)" "keep(2.g)" {
    capture estimates table mixed, `options'
    display "`options' " _rc
}
names_of lags, drop(1.g)
names_of lags, keep(2.g 3.g)
names_of Active, drop(1.g#0.h 1.g#1.h)
quietly regress y x
names_of
names_of Active .
names_of . one .
estimates restore Active
names_of . one Active
quietly regress y i.g##i.h if !(g == 2 & h)
quietly pwcompare g, post
quietly estimates table
table_of coef
"#;
    printed_for(
        &format!("{DATA}{program}"),
        "names_and_order_of_rows",
        calls,
    );
}
