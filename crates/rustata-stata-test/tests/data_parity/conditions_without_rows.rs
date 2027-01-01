//! Conditions on data without observations: Stata checks their names and types all the same.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

/// Return codes of commands with unknown names and with text in `if`, with three observations, with
/// none, and without variables.
#[test]
fn conditions_are_checked_without_observations() {
    let script = r#"
clear all
file open o using out.txt, write text replace
program try
quietly count if 1
capture `0'
file write o `"`0': `=_rc'"' _n
end
program round
file write o "`0'" _n
try count if nosuch == 1
try count if x == 1
try count if __000009 == 2
try count in 1
try count if nosuch == 1 in 1/2
try count if x == 1 in 1/2
try count if s == "a"
try count if s == 1
try count if s
try count if x == "a"
try count if x & s
try count if (x == 1) + (nosuch == 1)
try count if x == 1 | nosuch == 1
try count if x == 1 & nosuch == 1
try count if nosuch[1] == 1
try count if x[nosuch] == 1
try count if L.x == 1
try count if L.nosuch == 1
try count if sum(x) > 1
try count if sum(nosuch) > 1
try count if runiform() > .5
try count if e(sample)
try count if e(sample) & nosuch == 1
try count if inlist(s, "a", "b")
try count if inlist(s, 1, 2)
try count if missing(x, s)
try count if missing(nosuch)
try count if regexm(s, "a")
try count if regexm(x, "a")
try count if strlen(x) > 1
try count if 1/0
try count if .
try count if mynumber == 7
try count if nomatrix[1, 1] == 7
try count if x == "label":lab
try count if 2 > "a"
try count if "a" == "a"
try count if "a"
try count if xl == 1
try count if x1 == 1
try summarize x if nosuch == 1
try summarize x if x == "a"
try generate a1 = 1 if nosuch == 1
capture drop a1
try generate a1 = nosuch if nosuch2
try generate a1 = "a" if s == 1
capture drop a1
try replace x = 1 if nosuch == 1
try replace x = 1 if s == 1
try replace s = "a" if nosuch == 1
try replace s = 1 if s == 1
try drop if nosuch == 1
try drop if s == 1
try keep if nosuch == 1
try keep if s == 1
try list x if nosuch == 1
try list x if s == 1
try egen a2 = mean(x) if nosuch == 1
capture drop a2
try egen a2 = mean(nosuch)
try egen a2 = mean(x) if s == 1
capture drop a2
try egen a2 = group(nosuch)
try tabulate x if nosuch == 1
try tabulate x if s == 1
try regress x xlong if nosuch == 1
try regress x nosuch
try regress x xlong if s == 1
try regress x xlong
try logit x xlong if nosuch == 1
try correlate x xlong if nosuch == 1
try correlate x nosuch
try mean x if nosuch == 1
try tabstat x if nosuch == 1
try tabstat nosuch
try preserve
try collapse x if nosuch == 1
try collapse nosuch
try collapse x if x == 1
capture restore
try by g: count if nosuch == 1
try by g: count if g == 1
try by g, sort: count if nosuch == 1
try by g, sort: generate a3 = 1 if nosuch == 1
capture drop a3
try by g: summarize x if nosuch == 1
try assert x == 1 if nosuch == 1
try assert x == 1 if s == 1
try sort x
try levelsof x if nosuch == 1
try recode x (1 = 2) if nosuch == 1, generate(a4)
capture drop a4
try tab1 x if nosuch == 1
try histogram x if nosuch == 1, nodraw
try contract x if nosuch == 1
try outfile x using none.txt if nosuch == 1, replace
try export delimited x using none.csv if nosuch == 1, replace
try inspect x if nosuch == 1
try codebook x if nosuch == 1
try duplicates report x if nosuch == 1
try egen a5 = rowtotal(x xlong) if nosuch == 1
capture drop a5
try xtile a6 = x if nosuch == 1
capture drop a6
try mark a7 if nosuch == 1
capture drop a7
try ttest x == 1 if nosuch == 1
try sample 10 if nosuch == 1
try expand 2 if nosuch == 1
try tabulate x s if nosuch == 1
try pwcorr x xlong if nosuch == 1
try centile x if nosuch == 1
end
program data
clear
set obs 3
generate x = _n
generate xlong = _n
generate str2 s = "a"
generate g = 1
sort g
label define lab 1 "label", replace
scalar mynumber = 7
end
data
round three rows
data
drop if 1
round no rows
data
quietly keep if x > 5
set seed 5
local before `c(rngstate)'
quietly count if runiform() > .5
file write o "state `=("`before'" == "`c(rngstate)'")'" _n
clear
round no variables
file close o
clear all
import delimited using out.txt, delimiters("^") varnames(nonames) stringcols(_all)
* @OBSERVE
"#;
    let case_id = "conditions_are_checked_without_observations";
    let case = DiffCase::new(case_id, script).compare_dataset(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{case_id}: {err}"));
}

/// Black-box Stata 19.5: `by` has no group then, and built-in commands are not even read.
#[test]
fn by_runs_nothing_without_observations() {
    let script = r#"
clear all
file open o using out.txt, write text replace
program showme, byable(recall)
file write o "ran" _n
end
program onecall, byable(onecall)
file write o "ran once" _n
end
program try
capture noisily `0'
local rc = _rc
capture unab names : _all
file write o `"`0': `rc' [`names'] r(N) `r(N)'"' _n
end
foreach how in "set obs 0" "set obs 3" {
foreach c in "generate a3 = 1" "generate a3 = 1 if nosuch == 1" "generate a3 = nosuch" "generate a3 = 1 if s == 1" "generate x = 1" "replace x = nosuch" "replace nosuch = 1" "drop if nosuch" "count if nosuch == 1" "count" "summarize x" "summarize nosuch" "regress x y" "egen m = mean(nosuch)" "egen m = mean(x)" "nosuchcommand" "showme" "onecall" "list nosuch" "generate" "generate a3 = 1 +" "tabulate nosuch" "display 1" "set obs 5" "gsort x" "assert nosuch == 1" "assert 0" "keep in 1" "sort x" "merge" "drop x" "drop x in 1" "describe" "egen m = nofcn(x)" "list x" "mean x" "correlate x y" {
foreach p in "by g:" "by nosuch:" "bysort g:" {
clear
quietly set obs 3
generate g = _n
generate x = _n
generate y = 1
generate s = "a"
sort g
if "`how'" == "set obs 0" quietly drop if 1
quietly return list
if "`how'" == "set obs 0" try `p' `c'
if "`how'" != "set obs 0" & "`p'" == "by g:" try `p' `c'
}
}
}
file close o
clear all
import delimited using out.txt, delimiters("^") varnames(nonames) stringcols(_all)
* @OBSERVE
"#;
    let case_id = "by_runs_nothing_without_observations";
    let case = DiffCase::new(case_id, script).compare_dataset(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{case_id}: {err}"));
}

/// Black-box Stata 19.5: `egen` is a program that runs all the same; most functions make no variable in groups.
#[test]
fn egen_reads_its_argument_without_observations() {
    let script = r#"
clear all
file open o using out.txt, write text replace
program try
capture noisily `0'
local rc = _rc
capture unab names : _all
file write o `"`0': `rc' [`names']"' _n
end
foreach p in "" "by g: " {
foreach c in "mean(x)" "mean(nosuch)" "mean(x) if nosuch == 1" "mean(x) if s == 1" "mean(s)" "mean(x + )" "total(x)" "total(nosuch)" "sum(nosuch)" "max(x)" "max(nosuch)" "min(x)" "count(x)" "count(nosuch)" "sd(x)" "sd(nosuch)" "median(x)" "median(nosuch)" "pctile(x), p(10)" "pctile(nosuch)" "mode(x)" "mode(nosuch)" "rank(x)" "rank(nosuch)" "std(x)" "std(nosuch)" "group(x)" "seq()" "seq() if nosuch == 1" "rowtotal(x y)" "rowmean(x y)" "rowmax(x y)" "rownonmiss(x y)" "rowmiss(x y)" "anymatch(x), values(1)" "anyvalue(x), values(1)" "concat(x y)" "cut(x), at(1 2)" "fill(1 2)" "mean(x), by(g)" "mean(nosuch), by(g)" "mean(x), by(nosuch)" "total(x), by(g)" "nofcn(x)" {
clear
quietly set obs 3
generate g = _n
generate x = _n
generate y = 1
generate s = "a"
sort g
quietly drop if 1
if strpos("`c'", "by(") == 0 | "`p'" == "" try `p'egen m = `c'
}
}
local p
foreach c in "group(nosuch)" "rowtotal(x nosuch)" "rowmiss(nosuch)" "anymatch(nosuch), values(1)" "concat(x nosuch)" "cut(nosuch), at(1 2)" {
clear
quietly set obs 3
generate g = _n
generate x = _n
generate y = 1
generate s = "a"
sort g
quietly drop if 1
if strpos("`c'", "by(") == 0 | "`p'" == "" try `p'egen m = `c'
}
file close o
clear all
import delimited using out.txt, delimiters("^") varnames(nonames) stringcols(_all)
* @OBSERVE
"#;
    let case_id = "egen_reads_its_argument_without_observations";
    let case = DiffCase::new(case_id, script).compare_dataset(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{case_id}: {err}"));
}
