//! Differential coverage for control flow and scripting: brace blocks (`foreach`,
//! `forvalues`, `while`, `if`/`else if`/`else`, `quietly`/`capture`/`noisily` blocks), `continue`
//! and `continue, break`, nested scripts (`do`/`run`/`include`, `args`, `exit`), `preserve` /
//! `restore` frame semantics, `tempvar`/`tempname`/`tempfile`, `cd`/`mkdir`/`erase`/`rm`, `file`
//! I/O, extended macro functions, macro number formatting, and `display` directives.
//!
//! Every input (`.do` sub-scripts, the labeled `.dta`) is generated at test time. Error cases run
//! inside `capture do` sub-scripts or `capture`d programs; `capture`-prefixed loops themselves are
//! deliberately not compared.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use rustata_kernel::dataset::{
    ColumnData, PackedDouble, PackedLong, StataDataset, StataVariable, write_dta,
};
use rustata_stata_test::{
    DiffCase, DifferentialEngine, GoldenStore, RustataEngine, run_case_from_env, scalar_key,
};

use crate::common::{counted, script_scalars};

fn store() -> GoldenStore {
    GoldenStore::workspace_default()
}

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &store()).unwrap_or_else(|err| {
        panic!(
            "{}: Stata/SE 19.5 and Rustata must agree: {err}",
            case.case_id
        )
    });
}

/// Scalar case that requires every scalar the script assigns: `count` of them.
#[track_caller]
fn scalar_case(case_id: &str, count: usize, script: &str) -> DiffCase {
    DiffCase::new(case_id, script).require_scalars(counted(count, script_scalars(script)))
}

fn input(case: DiffCase, files: &[(&str, &str)]) -> DiffCase {
    files.iter().fold(case, |case, (name, body)| {
        case.with_input_file(*name, body.as_bytes().to_vec())
    })
}

// ===========================================================================
// Loops
// ===========================================================================

#[test]
fn foreach_all_list_forms_with_per_iteration_expansion() {
    let script = r#"clear all
set obs 2
gen alpha = 1
gen beta = 2
gen gamma3 = 3
gen gamma4 = 4
local out ""
foreach x in a "b c" `"d "e""' f {
    local out `"`out'|`x'"'
}
scalar s_in = `"`out'"'
local lst "p q r"
local out ""
foreach x of local lst {
    local out "`out'`x'"
}
scalar s_local = "`out'"
global gl "g1 g2"
local out ""
foreach x of global gl {
    local out "`out'[`x']"
}
scalar s_global = "`out'"
local out ""
foreach v of varlist alp gamma* beta-gamma3 {
    local out "`out' `v'"
}
scalar s_varlist = "`out'"
local out ""
foreach v of newlist n1 n2 {
    gen `v' = 7
    local out "`out' `v'"
}
scalar s_newlist = "`out'"
scalar k_after_newlist = c(k)
local out ""
foreach n of numlist 1/3 10(5)20 30 28 to 24 7 9 : 13 3/1 0(0.1)0.3 {
    local out "`out' `n'"
}
scalar s_numlist = "`out'"
local out ""
foreach n of numlist 0.123456789012345678 0.3(-0.1)0 12345678901234567 1e-7 1e20 0(0.7)2.2 {
    local out "`out' `n'"
}
scalar s_numlist_fmt = "`out'"
local grow "a b"
local out ""
local added 0
foreach x of local grow {
    local out "`out'`x'"
    if `added' == 0 {
        local grow "`grow' c"
        local added 1
    }
}
scalar s_lazy = "`out'"
local x "pre"
foreach x in u v {
}
scalar s_cleared = "`x'"
local out ""
foreach a in 1 2 {
    foreach b in x y {
        local out "`out' `a'`b'"
    }
}
scalar s_nested = "`out'"
local out ""
foreach x in {
    local out "never"
}
scalar s_empty = "[`out']"
* @OBSERVE
"#;
    run(&scalar_case("control_flow_foreach_list_forms", 12, script).compare_dataset(true));
}

#[test]
fn forvalues_range_forms_without_tolerance() {
    let script = r#"clear all
local out ""
forvalues i = 1/4 {
    local out "`out' `i'"
}
scalar s_slash = "`out'"
local out ""
forvalues i = 10(-3)1 {
    local out "`out' `i'"
}
scalar s_down = "`out'"
local out ""
forvalues i = 2 4 : 10 {
    local out "`out' `i'"
}
scalar s_colon = "`out'"
local out ""
forvalues i = 5 4 to 1 {
    local out "`out' `i'"
}
scalar s_to = "`out'"
local out ""
forvalues i = 0(0.1)0.3 {
    local out "`out' `i'"
}
scalar s_frac = "`out'"
local out ""
forvalues i = 1(0.3)2.5 {
    local out "`out' `i'"
}
scalar s_frac2 = "`out'"
local out ""
forvalues i = 0.3(-0.1)0 {
    local out "`out' `i'"
}
scalar s_fracdown = "`out'"
local out "none"
forvalues i = 5/1 {
    local out "ran"
}
scalar s_emptyrange = "`out'"
local i "pre"
forvalues i = 1/2 {
}
scalar s_cleared = "`i'"
local out ""
forvalues i = 1(0.1)1.3 {
    local out "`out' `i'"
}
scalar s_accum = "`out'"
local out ""
forvalues i = 0.1(0.2)0.9 {
    local out "`out' `i'"
}
scalar s_accum2 = "`out'"
local out ""
forvalues i = 0(0.7)2.2 {
    local out "`out' `i'"
}
scalar s_accum3 = "`out'"
local out ""
forvalues i = 0.123456789012345678(1)1 {
    local out "`out' `i'"
}
scalar s_digits = "`out'"
local out ""
forvalues i = 1e-7(1e-7)3e-7 {
    local out "`out' `i'"
}
scalar s_tiny = "`out'"
local out ""
forvalues i = 999999999999999(1)1000000000000001 {
    local out "`out' `i'"
}
scalar s_big = "`out'"
local lo 2
local hi 4
local out ""
forvalues i = `lo'/`hi' {
    local out "`out'`i'"
}
scalar s_macro_range = "`out'"
* @OBSERVE
"#;
    run(&scalar_case(
        "control_flow_forvalues_range_forms",
        16,
        script,
    ));
}

#[test]
fn while_continue_break_and_nested_loops() {
    let script = r#"clear all
local n = 0
local out ""
while `n' < 5 {
    local ++n
    if `n' == 2 continue
    local out "`out'`n'"
}
scalar s_while = "`out'"
scalar n_final = `n'
local out ""
forvalues i = 1/3 {
    forvalues j = 1/3 {
        if `j' == 2 continue
        local out "`out' `i'`j'"
    }
}
scalar s_nested_continue = "`out'"
local out ""
foreach i in 1 2 3 {
    foreach j in 1 2 3 {
        if `j' == 3 {
            continue, break
        }
        local out "`out' `i'`j'"
    }
    if `i' == 2 continue, break
}
scalar s_nested_break = "`out'"
local k = 0
while 1 {
    local k = `k' + 1
    if `k' >= 4 continue, break
}
scalar k_break = `k'
local m 10
while `m' > 0 {
    local m = `m' - 3
}
scalar m_final = `m'
local count 0
forvalues i = 1/3 {
    local j = 0
    while `j' < `i' {
        local ++j
        local ++count
    }
}
scalar count_tri = `count'
* @OBSERVE
"#;
    run(&scalar_case("control_flow_while_continue_break", 7, script));
}

// ===========================================================================
// if / else
// ===========================================================================

#[test]
fn if_else_chains_single_line_and_session_flag() {
    let script = r#"clear all
local c ""
forvalues k = 1/4 {
    if `k' == 1 {
        local c "`c'A"
    }
    else if `k' == 2 {
        local c "`c'B"
    }
    else if `k' == 3 local c "`c'C"
    else {
        local c "`c'D"
    }
}
scalar s_chain = "`c'"
global r_et "init"
if 1 global r_et "if"
else global r_et "else"
scalar s_single_true = "$r_et"
global r_ef "init"
if 0 global r_ef "if"
else global r_ef "else"
scalar s_single_false = "$r_ef"
global r_between "init"
if 1 global r_between "if"
local unrelated 1
else global r_between "else"
scalar s_between = "$r_between"
local r "init"
if 1 {
    if 0 {
        local r "inner"
    }
}
else {
    local r "outer-else"
}
scalar s_nested_flag = "`r'"
local s "x"
if "`s'" == "x" & 2 > 1 {
    local s "matched"
}
scalar s_string_cond = "`s'"
local miss "no"
if . {
    local miss "missing-true"
}
scalar s_missing_true = "`miss'"
local z "no"
if !missing(.) local z "yes"
else if 1 + 1 == 2 local z "else-if"
scalar s_else_if_line = "`z'"
clear
set obs 3
gen v = _n + 10
if v == 11 scalar s_ifvar = 1
* @OBSERVE
"#;
    run(&scalar_case("control_flow_if_else_chains", 8, script));
}

// ===========================================================================
// Prefix blocks and display (stdout)
// ===========================================================================

#[test]
fn quietly_capture_noisily_blocks_and_display_directives_stdout() {
    let script = r#"display "start"
quietly {
    display "q-hidden"
    noisily display "q-noisy"
}
capture {
    display "cap-hidden"
    error 7
}
display "rc=" _rc
noisily capture display "nc-hidden"
capture noisily display "cn-shown"
quietly noisily display "qn-shown"
noisily quietly display "nq-hidden"
quietly display "qd-hidden"
forvalues i = 1/2 {
    quietly display "loop-hidden"
    display "v`i'"
}
display 1/3
display 123456789
display 12345678
display -0.25
display 1e10
display 0.000012345
display .a
display "a" 1/4 "b"
display %9.2f 3.14159 "|"
display %-6.1f 2.25 "|"
display %5.0f 42 %6.1f 2.25
display "x" _n "y"
display "p" _skip(3) "q"
display "c" _col(5) "d"
display _dup(3) "ab"
display as text "t" as result 5
display _char(65) _char(66)
display %10s "right" "|" %-8s "left" "|"
di "abbrev"
display
display "end"
* @OBSERVE
"#;
    run(&DiffCase::new("control_flow_prefix_blocks_display_stdout", script).compare_stdout(true));
}

// ===========================================================================
// do / run / include / args / exit
// ===========================================================================

// Good test, 2026-12-08: a new clean-room rule wrongly rejected a nested do of a nonexistent file,
// which should just fail with r(601).
#[test]
fn do_run_include_frames_args_and_exit() {
    let script = r#"clear all
local callerlocal "caller"
do sub.do alpha "beta gamma" extra
scalar after_sublocal = "[`sublocal']"
include inc.do
scalar after_inclocal = "`inclocal'"
capture do exit_do.do
scalar rc_exit_do = _rc
capture do exit0.do
scalar rc_exit0 = _rc
capture run runme.do one two
scalar rc_run = _rc
capture do sub
scalar rc_do_noext = _rc
capture do nosuch.do
scalar rc_do_missing = _rc
capture include inc.do extra args
scalar rc_inc_args = _rc
capture include nosuch.do
scalar rc_include_missing = _rc
do nested_outer.do
scalar after_nested = "[`outer_local']"
* @OBSERVE
"#;
    let case = input(
        DiffCase::new("control_flow_do_run_include", script),
        &[
            (
                "sub.do",
                r#"args a b
scalar sub_0 = `"`0'"'
scalar sub_1 = "`1'"
scalar sub_2 = "`2'"
scalar sub_3 = "`3'"
scalar sub_4 = "[`4']"
scalar sub_a = "`a'"
scalar sub_b = "`b'"
scalar sub_caller = "[`callerlocal']"
local sublocal "set in sub"
"#,
            ),
            (
                "inc.do",
                r#"scalar inc_caller = "`callerlocal'"
local inclocal "from inc"
"#,
            ),
            (
                "exit_do.do",
                r#"scalar ed_before = 1
exit 459
scalar ed_after = 1
"#,
            ),
            (
                "exit0.do",
                r#"scalar e0_before = 1
exit
scalar e0_after = 1
"#,
            ),
            (
                "runme.do",
                r#"scalar run_1 = "`1'"
scalar run_2 = "`2'"
display "run output is hidden"
"#,
            ),
            (
                "nested_outer.do",
                r#"local outer_local "outer"
do nested_inner.do `outer_local'
scalar outer_sees_inner = "[`inner_local']"
"#,
            ),
            (
                "nested_inner.do",
                r#"local inner_local "inner"
scalar inner_arg = "`1'"
scalar inner_sees_outer = "[`outer_local']"
"#,
            ),
        ],
    );
    // Scalars assigned inside the sub-scripts are observed too.
    let mut keys = counted(10, script_scalars(script));
    keys.extend(scalars(&[
        "sub_0",
        "sub_1",
        "sub_2",
        "sub_3",
        "sub_4",
        "sub_a",
        "sub_b",
        "sub_caller",
        "inc_caller",
        "ed_before",
        "e0_before",
        "run_1",
        "run_2",
        "outer_sees_inner",
        "inner_arg",
        "inner_sees_outer",
    ]));
    // `capture do nosuch.do` / `capture include nosuch.do` exercise r(601): the missing target
    // must be opted in explicitly (undeclared nested-script targets are rejected by default).
    run(&case.allow_missing_script("nosuch.do").require_scalars(keys));
}

#[test]
fn do_and_run_stdout_end_of_do_file() {
    let script = r#"display "before"
do doq.do
run doq.do
do hello.do a "b c"
display "done"
* @OBSERVE
"#;
    run(&input(
        DiffCase::new("control_flow_do_run_stdout", script).compare_stdout(true),
        &[
            ("doq.do", "display \"in doq\"\n"),
            (
                "hello.do",
                "display \"hello[`1'][`2']\"\ndisplay `\"zero=`0'\"'\n",
            ),
        ],
    ));
}

// ===========================================================================
// Error codes
// ===========================================================================

#[test]
fn control_flow_error_return_codes() {
    let cases: &[(&str, &str)] = &[
        ("lone_brace", "display \"x\"\n}\n"),
        ("brace_text", "forvalues i = 1/2 {\n} display 1\n"),
        ("continue_outside", "continue\n"),
        ("if_string", "if \"a\" {\ndisplay 1\n}\n"),
        (
            "newlist_exists",
            "clear\nset obs 1\ngen a = 1\nforeach v of newlist a {\n}\n",
        ),
        ("numlist_bad", "foreach n of numlist 1/x {\n}\n"),
        (
            "varlist_missing",
            "clear\nset obs 1\nforeach v of varlist nosuch {\n}\n",
        ),
        ("forvalues_bad", "forvalues i = 1/b {\n}\n"),
        ("foreach_no_brace", "foreach x in a b\ndisplay 1\n"),
        ("forvalues_no_brace", "forvalues i = 1/2\ndisplay 1\n"),
        ("while_no_brace", "while 0\ndisplay 1\n"),
        ("foreach_mid_brace", "foreach x in a b {  display 1\n}\n"),
        ("forvalues_mid_brace", "forvalues i = 1/2 { display 1\n}\n"),
        ("prefix_mid_brace", "quietly { display 1\n}\n"),
        ("unclosed_block", "forvalues i = 1/2 {\ndisplay 1\n"),
        ("while_one_line", "while 1 { local x = 1 }\n"),
        ("foreach_bad_kind", "foreach x of nonsense a b {\n}\n"),
        ("error_cmd", "error 459\n"),
        ("word_negative", "local w : word -1 of a b c\n"),
    ];
    let mut script = String::from("clear all\n");
    let mut files = Vec::new();
    for (name, body) in cases {
        script.push_str(&format!(
            "capture do err_{name}.do\nscalar rc_{name} = _rc\n"
        ));
        files.push((format!("err_{name}.do"), body.to_string()));
    }
    script.push_str("capture continue\nscalar rc_capture_continue = _rc\n");
    script.push_str("capture error 0\nscalar rc_error0 = _rc\n");
    script.push_str("* @OBSERVE\n");
    let mut case = scalar_case("control_flow_error_return_codes", 21, &script);
    for (name, body) in files {
        case = case.with_input_file(name, body.into_bytes());
    }
    run(&case);
}

// ===========================================================================
// preserve / restore
// ===========================================================================

#[test]
fn preserve_restore_frames_and_auto_unwind() {
    let script = r#"clear all
set obs 5
gen x = _n
preserve
capture preserve
scalar rc_pres2 = _rc
keep if x <= 2
scalar n_in = _N
restore
scalar n_out = _N
capture restore
scalar rc_restore_none = _rc
preserve
drop if x == 1
restore, preserve
scalar n_rp = _N
drop if x == 1
restore
scalar n_rp2 = _N
preserve
keep if x == 1
restore, not
scalar n_not = _N
capture restore
scalar rc_after_not = _rc
clear
set obs 5
gen x = _n
program define pkeep
    preserve
    keep if x == 1
    scalar n_inside = _N
end
pkeep
scalar n_after_p = _N
program define perr
    preserve
    drop if x > 2
    error 459
end
capture perr
scalar rc_p_err = _rc
scalar n_after_perr = _N
program define prestore_caller
    capture restore
    scalar rc_p_restore_caller = _rc
    drop if x == 5
end
preserve
pkeep
scalar n_nested_ok = _N
prestore_caller
scalar n_after_prc = _N
restore
scalar n_final = _N
program define pchanged
    preserve, changed
    drop in 1
end
capture pchanged
scalar rc_pchanged = _rc
scalar n_after_pchanged = _N
capture do do_pres.do
scalar rc_do_pres = _rc
scalar n_after_do_pres = _N
* @OBSERVE
"#;
    run(&input(
        scalar_case("control_flow_preserve_restore", 20, script).compare_dataset(true),
        &[("do_pres.do", "preserve\nkeep if x == 2\n")],
    ));
}

#[test]
fn estimation_results_survive_restore() {
    let script = r#"clear all
set obs 10
gen x = _n
gen y = 2*x + mod(_n,3)
regress y x if x > 4
preserve
keep if x <= 6
scalar n_in_preserve = _N
restore
count if e(sample)
scalar n_esample = r(N)
scalar N_e = e(N)
* @OBSERVE
"#;
    let mut keys = scalars(&["n_in_preserve", "n_esample", "N_e"]);
    keys.extend([scalar_key::e("N"), scalar_key::e("r2")]);
    run(
        &DiffCase::new("control_flow_estimation_across_restore", script)
            .require_scalars(keys)
            .require_sample(true)
            .compare_dataset(true),
    );
}

// ===========================================================================
// tempvar / tempname / tempfile
// ===========================================================================

#[test]
fn temp_resources_are_frame_scoped_and_cleaned_up() {
    let script = r#"clear all
set obs 3
tempvar a0
scalar t_top0 = "`a0'"
program define pt
    tempvar p0 p1
    tempname tn
    tempfile pf
    scalar t_p0 = "`p0'"
    scalar t_p1 = "`p1'"
    scalar t_tn = "`tn'"
    gen `p0' = 1
    scalar `tn' = 5
    scalar k_inside = c(k)
    global g_tn "`tn'"
    global g_tf "`pf'"
    quietly save "`pf'"
    capture file open probe using "`pf'", read
    scalar rc_tf_inside = _rc
    capture file close probe
    scalar tf_p = substr("`pf'", -7, .)
end
tempfile f1
scalar tf_top1 = substr("`f1'", -7, .)
pt
scalar k_after = c(k)
capture scalar drop $g_tn
scalar rc_tn_after = _rc
capture file open probe using "$g_tf", read
scalar rc_tf_after = _rc
capture file close probe
tempvar a1
scalar t_top1 = "`a1'"
program define perr
    tempvar tv
    gen `tv' = 2
    error 459
end
capture perr
scalar k_after_err = c(k)
program define pq
    tempname q0
    scalar t_q0 = "`q0'"
    pin
end
program define pin
    tempvar na nb
    scalar t_nested_a = "`na'"
    scalar t_nested_b = "`nb'"
end
pq
tempvar a2
scalar t_top2 = "`a2'"
gen `a2' = 9
scalar k_top = c(k)
do tdo.do
tempvar a3
scalar t_top3 = "`a3'"
include tinc.do
tempvar a4
scalar t_top4 = "`a4'"
tempfile f2
scalar tf_top2 = substr("`f2'", -7, .)
* @OBSERVE
"#;
    let mut keys = counted(21, script_scalars(script));
    // From the staged do-files.
    keys.extend(scalars(&["t_do0", "tf_do", "t_inc0"]));
    run(&input(
        DiffCase::new("control_flow_temp_resources", script).require_scalars(keys),
        &[
            (
                "tdo.do",
                "tempvar d0\nscalar t_do0 = \"`d0'\"\ntempfile df\nscalar tf_do = substr(\"`df'\", -7, .)\n",
            ),
            ("tinc.do", "tempvar i0\nscalar t_inc0 = \"`i0'\"\n"),
        ],
    ));
}

// ===========================================================================
// File system and file I/O
// ===========================================================================

#[test]
fn file_io_and_filesystem_commands() {
    let script = r#"clear all
file open fh using "out.txt", write text replace
file write fh "line one" _n
file write fh "a" _tab "b" _n
file write fh (1+2) " " (10/4) _n
file write fh %5.2f (3.14159) _n
file write fh `"say "hi""' _n
file write fh (1/3) " " (123456789) _n
file write fh _n
file close fh
file open fh using "out.txt", read text
file read fh l1
scalar s_l1 = `"`l1'"'
scalar eof1 = r(eof)
file read fh l2
scalar s_l2 = `"`l2'"'
scalar n_l2 = strlen(`"`l2'"')
file read fh l3
scalar s_l3 = `"`l3'"'
file read fh l4
scalar s_l4 = `"`l4'"'
file read fh l5
scalar s_l5 = `"`l5'"'
file read fh l6
scalar s_l6 = `"`l6'"'
file read fh lb
scalar s_blank = "[`lb']"
scalar eof_blank = r(eof)
file read fh lend
scalar s_end = "[`lend']"
scalar eof_end = r(eof)
capture file write fh "x"
scalar rc_write_readmode = _rc
file close fh
capture file read fh l7
scalar rc_read_closed = _rc
capture file open fh using "out.txt", write
scalar rc_exists = _rc
capture file close fh
capture file open fh2 using "nosuch.txt", read
scalar rc_nofile = _rc
file open fa using "app.txt", write replace
file write fa "first" _n
file close fa
file open fa using "app.txt", write append
file write fa "appended" _n
file close fa
file open fa using "app.txt", read
file read fa line
local app ""
local nlines 0
while r(eof) == 0 {
    local ++nlines
    local app "`app'[`line']"
    file read fa line
}
file close fa
scalar s_app = "`app'"
scalar n_app_lines = `nlines'
capture file close nosuch
scalar rc_close_nohandle = _rc
file open f1 using "out.txt", read
capture file open f1 using "out.txt", read
scalar rc_already_open = _rc
file open f2 using "app.txt", read
file close _all
capture file read f2 x
scalar rc_after_close_all = _rc
mkdir sub1
capture mkdir sub1
scalar rc_mkdir_exists = _rc
quietly cd sub1
scalar pwd_tail = substr("`c(pwd)'", -5, .)
file open fh using "inside.txt", write replace
file write fh "x" _n
file close fh
quietly cd ..
scalar pwd_back = substr("`c(pwd)'", -5, .) != "/sub1"
local dirlist : dir "sub1" files "*"
scalar s_dirlist = `"`dirlist'"'
mkdir "sub1/deeper"
local dirdirs : dir "sub1" dirs "*"
scalar s_dirdirs = `"`dirdirs'"'
erase "sub1/inside.txt"
capture erase "sub1/inside.txt"
scalar rc_erase_missing = _rc
file open fh using "sub1/rmme.txt", write
file close fh
capture rm sub1/rmme.txt
scalar rc_rm = _rc
local after_rm : dir "sub1" files "*"
scalar s_after_rm = `"[`after_rm']"'
capture cd nosuchdir
scalar rc_cd_missing = _rc
* @OBSERVE
"#;
    run(&scalar_case("control_flow_file_io_filesystem", 30, script)
        .capture_output_files(["out.txt", "app.txt"]));
}

// ===========================================================================
// Extended macro functions and macro number formatting
// ===========================================================================

/// Dataset with formats, variable labels, and a value label for `: format` / `: type` /
/// `: variable label` / `: value label`.
fn labeled_dta() -> Vec<u8> {
    let mut ds = StataDataset::with_obs(2);
    ds.add_variable(StataVariable::with_metadata(
        "dx",
        Some("The X".to_string()),
        "%9.3f",
        Some("yn".to_string()),
        ColumnData::Double(vec![PackedDouble::finite(0.0), PackedDouble::finite(1.0)].into()),
    ))
    .unwrap();
    ds.add_variable(StataVariable::with_metadata(
        "sv",
        None,
        "%9s",
        None,
        ColumnData::fixed_strings(5, ["a", "bb"]),
    ))
    .unwrap();
    ds.add_variable(StataVariable::with_metadata(
        "count_long",
        Some("Counts".to_string()),
        "%12.0g",
        None,
        ColumnData::Long(vec![PackedLong::finite(1), PackedLong::MISSING_DOT].into()),
    ))
    .unwrap();
    let mut labels = BTreeMap::new();
    labels.insert(0, "no".to_string());
    labels.insert(1, "yes".to_string());
    ds.define_value_label("yn", labels);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("labeled.dta");
    write_dta(&ds, &path).unwrap();
    fs::read(&path).unwrap()
}

#[test]
fn extended_macro_functions() {
    const MACROS: &str = "m_minus m_and1 m_and2 m_eqq1 m_eqq2 m_eqq3 m_eq1 m_or1 m_or2 m_and3 m_minus2 m_uniq m_dups m_sort m_sizeof m_posof m_posof0 m_in1 m_in0 m_retok m_clean m_qsize m_wc m_w2 m_w9 m_wc0 m_si m_si1 m_siw nchg m_sig m_len m_d1 m_d2 m_d3 m_d4 m_fmt m_type m_type_s m_type_l m_varlab m_varlab_none m_vallab m_vallab_none m_fmt_s m_fmt_abbrev";
    let script = r#"clear all
local A "x b y b z"
local B "b"
local m_minus : list A - B
local C "b b"
local D "b b c"
local m_and1 : list C & D
local m_and2 : list D & C
local E "a a b"
local F "a b"
local m_eqq1 : list E === F
local G "a b b"
local H "b a a"
local m_eqq2 : list G === H
local I "b a"
local m_eqq3 : list F === I
local m_eq1 : list F == I
local m_or1 : list A | B
local J "q b r"
local m_or2 : list J | A
local m_and3 : list A & J
local K "b x b"
local m_minus2 : list A - K
local L "a b a c b d a"
local m_uniq : list uniq L
local m_dups : list dups L
local m_sort : list sort L
local m_sizeof : list sizeof L
local m_posof : list posof "c" in L
local m_posof0 : list posof "zz" in L
local M "a c"
local m_in1 : list M in L
local N "a q"
local m_in0 : list N in L
local Q `"  x   "y z"    w "'
local m_retok : list retokenize Q
local m_clean : list clean Q
local m_qsize : list sizeof Q
local words "first second third"
local m_wc : word count `words'
local m_w2 : word 2 of `words'
local m_w9 : word 9 of `words'
local m_wc0 : word count
local S "a b c a b d a"
local m_si : subinstr local S "a" "z", all
local m_si1 : subinstr local S "a" "z"
local m_siw : subinstr local S "b" "Q", word all count(local nchg)
global GS "x-x-x"
local m_sig : subinstr global GS "-" "+", all
local m_len : length local words
local m_d1 : display %9.2f 3.14159
local m_d2 : display "abc" 1+2
local m_d3 : display 1/3
local m_d4 : display 123456789
use labeled.dta, clear
local m_fmt : format dx
local m_type : type dx
local m_type_s : type sv
local m_type_l : type count_long
local m_varlab : variable label dx
local m_varlab_none : variable label sv
local m_vallab : value label dx
local m_vallab_none : value label sv
local m_fmt_s : format sv
local m_fmt_abbrev : format count
capture local bad : format nosuchvar
scalar rc_fmt_bad = _rc
foreach n in @MACROS@ {
    scalar `n' = `"[``n'']"'
}
* @OBSERVE
"#
    .replace("@MACROS@", MACROS);
    let mut keys = counted(1, script_scalars(&script));
    keys.extend(counted(
        46,
        scalars(&MACROS.split_whitespace().collect::<Vec<_>>()),
    ));
    run(
        &DiffCase::new("control_flow_extended_macro_functions", script)
            .require_scalars(keys)
            .with_input_file("labeled.dta", labeled_dta()),
    );
}

#[test]
fn macro_number_formatting_and_dollar_digits_stay_literal() {
    const MACROS: &str = "z a b c d e f g h i j k m n p q t u w inl cnt cnt2";
    let script = r#"clear all
local z = 0.1+0.2
local a = 2/3
local b = 1e20
local c = 1e-20
local d = 123456789012345678
local e = 1e15
local f = 1e16
local g = -1/3
local h = 100000.5
local i = 1234567.1234567
local j = 0.000001
local k = 1e-5
local m = 12345678901234.5
local n = 999999999999999
local p = .a
local q = 2^53+2
local t = 1/30
local u = 0.3-0.2
local w = -0.0123456789012345678
local inl "v=`=1/4'"
local cnt 5
local ++cnt
local cnt2 3
local cnt2--
foreach v in @MACROS@ {
    scalar mn_`v' = "``v''"
}
set obs 3
gen x = _n/3
summarize x
scalar s_rmean = "`r(mean)'"
scalar s_rN = "`r(N)'"
global foo "bar"
scalar s_g1 = "$1"
scalar s_g2 = "$foo"
scalar s_g3 = "${foo}x"
scalar s_g4 = "$100"
scalar s_g6 = "a$9b"
scalar s_g7 = "cost $2 and $foo"
* @OBSERVE
"#
    .replace("@MACROS@", MACROS);
    let mut keys = counted(8, script_scalars(&script));
    let names = MACROS.split_whitespace().map(|v| format!("scalar(mn_{v})"));
    keys.extend(counted(22, names.collect()));
    run(&DiffCase::new("control_flow_macro_numbers_dollar_literal", script).require_scalars(keys));
}

#[test]
fn file_replace_note_stdout() {
    let script = "file open fh using \"new.txt\", write replace\nfile write fh \"x\" _n\nfile close fh\nfile open fh using \"new.txt\", write replace\nfile close fh\ndisplay \"ok\"\n* @OBSERVE\n";
    run(
        &DiffCase::new("control_flow_file_replace_note_stdout", script)
            .compare_stdout(true)
            .capture_output_files(["new.txt"]),
    );
}

#[test]
fn dollar_digit_display_stdout() {
    let script = "global foo \"bar\"\ndisplay \"price $1 and $100 for $foo\"\n* @OBSERVE\n";
    run(&DiffCase::new("control_flow_dollar_digit_stdout", script).compare_stdout(true));
}

// ===========================================================================
// `_b[]` / `_se[]` and matrix functions in every expression context
// ===========================================================================

const COEF_FIT_PREAMBLE: &str = r#"
clear all
set obs 30
gen x = _n
gen g = 1 + mod(_n, 3)
gen y = 2*x + 3*g + mod(_n*7, 5)
quietly regress y x i.g
"#;

/// `_b[...]` / `_se[...]` resolve identically in inline `` `=exp' `` macros, `if`/`while`
/// conditions, and ordinary statements (including factor levels, `[#1]` equations, and
/// `_coef[]`), and inline macros also resolve `el()`, `rowsof()`, and `A[i,j]`.
#[test]
fn coefficient_references_in_inline_macros_conditions_and_statements() {
    let script = format!(
        r#"{COEF_FIT_PREAMBLE}
local b = `=_b[x]'
local se = `=_se[_cons]'
local b3 `=_b[3.g]'
scalar s_b = `b'
scalar s_se = `se'
scalar s_b3 = `b3'
scalar s_b1 = `=_b[1.g]'
scalar s_coef = `=_coef[x]'
scalar s_eq = `=[#1]_b[x]'
scalar s_se_eq = `=[#1]_se[3.g]'
scalar s_t = _b[x] / _se[x]
scalar s_fired = 0
if _b[x] > 0 {{
    scalar s_fired = 1
}}
if `=_se[_cons]' > 1e6 {{
    scalar s_fired = 2
}}
local n 0
while _b[x] > `n' {{
    local n = `n' + 1
}}
scalar s_n = `n'
local m 0
while `m' < `=round(_b[x])' + 2 {{
    local m = `m' + 1
}}
scalar s_m = `m'
gen double xb = _b[x]*x + _b[_cons]
gen double z = (y - xb) / _se[x]
matrix A = (1, 2 \ 3, 4)
scalar s_el = `=el(A, 2, 1)'
scalar s_rows = `=rowsof(A)'
scalar s_a12 = `=A[1,2]'
scalar s_tr = `=trace(A) + _b[x]'
* @OBSERVE
"#
    );
    run(
        &scalar_case("control_flow_coef_refs_inline_conditions", 15, &script).compare_dataset(true),
    );
}

#[test]
fn coefficient_references_inline_display_stdout() {
    let script = format!(
        r#"{COEF_FIT_PREAMBLE}
display `=_b[x]'
display _b[x]
display `=_se[_cons]'
display "b=`=_b[x]' se=`=_se[x]'"
local b = `=_b[x]'
display `b'
if _b[x] > 0 display "positive"
* @OBSERVE
"#
    );
    run(&DiffCase::new("control_flow_coef_refs_display_stdout", script).compare_stdout(true));
}

// ===========================================================================
// Killable `while 1` timeout (Rustata engine)
// ===========================================================================

#[test]
fn multiline_while_one_times_out_and_is_reaped_before_stage_cleanup() {
    let case = DiffCase::new(
        "control_flow_while_one_timeout",
        "while 1 {\n    local x = 1\n}\n* @OBSERVE\n",
    )
    .timeout_secs(2);
    let started = Instant::now();
    let err = RustataEngine::new()
        .execute_run(&case)
        .expect_err("an infinite `while 1` loop must time out");
    let message = err.to_string();
    assert!(message.contains("timed out after 2s"), "{message}");
    assert!(message.contains("reaped before stage cleanup"), "{message}");
    assert!(started.elapsed() < Duration::from_secs(60), "{message}");
    let stage = message
        .rsplit("; stage ")
        .next()
        .and_then(|rest| rest.strip_suffix(')'))
        .expect("stage path in timeout diagnostic");
    assert!(
        !Path::new(stage).exists(),
        "stage {stage} must be removed after the looping child is reaped"
    );
}
