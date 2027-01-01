//! `byable(recall)` programs that sort, drop, add or load rows when `by` runs them: which rows
//! `mark` and `marksample` take for the later groups, which groups are still there, and the
//! temporary variable with the number of the group.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

/// The data of each case, and `note`, which keeps a line of text in the frame `notes`.
const PROGRAMS: &str = r#"
clear all
frame create notes str500 line
program note
    frame post notes (`"`0'"')
end
program fresh
    clear
    set obs 16
    generate g = ceil(_n / 4)
    generate x = _n
    sort g
end
"#;

const NOTES: &str = "
frame change notes
* @OBSERVE
";

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{}: {err}", case.case_id));
}

/// Compares the notes that `script` takes.
fn check(case_id: &str, script: &str) {
    let script = format!("{PROGRAMS}{script}{NOTES}");
    run(&DiffCase::new(case_id, script).compare_dataset(true));
}

#[test]
fn marks_follow_the_rows_of_a_group() {
    let script = r#"
program change, byable(recall)
    args what at
    local group = _byindex()
    marksample touse, novarlist
    summarize x if `touse'
    local line "`group' marks `r(N)' `r(min)' `r(max)' n1 `=_byn1()' n2 `=_byn2()' last `=_bylastcall()'"
    if `group' == `at' {
        if "`what'" == "drop second" drop if g == 2
        if "`what'" == "drop third" drop if g == 3
        if "`what'" == "drop two" drop if g < 3
        if "`what'" == "drop odd" drop if g == 2 & mod(x, 2)
        if "`what'" == "drop marked" drop if `touse'
        if "`what'" == "drop by number" drop if `_byindex' == _byindex()
        if "`what'" == "drop first row" drop in 1
        if "`what'" == "drop last row" drop in l
        if "`what'" == "falling" gsort -x
        if "`what'" == "shuffle" {
            generate double u = mod(x * 5, 13)
            sort u
        }
        if "`what'" == "shuffle and drop" {
            generate double u = mod(x * 7, 17)
            sort u
            drop in 3/6
        }
        if "`what'" == "add" {
            set obs `=_N + 2'
            replace g = 2 if missing(g)
            replace x = 100 + _n if missing(x)
        }
        if "`what'" == "relabel" replace g = 5 - g
        if "`what'" == "expand" expand 2
        if "`what'" == "append" append using base
        if "`what'" == "sort again" sort g x
        if "`what'" == "preserve" {
            preserve
            drop if g > 1
        }
        if "`what'" == "keep x" keep x
        if "`what'" == "load" use base, clear
        if "`what'" == "collapse" collapse x, by(g)
        if "`what'" == "empty" drop _all
        if "`what'" == "drop g" drop g
        if "`what'" == "rename g" rename g h
        if "`what'" == "new g" {
            drop g
            generate str2 g = "ab"
        }
        if "`what'" == "own numbers" replace `_byindex' = 5 - `_byindex'
        if "`what'" == "numbers as doubles" {
            recast double `_byindex'
            replace `_byindex' = `_byindex' + .5 if x == 9
        }
        if "`what'" == "missing numbers" replace `_byindex' = .a if x > 13
    }
    marksample after, novarlist
    summarize x if `after'
    note `line' then `r(N)' `r(min)' `r(max)' of `=_N'
end
fresh
save base, replace
foreach what in "nothing" "drop second" "drop third" "drop two" "drop odd" "drop marked" "drop by number" "drop first row" "drop last row" "falling" "shuffle" "shuffle and drop" "add" "relabel" "expand" "append" "sort again" "preserve" "keep x" "load" "collapse" "empty" "drop g" "rename g" "new g" "own numbers" "numbers as doubles" "missing numbers" {
    forvalues at = 1/3 {
        fresh
        capture by g: change "`what'" `at'
        local rc = _rc
        capture summarize x
        note `what' `at': rc `rc' N `=_N' sum `r(sum)' sorted `: sortedby' k `c(k)'
    }
}
"#;
    check("by_programs_marks_follow_the_rows", script);
}

#[test]
fn the_temporary_variable_of_a_by_call() {
    let script = r#"
program inner
    note inner by `=_by()' index `=_byindex()' last `=_bylastcall()' name <`_byindex'>
    marksample touse, novarlist
    count if `touse'
    note inner marks `r(N)'
end
program peek, byable(recall)
    tempvar a
    tempname b
    note `_byindex' `a' `b' by `_byvars' <`_byrc0'>
    capture confirm variable `_byindex'
    note confirm `=_rc'
    if "`_byindex'" != "" {
        local type : type `_byindex'
        local format : format `_byindex'
        local label : variable label `_byindex'
        summarize `_byindex'
        note `type' `format' <`label'> `r(min)' `r(max)' `r(sum)'
    }
    unab all : _all
    note `all' sorted `: sortedby' k `c(k)' changed `c(changed)'
    inner
end
program once, byable(onecall)
    tempvar a
    note once <`_byindex'> `a' k `c(k)'
end
program lists, byable(recall)
    syntax [varlist] [if] [in]
    marksample touse
    count if `touse'
    note `varlist' marks `r(N)' n1 `=_byn1()' n2 `=_byn2()'
end
program outer, byable(recall)
    marksample touse, novarlist
    note outer `=_byindex()' `_byindex'
    by g: lists x
    count if `touse'
    note outer marks `r(N)'
end
program saves, byable(recall)
    if _byindex() == 1 save inside, replace
end
fresh
save base, replace
by g: peek
note after k `c(k)' changed `c(changed)' sorted `: sortedby'
peek
tempvar next
note `next'
by g: once
by g: lists
by g: lists x if x > 5
by g: lists _all
capture by g: lists in 3/7
note in `=_rc'
replace g = . in 1/2
sort g
by g: lists x if x > 5
fresh
by g: outer
by g: saves
describe using inside, varlist
note saved `r(k)' `r(varlist)'
clear
set obs 0
generate g = 1
capture by g: peek
note empty `=_rc' k `c(k)'
"#;
    check("by_programs_temporary_variable", script);
}

#[test]
fn marks_without_the_temporary_variable() {
    let script = r#"
program change, byable(recall, noheader)
    args what
    if "`what'" == "keep x g" keep x g
    if "`what'" == "drop it" drop `_byindex'
    if "`what'" == "rename it" rename `_byindex' number
    if "`what'" == "preserve, keep" {
        preserve
        keep x g
    }
    if "`what'" == "preserve, clear" {
        preserve
        clear
        set obs 5
    }
    if "`what'" == "preserve, drop all" {
        preserve
        drop _all
    }
    if "`what'" == "preserve, no rows" {
        preserve
        keep if x > 100
    }
    if "`what'" == "preserve, other rows" {
        preserve
        drop if g != _byindex()
    }
    if "`what'" == "some variables in a frame" {
        tempname f
        frame put x g, into(`f')
        frame change `f'
    }
    if "`what'" == "copy of the frame" {
        tempname f
        frame copy default `f'
        frame change `f'
        drop in 1
    }
    local line `=_byindex()'
    capture marksample a, novarlist
    local line `line' marksample `=_rc'
    capture count if `a'
    local line `line' `r(N)'
    capture marksample b, novarlist noby
    local line `line' noby `=_rc'
    tempvar c d
    capture mark `c'
    local line `line' mark `=_rc'
    capture mark `d' if absent == 1
    local line `line' bad `=_rc'
    note `line'
    frame change default
end
foreach what in "nothing" "keep x g" "drop it" "rename it" "preserve, keep" "preserve, clear" "preserve, drop all" "preserve, no rows" "preserve, other rows" "some variables in a frame" "copy of the frame" {
    foreach option in "" ", rc0" {
        fresh
        capture by g`option': change "`what'"
        note `what'`option': rc `=_rc' N `=_N' k `c(k)'
    }
}
program fails, byable(recall)
    note `=_byindex()' of `=_N'
    if _byindex() == 2 error 459
end
foreach option in "" ", rc0" {
    fresh
    capture by g`option': fails
    note fails`option': rc `=_rc' N `=_N' k `c(k)'
}
"#;
    check("by_programs_without_the_temporary_variable", script);
}

#[test]
fn headers_of_groups_that_moved() {
    let script = format!(
        r#"{PROGRAMS}
program show, byable(recall)
    args what
    if "`what'" == "falling" quietly gsort -x
    if "`what'" == "new values" quietly replace g = 10 * x
    display "program " _byindex() " of " _N
end
quietly fresh
foreach what in "falling" "new values" {{
    quietly fresh
    by g: show "`what'"
}}
"#
    );
    run(&DiffCase::new("by_programs_headers", script).compare_stdout(true));
}

#[test]
fn headers_show_values_as_list_does() {
    let script = r#"
clear all
program show, byable(recall)
    display "rows " _N
end
quietly set obs 6
quietly generate g = ceil(_n / 2)
quietly generate byte labelled = mod(_n, 3)
label define names 0 "none" 1 "one of them" 2 "a (third) word"
label values labelled names
quietly generate day = 21000 + g
format day %td
quietly generate half = g / 3
quietly generate double third = g / 3
quietly generate money = 1000000 * g / 7
format money %12.2fc
quietly generate str text = "text " + string(g) + " "
quietly replace text = "" in 1/2
quietly generate gap = cond(g == 1, ., cond(g == 2, .b, 3))
label variable gap "A label"
quietly generate long big = 1234567890 + g
quietly generate long name = g
quietly generate strL long_text = "x" * 90
quietly generate this_is_a_very_long_name_of_it = g
foreach by in "g" "labelled" "day" "half" "third" "money" "text" "gap" "big" "long_text" "g labelled" "text day half third money gap big labelled this_is_a_very_long_name_of_it" {
    bysort `by': show
}
foreach width in 40 63 80 100 {
    set linesize `width'
    by g, sort: show
    by g: count
}
quietly by g: show
by g (labelled), sort: show
by g, rc0: show
"#;
    run(&DiffCase::new("by_headers", script).compare_stdout(true));
}

#[test]
fn temporary_variables_in_other_frames() {
    let script = r#"
program copied
    tempvar t
    generate `t' = 1
    frame copy default other
end
program copy_and_change
    tempvar t
    generate `t' = 1
    frame copy default other
    frame change other
end
program inside
    frame other {
        tempvar t
        generate `t' = 1
    }
end
program temporary
    tempvar t
    generate `t' = 1
    tempname f
    frame copy default `f'
    frame change `f'
end
program renamed
    tempvar t
    generate `t' = 1
    frame rename default other
end
program callee
    inner_copy
    unab all : _all
    global lines "$lines | after the callee `all'"
end
program inner_copy
    tempvar t
    generate `t' = 1
    frame copy default other
    frame change other
end
program preserved
    tempvar t
    generate `t' = 1
    frame copy default other
    preserve
    drop x
end
foreach what in copied copy_and_change inside temporary renamed callee preserved {
    frames reset
    fresh
    if "`what'" == "inside" frame copy default other
    capture `what'
    local rc = _rc
    local frame `c(frame)'
    unab all : _all
    local line `what' `rc' in `frame': `all'
    frame dir
    foreach f in `r(frames)' {
        capture frame `f': unab all : _all
        local line `line' `f' `=_rc' `all'
    }
    global lines "$lines | `line'"
}
"#;
    // `frames reset` also drops the notes, so the lines are kept in a global.
    let end = r#"
frame create results strL line
frame results {
    set obs 1
    replace line = `"$lines"'
}
frame change results
* @OBSERVE
"#;
    let script = format!("{PROGRAMS}{script}{end}");
    run(&DiffCase::new("temporary_variables_in_frames", script).compare_dataset(true));
}

/// Black-box Stata 19.5: `by` goes on after r(2000) and r(2001), also without `rc0`, and stops at
/// r(1), also with it.
#[test]
fn groups_without_observations() {
    let script = r#"
program recall, byable(recall) rclass
    args code
    global seen "$seen `=_byindex()'"
    return scalar here = _byindex()
    if _byindex() == 2 error `code'
end
program once, byable(onecall) rclass
    args code
    global seen "$seen o"
    return scalar here = 9
    error `code'
end
program inside, byable(recall)
    args code
    global seen "$seen `=_byindex()'"
    if _byindex() == 2 error `code'
    global seen "$seen end"
end
program outside, byable(onecall)
    args code
    global seen "$seen ["
    by g: inside `code'
    global seen "$seen ]"
end
program sorts, byable(recall) sortpreserve
    args code
    global seen "$seen `=_byindex()'"
    gsort -x
    if _byindex() == 2 error `code'
end
program fits, byable(recall) eclass
    syntax [varlist] [if] [in]
    marksample touse
    global seen "$seen `=_byindex()'"
    regress `varlist' if `touse'
end
program drops, byable(recall)
    global seen "$seen `=_byindex()'"
    if _byindex() == 2 {
        drop if g > 1
        error 2000
    }
end
fresh
foreach code in 1 198 1999 2000 2001 2002 {
    foreach options in "" ", rc0" {
        foreach what in recall once outside sorts {
            global seen
            quietly count
            capture by g`options': `what' `code'
            note `what' `code'`options': `=_rc' seen $seen here `r(here)' sorted `: sortedby'
        }
    }
}
generate y = cond(g == 2, ., x^2)
replace y = . if g == 3 & x > 9
global seen
capture by g: fits y x
note fits `=_rc' seen $seen N `e(N)' in `e(cmd)'
count if e(sample)
note sample `r(N)'
foreach options in "" ", rc0" {
    fresh
    global seen
    capture by g`options': drops
    note drops`options' `=_rc' seen $seen N `=_N'
}
"#;
    check("by_programs_groups_without_observations", script);
}

/// The messages of such groups, which `quietly` and `capture` hide.
#[test]
fn messages_of_groups_without_observations() {
    let script = r#"
clear all
program stops, byable(recall)
    display "group " _byindex()
    if _byindex() == 2 error `1'
end
program once, byable(onecall)
    error `1'
end
program fits, byable(recall)
    syntax [varlist] [if] [in]
    marksample touse
    regress `varlist' if `touse'
end
quietly set obs 9
quietly generate g = ceil(_n / 3)
quietly generate x = _n
quietly generate y = cond(g == 2, ., x^2)
sort g
by g: stops 2000
by g: stops 2001
by g, rc0: stops 2000
by g, rc0: stops 2001
by g: once 2000
by g: once 2001
quietly replace y = .
by g: fits y x
by g, rc0: fits y x
by g: regress y x
by g, rc0: regress y x
quietly by g: stops 2000
capture by g: stops 2000
capture noisily by g: stops 2001
"#;
    run(&DiffCase::new("by_programs_messages_without_observations", script).compare_stdout(true));
}

/// Black-box Stata 19.5: what an `rclass` program has returned is in `r()` also when it ends with
/// an error; the results of the commands inside are not.
#[test]
fn results_of_programs_that_end_with_an_error() {
    let script = r#"
program returns, rclass
    return scalar before = 1
    return local text "some text"
    matrix A = (1, 2)
    return matrix A = A
    quietly summarize x
    return scalar mean = r(mean)
    error `1'
    return scalar after = 1
end
program plain
    quietly summarize x
    error `1'
end
program parses, rclass
    syntax anything
    return scalar before = 2
    error `anything'
end
program exits, rclass
    return scalar before = 3
    exit `1'
end
program nothing, rclass
    quietly summarize x
    error `1'
end
program outer, rclass
    return scalar outer = 5
    returns `1'
end
program captures, rclass
    return scalar outer = 5
    capture returns `1'
    return scalar code = _rc
    return scalar seen = r(before)
end
program strings, sclass
    sreturn local word "kept"
    error `1'
end
fresh
foreach what in returns plain parses exits nothing outer captures strings {
    foreach code in 2000 198 1 0 {
        sreturn clear
        quietly count
        capture `what' `code'
        local rc = _rc
        local columns
        capture local columns = colsof(r(A))
        note `what' `code': `rc' before <`r(before)'> text <`r(text)'> mean <`r(mean)'> N <`r(N)'> outer <`r(outer)'> code <`r(code)'> seen <`r(seen)'> after <`r(after)'> columns <`columns'> word <`s(word)'>
    }
}
foreach code in .4 .5 1.5 2000.9 -.5 -5 . .a 99999 100000 100001 3e9 "198 199" "198, x" "198 if 1" nosuch _pi {
    capture error `code'
    note error `code': `=_rc'
}
capture error
note error without a code `=_rc'
quietly count
capture returns
note without a code `=_rc' <`r(before)'> <`r(N)'>
quietly count
capture parses
note without an argument `=_rc' <`r(before)'> <`r(N)'>
"#;
    check("programs_that_end_with_an_error", script);
}
