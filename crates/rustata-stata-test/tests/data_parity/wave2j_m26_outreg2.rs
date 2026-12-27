//! `outreg2` under `by`, with `sum()`, and `sortvar()`, `label` and `intreg` in `onecol` tables
//! against StataNow 19.5.
//!
//! Live runs take `outreg2` from `~/ado/plus`, or from the `ado/plus` folder named in
//! `RUSTATA_REFERENCE_PLUS_DIR`.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

/// Cars; `tbl NAME PREFIX OPTIONS` runs `PREFIX outreg2 using NAME, OPTIONS` and prints its table
/// with `|` for the tabs, `show NAME` prints a table again.
const CARS: &str = r#"
set linesize 255
set obs 60
gen weight = 2000 + mod(_n * 37, 23) * 100
gen length = 150 + mod(_n * 11, 17) * 5
gen mpg = 45 - weight / 150 + mod(_n * 7, 5) - 2 + (length - 190) / 40
gen byte foreign = mpg + mod(_n, 7) > 26
gen class = cond(mod(_n, 3), mod(_n, 3) / 4, .b)
gen str6 size = cond(weight > 3500, "", cond(weight > 2600, "mid x", "small"))
label variable weight "Weight (lbs.)"
label variable mpg "Mileage"
label variable foreign "Car origin"
program show
    file open f using `1'.txt, read text
    file read f line
    while r(eof) == 0 {
        display subinstr(`"`line'"', char(9), "|", .)
        file read f line
    }
    file close f
end
program tbl
    gettoken name 0 : 0
    gettoken prefix 0 : 0
    capture `prefix' outreg2 using `name', `0'
    display `"`name' `prefix' `0': "' _rc
    capture confirm file `name'.txt
    if (_rc == 0) show `name'
end
"#;

/// Both engines must print the same for `calls`, which run in a program after `CARS`.
fn outreg2(id: &str, calls: &str) {
    let show = format!("{CARS}\nprogram calls\n{calls}\nend\n");
    let case = DiffCase::new(
        format!("wave2j_m26_{id}"),
        "run show.do\ncalls\n* @OBSERVE\n",
    )
    .with_input_file("show.do", show.into_bytes())
    .with_reference_ssc_packages(["outreg2", "estout"])
    .compare_stdout(true);
    let case = match std::env::var_os("RUSTATA_REFERENCE_PLUS_DIR") {
        Some(dir) => case.with_reference_plus_dir(dir),
        None => case,
    };
    run_case_from_env(&case, &GoldenStore::workspace_default()).unwrap_or_else(|err| {
        panic!(
            "{}: Stata and Rustata must print the same: {err}",
            case.case_id
        )
    });
}

/// Every group has a column of its own, titled by the values of the `by` variables.
#[test]
fn by_groups() {
    let calls = r#"
quietly regress mpg weight length
estimates store m1
tbl a1 "bysort foreign:" replace
tbl a2 "bysort foreign class:" replace label sideway cttop(T)
tbl a3 "bysort size:" replace ctitle(A) addtext(FE, yes) e(rmse)
tbl a4 "bysort class (mpg):" replace onecol keep(weight) nocons
tbl a1 "by foreign:" append
display e(cmdline) " " e(N)
capture bysort size: outreg2 [m1] using a5, replace
show a5
quietly heckman mpg weight, select(foreign = length) twostep
tbl a6 "bysort size:" replace
tbl a7 "bysort foreign:" replace drop(weight)
quietly regress mpg i.foreign weight
tbl a9 "bysort foreign:" replace onecol e(all)
capture bysort foreign: outreg2 using a6
display _rc
show a6
* every group has its own rows and the same order of e(all), which changes once per call
quietly regress mpg weight length
gen pay = 3 * weight
quietly regress pay length
tbl b1 "bysort class (weight length):" replace addstat(R, 3) adec(3) e(all)
quietly regress mpg weight length
tbl b2 "bysort foreign (weight length):" replace sum(log) keep(mpg) addstat(W, weight)
tbl b3 "" replace e(all)
* r() is gone before the first group, so that the old table stays
quietly summarize mpg
tbl b2 "bysort foreign (weight length):" replace addstat(M, r(mean))
* the condition is read on the whole dataset, and once more on the group
gen order = _n
foreach when in "_n <= 40" "weight > weight[1]" `"size != "_N""' {
    capture bysort foreign (order): outreg2 using b4-_N if `when', replace sum(log) keep(mpg)
    show b4-_N
}
ereturn clear
tbl a8 "bysort size:" replace
"#;
    outreg2("by_groups", calls);
}

/// The options of a table of summary statistics.
#[test]
fn summary_options() {
    let calls = r#"
quietly regress weight foreign
local n 0
foreach o in "addtext(FE, yes) addstat(F, 3, R, e(rmse))" "e(rmse r2) cttop(T)" "addtext(FE) addstat(F, 3)" ///
    "sideway noparen nodepvar" "alpha(.01) 2aster tdec(2)" "symbol(a)" ///
    "adec(2)" "addstat(R, e(none))" "stats(N mean)" {
    local ++n
    tbl c`n' "quietly" replace sum(log) keep(mpg length class) `o'
}
tbl d1 "quietly bysort size:" replace sum(log) keep(mpg)
tbl d2 "quietly bysort class foreign:" replace sum(detail) keep(mpg) eqkeep(mean p50) cttop(T)
* a value with a comma falls apart into a label and a value
foreach o in "addstat(F, 1234.5) adec(2)" "addstat(Inc, 1500, Half, 0.5) adec(2)" "addstat(Inc, 1500, Half, 0.5)" {
    capture outreg2 using d3, replace sum(log) keep(mpg) `o'
    display _rc
}
show d3
foreach group in foreign !foreign {
    capture bysort foreign: outreg2 using d4 if `group', replace sum(log) keep(mpg)
    display _rc
}
show d4
foreach w in "aw=length - 150" "fw=foreign + 1" "iw=length / 100" "pw=length" {
    quietly regress mpg weight [`w']
    tbl d5 "quietly" replace sum(log) keep(mpg length)
    tbl d6 "quietly bysort foreign:" replace sum(detail) keep(mpg) dec(3) eqdrop(min max p1 p5)
}
quietly regress mpg weight [fw=foreign]
capture outreg2 using d5 if !foreign, replace sum(log)
display _rc
* one observation, weights that sum to 1, negative and fractional weights
gen double w = .05
gen byte one = 1
quietly regress mpg weight [iw=w]
sort weight length
foreach rows in 1/1 1/10 1/20 1/45 {
    capture outreg2 using d7 in `rows', replace sum(log) keep(mpg one)
    show d7
}
replace w = cond(_n < 4, -2, 2)
foreach kind in aw fw {
    quietly regress mpg weight [`kind'=w] if w > 0
    capture outreg2 using d8, replace sum(log)
    display _rc
}
replace w = 1.5 if w < 0
capture outreg2 using d8, replace sum(log)
display _rc
"#;
    outreg2("summary_options", calls);
}

/// `sortvar()` sorts within each equation, a table of one line per row loses the labels of variables
/// that only earlier results have, and `intreg` has one title.
#[test]
fn onecol_tables() {
    let calls = r#"
quietly heckman mpg weight length, select(foreign = length weight) twostep
estimates store h
tbl g1 "" replace sideway onecol sortvar(length)
tbl g2 "" replace sideway onecol stats(coef se tstat) sortvar(Constant length mpg) label
tbl g3 "" replace onecol stats(coef) label
quietly truncreg mpg length, ll(15)
tbl g1 "" append sideway onecol sortvar(length)
tbl g2 "" append sideway onecol stats(coef se tstat) label
tbl g3 "" append onecol stats(coef) label sortvar(length)
quietly regress mpg foreign
tbl g2 "" append sideway onecol stats(coef se tstat) label
quietly regress mpg weight length
tbl g8 "" replace sideway onecol
quietly truncreg mpg weight length, ll(15)
tbl g8 "" append sideway onecol sortvar(length)
quietly tobit mpg length weight, ll(15)
tbl g9 "" replace eqkeep(mpg)
tbl g9 "" append eqkeep(mpg) sortvar(weight)
gen high = mpg + 3 if _n > 4
quietly intreg mpg high weight
estimates store i
tbl g4 "" replace onecol
tbl g5 "" replace onecol sideway
tbl g6 "" replace
capture outreg2 [i h] using g7, replace onecol label
show g7
"#;
    outreg2("onecol", calls);
}
