//! Commands that touch a small part of the data: `expand` of a few rows among many, variables that
//! move or go one at a time, `compress`, and levels among a range of rows. What they leave alone
//! (sort marks, notes, characteristics, `e(sample)`, `c(changed)`) is printed after each step.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

const DATA: &str = r#"
clear
set obs 120
generate int i = _n
generate byte b = cond(mod(_n, 11) == 0, .a, mod(_n, 7))
generate long l = _n * 100003
generate float f = _n / 8
generate double d = cond(mod(_n, 9) == 0, .z, _n / 7)
generate str4 s = char(97 + mod(_n, 5))
generate str40 wide = "wide " * mod(_n, 4) + "é" + string(_n)
label variable s "letter"
notes d: about d
char f[mark] kept
program state
    local sorted : sortedby
    unab all : _all
    display _N " " c(k) " " c(changed) " sorted by `sorted': `all'"
    display "`: char f[mark]' `: char d[note1]' `: variable label s'"
    capture count if e(sample)
    display _rc " " r(N)
end
"#;

/// Compares the data that the case leaves and what it prints.
fn check(case: DiffCase) {
    let case = case.compare_dataset(true).compare_stdout(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{}: {err}", case.case_id));
}

#[test]
fn a_few_copies_go_to_the_end() {
    let script = format!(
        r#"{DATA}
quietly regress f i if _n > 10
sort i
state
expand 2 in 1
state
sort b i
expand 3 in 118/l
state
expand 2 if i == 50, generate(copy)
state
preserve
expand b in 20/24
state
restore
expand 2 in 7
state
quietly expand 0 in 3
quietly expand . in 3
capture expand s in 3
display _rc
capture expand 2 in 1, generate(b)
display _rc
state
forvalues k = 1/20 {{
    expand 2 in `k'
}}
state
display d[_N] " " wide[_N] " " s[_N-1] " " b[_N-2]
* @OBSERVE
"#
    );
    check(DiffCase::new("a_few_copies_go_to_the_end", script));
}

#[test]
fn variables_move_and_go_one_at_a_time() {
    let script = format!(
        r#"{DATA}
forvalues k = 1/30 {{
    quietly generate byte v`k' = `k'
}}
sort i b l
state
order v30 v7, after(v2)
state
move v3 v20
move v20 d
state
quietly generate byte new = 1, before(v5)
quietly generate byte newer = 2, after(new)
state
drop v1
drop v10-v12 v29
state
rename v8 eight
unab one : eig
display "`one' " eight[1]
capture noisily unab one : v2-new
display "`one'"
capture order v2 v3, before(v3)
display _rc
capture order v2, after(nosuch)
display _rc
state
drop b
state
order v*, sequential
state
order _all, alphabetic
order d f, last
state
foreach v of varlist v* {{
    drop `v'
}}
state
foreach v of varlist eight new newer {{
    quietly summarize `v'
    display "`v' " r(N) " " r(min) " " r(max)
}}
* @OBSERVE
"#
    );
    check(DiffCase::new("variables_move_and_go_one_at_a_time", script));
}

#[test]
fn compress_and_levels_of_a_range() {
    let script = format!(
        r#"{DATA}
generate double whole = 200 - _n
generate double holes = .
generate float half = .5 in 77
generate double edge = 100 + (_n == 120)
generate long top = 32740 + (_n == 90)
sort i
quietly compress b
quietly compress
state
foreach v of varlist _all {{
    display "`v' `: type `v''"
}}
levelsof b in 40/60
levelsof b in 40/60, missing
levelsof s in 100/l
quietly levelsof d in 9/9
display r(N) " " r(r)
levelsof l in 117/l if mod(i, 2)
quietly tabulate b in 30/50, missing matcell(few)
display r(N) " " r(r)
quietly tabulate s b in 90/110, matcell(pairs)
display r(N) " " r(r) " " r(c)
encode s in 5/9, generate(code)
levelsof code
quietly tabulate code in 1/7, generate(is)
display r(N) " " r(r)
forvalues k = 1/8 {{
    display few[`k', 1] " " cond(`k' < 6, pairs[`k', 1] + 10 * pairs[`k', 7], .)
}}
drop i l f
* @OBSERVE
"#
    );
    check(DiffCase::new("compress_and_levels_of_a_range", script));
}
