//! Loops over groups ask one variable again and again for its rows with a value. The rows must be
//! those that Stata finds, also after the data change between two passes.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

/// Compares the text of every value that `script` posts.
fn check(case_id: &str, script: String) {
    let case = DiffCase::new(case_id, script).compare_dataset(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{}: {err}", case.case_id));
}

/// 200 rows in groups of several types, with missing values, zeros and decimal fractions.
const DATA: &str = r#"clear
set obs 200
generate long id = _n
generate double y = mod(_n * 37, 101) - 40
generate byte t = mod(_n, 9) + 1
generate byte b = mod(_n * 7, 11) - 3
generate int i = (mod(_n * 7, 11) - 3) * 1000
generate long l = mod(_n * 7, 11) * 100000
generate float f = mod(_n * 7, 11) / 10
generate double d = mod(_n * 7, 11) / 10
foreach v in b i l f d {
    replace `v' = . in 5
    replace `v' = .a in 6/8
    replace `v' = .z in 200
    replace `v' = -0 in 9/10
}
generate str8 s = cond(mod(_n, 6) == 0, "", "s" + string(mod(_n * 7, 11)))
generate strL text = s
tempname out
tempfile posted
"#;

#[test]
fn values_of_every_type() {
    let script = format!(
        r#"{DATA}postfile `out' str8 (variable order) str12 value int (n both either listed) str20 (mean top) using `posted'
foreach order in asis sorted {{
    foreach v in b i l f d {{
        if "`order'" == "sorted" sort `v' id
        foreach x in 0 -3 7 0.1 float(0.1) 0.5 -3000 7000 100000 1e6 1e10 . .a .b .z -.5 "0.3 - 0.1" {{
            quietly count if `v' == `x'
            local n = r(N)
            quietly count if `v' == `x' & t > 4
            local both = r(N)
            quietly count if t == 3 & (`v' == `x' | `v' == 0.5)
            local either = r(N)
            quietly count if inlist(`v', `x', 1, 0.7, .a) & y > 0
            local listed = r(N)
            quietly summarize y if `x' == `v' & mod(id, 2)
            post `out' ("`v'") ("`order'") ("`x'") (`n') (`both') (`either') (`listed') (string(r(mean), "%12.0g")) (string(r(max), "%12.0g"))
        }}
    }}
}}
postclose `out'
use `posted', clear
* @OBSERVE
"#
    );
    check("group_loops_values_of_every_type", script);
}

#[test]
fn texts() {
    let script = format!(
        r#"{DATA}postfile `out' str8 (variable order) str12 value int (n both listed) str20 mean using `posted'
foreach order in asis sorted {{
    foreach v in s text {{
        if "`order'" == "sorted" sort s id
        foreach x in s1 s2 s10 s "" S1 "s1 " s1 s3 {{
            quietly count if `v' == "`x'"
            local n = r(N)
            quietly count if y > 0 & "`x'" == `v'
            local both = r(N)
            quietly count if inlist(`v', "`x'", "s4", "none") & t < 5
            local listed = r(N)
            quietly summarize y if `v' == "`x'" & t != 2
            post `out' ("`v'") ("`order'") ("`x'") (`n') (`both') (`listed') (string(r(mean), "%12.0g"))
        }}
    }}
}}
postclose `out'
use `posted', clear
* @OBSERVE
"#
    );
    check("group_loops_texts", script);
}

/// Every kind of change happens on its own pass, after the variable was asked for often enough.
#[test]
fn data_that_change_between_two_passes() {
    let script = format!(
        r#"{DATA}tempfile more
preserve
keep in 1/12
replace id = id + 1000
save `more'
restore
postfile `out' int (pass n both observations) str20 (mean made) using `posted'
forvalues pass = 1/30 {{
    local g = mod(`pass', 7) - 2
    if `pass' == 6 replace b = `g' in 20/25
    if `pass' == 8 sort b id
    if `pass' == 10 replace b = 4 if b == 5
    if `pass' == 12 drop if b == 1
    if `pass' == 13 drop in 3
    if `pass' == 15 generate extra = b * 2
    if `pass' == 16 drop extra
    if `pass' == 17 order y t
    if `pass' == 18 rename b renamed
    if `pass' == 18 generate b = -renamed
    if `pass' == 20 append using `more'
    if `pass' == 21 recast double b
    if `pass' == 22 mata: st_store(4, "b", 3)
    if `pass' == 23 expand 2 if b == 2
    if `pass' == 24 gsort -id
    if `pass' == 25 preserve
    if `pass' == 25 replace b = 1
    if `pass' == 27 restore
    if `pass' == 28 set obs 400
    if `pass' == 29 replace b = `g' if missing(b)
    quietly count if b == `g'
    local n = r(N)
    quietly count if b == `g' & y > 0
    local both = r(N)
    quietly summarize y if b == `g' & t > 2
    local mean = string(r(mean), "%12.0g")
    quietly generate made = y if b == `g' | b == 4
    quietly summarize made
    local made = string(r(mean), "%12.0g")
    drop made
    post `out' (`pass') (`n') (`both') (_N) ("`mean'") ("`made'")
}}
postclose `out'
use `posted', clear
* @OBSERVE
"#
    );
    check("group_loops_data_that_change_between_two_passes", script);
}

/// Commands that change the data within the rows they found, and conditions about other rows.
#[test]
fn commands_that_change_their_rows() {
    let script = format!(
        r#"{DATA}generate double z = 0
generate byte mark = 0
forvalues g = -3/7 {{
    replace z = z + y if b == `g' & t != 4
    replace mark = mark + 1 if b == `g' & y[_n - 1] > 0
    replace b = b + 1 if b == `g' & t == 2
    generate byte is`=`g' + 3' = b == `g' | t == `g'
    egen top`=`g' + 3' = max(y) if b == `g' & t > 3
}}
replace z = round(z, 1e-6)
* @OBSERVE
"#
    );
    check("group_loops_commands_that_change_their_rows", script);
}
