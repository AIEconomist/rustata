//! `tabulate, sort`: the most frequent value first, in the table and in all that it leaves, against
//! StataNow/SE 19.5.

use crate::tabulate_summarize::printed_for;

const DATA: &str = r#"clear
set obs 40
generate g = cond(_n < 4, 3, cond(_n < 14, 1, cond(_n < 24, 2, cond(_n < 27, 7, cond(_n < 30, .a, cond(_n < 37, ., .b))))))
generate str3 text = cond(mod(_n, 5) < 2, "b", cond(mod(_n, 5) == 2, "a", "c"))
replace text = "" in 5
generate strL long_text = text
generate h = 1 + mod(_n, 2)
generate k = 1 + mod(_n, 3)
generate x = _n
generate few = cond(_n <= 2, 1, cond(_n <= 3, 2, cond(_n <= 5, 3, .)))
generate double near = cond(_n == 1, 1, cond(_n == 2, 0, cond(_n == 3, 1 + 1e-9, cond(_n == 4, .5, .5 + 1e-12))))
generate double tenths = 0.1 * (1 + mod(_n * 11, 7))
generate long many = 1234567
generate double roots = sqrt(1 + mod(_n * 7, 101)) / 3
generate wide = 1 + mod(_n * 5 + _n * _n, 11)
label define groups 1 "one" 2 "two" 3 "three"
label values g groups
"#;

#[test]
fn sorted_tables() {
    let calls = r#"
tabulate g, sort
tabulate g, sort missing
tabulate g, sort nolabel
tabulate text, sort
tabulate long_text, sort missing
tabulate g [fw=x], sort
tabulate g [aw=x], sort
tabulate g [iw=tenths], sort
tabulate few [iw=near], sort
tabulate few [aw=near], sort
tabulate g if x > 999, sort
tabulate g in 1/16, sort
tabulate g [fw=many], sort
tab1 g k text, sort
"#;
    printed_for(DATA, "tabulate_sort_tables", calls);
}

/// `matcell()`, `matrow()` and `generate()` follow the table. Frequencies are compared bit by bit.
#[test]
fn sorted_results() {
    let calls = r#"
foreach call in "g, missing" "k [aw=tenths]," "k [iw=tenths]," "wide [aw=roots]," "wide [iw=roots]," "few [aw=near]," "h if x > 7," {
    foreach sort in "" sort {
        display "`call' `sort'"
        quietly tabulate `call' matcell(F) matrow(R) `sort'
        forvalues i = 1/`= rowsof(F)' {
            display %21x F[`i', 1] " " R[`i', 1]
        }
        display r(N) " " r(r)
    }
}
quietly tabulate g, generate(d) sort missing
foreach name of varlist d1-d7 {
    display "`: variable label `name'' `: format `name'' `: type `name''"
}
list g d1-d7 in 1/40, noobs
"#;
    printed_for(DATA, "tabulate_sort_results", calls);
}

#[test]
fn refused_sorts() {
    let calls = r#"
foreach call in "g h, sort" "g, sort sort" "g, SORT" "g, so" "g, sort(1)" "g, sort nosuch" "g, sort summarize(x)" "g h, sort summarize(x)" {
    capture tabulate `call'
    display "`call': " _rc
}
tab2 g h k, sort
display _rc
"#;
    printed_for(DATA, "tabulate_sort_refused", calls);
}

/// An empty table leaves the matrices alone.
#[test]
fn empty_tables() {
    let calls = r#"
matrix F = (7, 8)
matrix R = (9, 10)
foreach call in "g" "g h" {
    quietly summarize x
    tabulate `call' if x > 999, matcell(F) matrow(R)
    display r(N) " " r(r) " " r(mean)
    display F[1, 2] " " R[1, 2]
}
tabulate g if x > 999, nofreq
tabulate g h if x > 999, nofreq
tab2 g h if x > 999
"#;
    printed_for(DATA, "tabulate_sort_empty", calls);
}
