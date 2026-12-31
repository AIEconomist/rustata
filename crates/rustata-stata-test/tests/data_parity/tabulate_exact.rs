//! `tabulate, exact` and `tabi, exact` of tables larger than 2 x 2, against StataNow/SE 19.5.

use crate::tabulate_summarize::printed_for;

const DATA: &str = r#"clear
set seed 4
set obs 90
generate row = 1 + floor(5 * runiform())
generate col = 1 + floor(4 * runiform()^1.5)
generate few = 1 + mod(_n, 2)
"#;

#[test]
fn exact_tests_of_larger_tables() {
    let calls = r#"
quietly tabulate row col, exact
display r(N) " " r(r) " " r(c) " " %8.6f r(p_exact)
quietly tabulate few col, exact(2) chi2
display %8.6f r(p_exact) " " %8.6f r(p)
quietly tabulate row col if row < 3 & col < 3, exact
display %8.6f r(p_exact) " " %8.6f r(p1_exact)
quietly tabi 11 7 7 \ 9 6 5 \ 5 7 10 \ 9 4 3 \ 11 7 6, exact
display %8.6f r(p_exact)
quietly tabi 3 0 0 2 \ 0 0 0 0 \ 1 0 4 1, exact
display %8.6f r(p_exact)
quietly tabulate row col, exact(0)
display r(p_exact)
capture tabulate row col, exact(1001)
display _rc
capture tabulate row col, exact(x)
display _rc
"#;
    printed_for(DATA, "tabulate_exact_larger_tables", calls);
}
