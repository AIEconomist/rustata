//! Clean-room synthetic parity tests for the operands of `: list`, the macro functions `: set` and
//! `: environment`, `misstable patterns`, patterns of names in the settings of `mi`, and what is
//! left after the last variable is dropped.

use super::wave2c_m30_parity::compare_with;

/// `put M # number` counts the cells of `M` row by row. `cell M # code text` puts the return code in
/// the millions, and a number for the text.
const START: &str = r#"clear all
mata: real scalar digest(string scalar s) return(mod(sum(ascii(s) :* (1..strlen(s)) :^ 2), 1e6))
program put
    args into at number
    matrix `into'[1 + int((`at' - 1) / 10), 1 + mod(`at' - 1, 10)] = `number'
end
program cell
    args into at code text
    mata: st_local("sum", strofreal(digest(" " + st_local("text")), "%14.0g"))
    put `into' `at' `code'*1e6+`sum'
end
"#;

#[test]
fn wave2c_m33_lists() {
    compare_with(START, "wave2c_m33_lists", LISTS, "ONE TWO POS");
}

#[test]
fn wave2c_m33_settings() {
    compare_with(START, "wave2c_m33_settings", SETTINGS, "SET ENV");
}

#[test]
fn wave2c_m33_patterns() {
    compare_with(
        START,
        "wave2c_m33_patterns",
        PATTERNS,
        "WORDS COUNTS ORDER DATA",
    );
}

#[test]
fn wave2c_m33_mi_names() {
    compare_with(START, "wave2c_m33_mi_names", NAMES, "MI");
}

#[test]
fn wave2c_m33_last_variable() {
    compare_with(START, "wave2c_m33_last_variable", LAST, "LEFT");
}

const LISTS: &str = r#"
matrix ONE = J(9, 10, .)
matrix TWO = J(5, 10, .)
matrix POS = J(3, 10, .)
program sets
    c_local rhs a b a c b
    c_local two b c "d e" f
    c_local in q q
    c_local uniq u v u
    c_local local z z y
    c_local global w w
    c_local _x under
    c_local gap "  a   b "
end
sets
global rhs g1 g2 g1
global two a b g1
global a_name_with_32_characters_______ z y z
global a_name_with_32_characters______ z
local mixed `"`"c d"' "" `"a"' b"c "e f" "" "'
local row 0
#delimit ;
foreach f in uniq sizeof {;
    foreach a in "rhs" "local rhs" "local(rhs)" "local ( rhs )" "global rhs" "global(rhs)" "local" "global" "" "nosuch"
        "local nosuch" "global nosuch" "rhs two" "local rhs two" "local(rhs) two" "local()" "_x" "LOCAL rhs" "loc rhs"
        "locals" "in" "local in" "local local" "global global" "rh*" "rhs, clean" "(rhs)" "local(rhs" "rhs.x" {;
        local x before;
        capture local x : list `f' `a';
        cell ONE `++row' `=_rc' `"`x'"';
    };
};
foreach a in "dups local rhs" "sort global rhs" "retoke rhs" "retokenize local(two)" "reto rhs" "clean local two" "UNIQ rhs"
    "sizeof" "uniq(rhs)" "uni rhs" "" "rhs" "local rhs" "sizeof	rhs" "clean mixed" "uniq mixed"
    "uniq global a_name_with_32_characters_______" "uniq global(a_name_with_32_characters_______)"
    "uniq global(a_name_with_32_characters________)" "uniq local a_name_with_32_characters______"
    "uniq a_name_with_32_characters_______" "uniq global 1" "uniq global(9abc)" "uniq global(€a)" "uniq global(é)" "uniq local 1" {;
    local x before;
    capture local x : list `a';
    cell ONE `++row' `=_rc' `"`x'"';
};
local row 0;
foreach a in "rhs | two" "rhs|two" "rhs| two" "rhs |two" "local rhs | local two" "local rhs|local(two)" "global rhs - global two"
    "global(two)-local(rhs)" "rhs - global (two)" "rhs-local rhs" "local rhs- two" "rhs & local two" "rhs&global(two)"
    "rhs == local rhs" "local(rhs)==rhs" "rhs === local (rhs)" "global rhs===rhs" "two in rhs" "local(_x)in local _x"
    "global (two)in global rhs" "nosuch in rhs" "rhs in nosuch" "local nosuch in local in" "in in in" "local in in local in"
    "rhs |" "rhs -" "rhs in" "rhs | local" "rhs | global" "local | two" "global - two" "| two" "- two" "in rhs" "rhs IN two"
    "rhs = two" "rhs || two" "rhs | two | in" "rhs + two" "rhs in(two)" "rhs two" "a-b" "rhsin two" "gap | two" "gap | gap"
    "nosuch | gap" "gap - two" "rhs - global(a_name_with_32_characters_______)" {;
    local x before;
    capture local x : list `a';
    cell TWO `++row' `=_rc' `"`x'"';
};
local row 0;
foreach a in `""a" in rhs"' `""a" in local rhs"' `""b" in global(two)"' `""d e" in two"' `""d e" in local ( two )"' `""a"in rhs"'
    `""z" in local"' `""z" in local local"' `""z" in"' `""z" in global"' "a in rhs" "in in rhs" "(a) in rhs" `""a" IN rhs"'
    `""a" of rhs"' `""a" rhs"' `""a" in rhs two"' `""a" b in rhs"' `""a in rhs"' `""" in rhs"' `""in" in in"' `""a" in(rhs)"' {;
    local x before;
    capture local x : list posof `a';
    cell POS `++row' `=_rc' `"`x'"';
};
#delimit cr
"#;

const SETTINGS: &str = r#"
matrix SET = J(8, 10, .)
matrix ENV = J(3, 10, .)
local row 0
foreach n in adosize beep clevel dp graphics iterlog level logtype matacache matafavor matsize maxiter more pagesize rmsg rng textsize trace type virtual varabbrev nosuch Level LEVEL lev "level more" "" "display" "log type" {
    local x before
    capture local x : set `n'
    cell SET `++row' `=_rc' "`x'"
}
foreach s in "level 90" "maxiter 77" "matsize 500" "type double" "matafavor speed" "logtype text" "rng kiss32" "graphics off" {
    set `s'
    gettoken n : s
    local x : set `n'
    cell SET `++row' 0 "`x'"
}
set rng default
foreach n in seed rngstate {
    set seed 12345
    local x : set `n'
    cell SET `++row' 0 "`x'"
    put SET `++row' `="`x'" == c(rngstate)'
}
local x : set linesize
put SET `++row' `=`x' == c(linesize)'
foreach v in 5 6 7 11 19.5 {
    foreach n in "display linesize" "log linesize" "display   pagesize" "log pagesize" "Display linesize" "level" {
        local x before
        capture version `v': local x : set `n'
        if strpos("`n'", "linesize") & _rc == 0 local x = `x' == c(linesize)
        cell SET `++row' `=_rc' "`x'"
    }
}
local row 0
local path : environment PATH
put ENV `++row' `=`"`path'"' != ""'
foreach w in e en env envi environment environments ENV {
    local x before
    capture local x : `w' PATH
    if `"`x'"' == `"`path'"' local x same
    cell ENV `++row' `=_rc' `"`x'"'
}
foreach n in "NO_SUCH_NAME" "" "path" "PATH HOME" "PATH," "PATH=" "(PATH)" "=" "PATH.x" "1abc" "PATH-x" `""PATH""' `""PATH" x"' {
    local x before
    capture local x : env `n'
    cell ENV `++row' `=_rc' `"`x'"'
}
put ENV `++row' `=`"`: env PATH'"' == `"`path'"''
global g : env PATH
put ENV `++row' `=`"$g"' == `"`path'"''
"#;

const PATTERNS: &str = r#"
matrix WORDS = J(8, 10, .)
matrix COUNTS = WORDS
matrix ORDER = J(6, 10, .)
matrix DATA = J(1, 5, .)
program sample
    args n seed
    clear
    set seed `seed'
    set obs `n'
    generate int id = _n
    foreach v in d b B a_1 e10 e2 {
        generate `v' = cond(runiform() < .25, cond(runiform() < .3, .b, .), 1)
    }
    generate str3 s = "s" if mod(_n, 2)
    generate byte full = 1
end
local row 0
quietly sample 60 5
#delimit ;
foreach c in "patterns" "pat" "pa" "patternss" "Patterns" "patterns d b" "patterns b d" "patterns b d, asis" "patterns d b d, asis" "patterns, exok"
    "patterns, freq" "patterns, frequency bypat" "patterns, fre" "patterns, bypa" "patterns, as" "patterns, exo" "patterns, asis asis"
    "patterns, asis(1)" "patterns, nosuch" "patterns s" "patterns full" "patterns s full d" "patterns id-a_1" "patterns e*" "patterns e?"
    "patterns _all" "patterns nosuch" "patterns L.d" "patterns i.d" "patterns d [aw = id]" "patterns if id > 30" "patterns d b if id > 30 in 1/40"
    "patterns d b in 5" "patterns if id > 90" "patterns if s == 1" "patterns d in 1/99" "patterns, clear" "patterns, replace" "patterns, rep clear"
    "patterns nosuch, replace" "patterns d if" "patterns,asis" "patterns(d)" "summarize nosuch" "summarize, nosuch" "nosuch" "" "Summarize d"
    "patterns, nofreq noexok" "patterns, noasis bypat" "patterns, asis noasis" "patterns, nofre" "patterns, noreplace noclear"
    `"patterns d b if s != "r(1)""' `"patterns d b if strpos(s, "r(") == 0 & id < 9"' "patterns d b if strlen(s) == 0" {;
    quietly summarize id;
    capture misstable `c';
    local code = _rc;
    cell WORDS `++row' `code' "`r(vars)'";
    put COUNTS `row' cond(`code',r(mean)<.,r(K)*1e6+r(N_complete)*1e3+r(N_incomplete));
};
#delimit cr
foreach c in "patterns d, replace clear" "patterns" "summarize d" {
    capture bysort s: misstable `c'
    cell WORDS `++row' `=_rc' "`=_N' `=c(k)'"
}
* The order of the variables, with equally many missing values in several of them.
local row 0
forvalues seed = 1/60 {
    drop _all
    set seed `seed'
    quietly set obs 9
    local names b Z e10 a e2 _x v1 v10
    forvalues j = 1/`=2 + mod(`seed', 7)' {
        local v : word `j' of `names'
        local at = runiformint(1, 3)
        local size = 1 + (runiform() < .4)
        generate `v' = 1 if !inrange(_n, `at', `at' + `size' - 1) & !(_n == 9 & mod(`j', 3) == 0)
    }
    quietly misstable patterns
    cell ORDER `++row' 0 "`r(vars)'"
}
* The data after `replace`.
program after
    args tag
    capture confirm variable _freq
    local there = _rc == 0
    unab all : _all
    local text `all' `: sortedby' `c(filename)' `: char _dta[mine]' `: data label'
    foreach v of varlist _all {
        local text `text' `: type `v'' `: format `v'' `: variable label `v'' `: value label `v'' `: char `v'[mine]'
    }
    cell WORDS `tag' 0 `"`text'"'
    put COUNTS `tag' _N*1e4+c(k)*100+c(changed)*10+`there'
    mata: st_matrix("DATA", st_matrix("DATA") \ (st_nobs(), st_nvar(), sum(st_data(., .)), mod(sum(st_data(., .) :* (1::st_nobs()) :* (1..st_nvar())), 1e6), sum(st_data(., 1))))
end
local row 60
foreach o in "" "bypatterns" "asis" "exok freq" "asis bypatterns exok" {
    quietly sample 400 `row'
    label variable d "The d"
    label define yes 1 "yes", replace
    label values b yes
    format e2 %5.1f
    char b[mine] text
    char _dta[mine] bar
    label data "My data"
    quietly misstable patterns id-e2, replace clear `o'
    after `++row'
}
quietly sample 5 3
quietly replace d = . if _n > 2
quietly replace b = . if _n < 4
quietly misstable patterns b d, replace clear
after `++row'
drop _all
quietly set obs 33000
quietly generate x = 1 if _n > 32900
generate byte y = 1
quietly replace y = . in 1/5
quietly misstable patterns, replace clear
after `++row'
quietly sample 20 1
quietly generate _freq = _n if _n > 3
capture misstable patterns d _freq, replace clear
cell WORDS `++row' `=_rc' "`r(vars)'"
put COUNTS `row' _N*1e4+c(k)*100+c(changed)*10
"#;

const NAMES: &str = r#"
matrix MI = J(12, 10, .)
program ready
    args style only
    clear
    set seed 4
    set obs 40
    generate int `only' = _n
    if "`only'" == "inc_fail" replace `only' = mod(_n, 3) > 0
    generate byte g = 1 + mod(_n - 1, 8)
    generate double w = 1 + 0.1 * mod(_n, 4)
    generate double t = 1 + mod(_n * 7, 11)
    generate double inc = rnormal()
    replace inc = . if mod(_n, 5) == 0
    mi set `style'
    mi register imputed inc
    mi set M = 2
    if "`style'" == "wide" {
        replace _1_inc = 1 if missing(inc)
        replace _2_inc = 2 if missing(inc)
    }
    else replace inc = _mi_m if missing(inc)
end
program settings
    capture mi svyset
    local a : char _dta[_TSpanel]
    local b : char _dta[iis]
    local c : char _dta[st_bd]
    local d : char _dta[st_id]
    local e : char _dta[st_wv]
    c_local text `a' `b' | `c' `d' `e' | `r(strata1)' `r(wvar)'
end
local row 0
#delimit ;
foreach s in wide mlong flong {;
    foreach c in "xtset inc_*" "xtset inc_i*" "xtset inc_?d" "xtset inc" "tsset inc_*" "svyset g [pw = w], strata(inc_*)"
        "svyset g [pw = w], strata(inc*)" "svyset g [pw = w], strata(inc_*) fpc(inc)" "stset t, id(inc_*)" "stset t, id(inc*)"
        "stset t, id(inc_*) failure(g == 1)" "stset t, id(inc_*) failure(inc == 1)" "stset t, id(inc_*) failure(inc)"
        "stset t, id(inc_*) origin(time w*2) scale(2)" "stset t if w*2 > 2.2, id(inc_*)" "stset t if inc*2 > 2, id(inc_*)" {;
        quietly ready `s' inc_id;
        capture mi `c';
        local code = _rc;
        settings;
        cell MI `++row' `code' "`text'";
    };
    foreach c in "stset t, failure(inc_*)" "stset t, failure(inc_* == 1)" "stset t [pw = w], failure(inc_*)" "stset t [pw = inc], failure(inc_*)"
        "stset t, failure(inc*)" "stset t, failure(inc_*) enter(inc)" "stset t, failure(inc_*) exit(time w*30)" "xtset inc_*"
        "svyset g [pw = w], strata(inc_*)" "svyset _n [pw = w], strata(inc_*) fpc(w)" {;
        quietly ready `s' inc_fail;
        capture mi `c';
        local code = _rc;
        settings;
        cell MI `++row' `code' "`text'";
    };
    * A product with the imputed variable is not the regular one that it finds as a pattern.;
    foreach c in "stset t [pw = inc*2], id(inc_*) failure(g == 1)" "stset t [pw = (w*2)], id(inc_*) failure(g == 1)"
        "stset t [pw = inc*3], id(inc_*) failure(g == 1)" "stset t, id(inc_*) failure(g == 1) enter(inc*2)"
        "stset inc*2, id(inc_i*) failure(g == 1) origin(time inc2*0)" "svyset g [pw = w], strata(inc*2)"
        "stset t [pw = g*2], failure(g == 1)" "stset t [pw = w2*]" {;
        quietly ready `s' inc_id;
        quietly generate inc2 = 1 + mod(inc_id, 3);
        quietly generate w2 = 5;
        quietly generate g2 = 3;
        quietly generate g_2 = 3;
        quietly mi update;
        capture mi `c';
        local code = _rc;
        settings;
        local n = 0;
        if `code' == 0 capture count if _st == 1 & _d == 1;
        if `code' == 0 & _rc == 0 local n = r(N);
        cell MI `++row' `code' "`text' `n'";
    };
};
#delimit cr
"#;

const LAST: &str = r#"
matrix LEFT = J(15, 7, .)
program fresh
    clear
    set obs 6
    generate id = _n
    generate y = _n if _n > 2
    label define yes 1 "yes", replace
    label values y yes
    label data "My data"
    note: a note
    char _dta[mine] bar
    tsset id
end
program left
    args row
    local names : char _dta[]
    local label : data label
    local sorted : sortedby
    capture tsset
    local set = _rc
    capture label list yes
    matrix LEFT[`row', 1] = (`: word count `names'', "`label'" != "", "`sorted'" != "", c(k), _N, c(changed), `set' * 1000 + _rc)
end
local row 0
#delimit ;
foreach c in "drop _all" "drop *" "drop id y" "keep y" "drop y" "keep if 0" "drop if 1" "drop in 1/l" "drop id nosuch" "mata: st_dropvar((1, 2))" {;
    quietly fresh;
    capture `c';
    left `++row';
};
#delimit cr
quietly fresh
drop id
drop y
left `++row'
set obs 3
generate z = 1
left `++row'
* Simulated data, made again for each round.
forvalues i = 1/2 {
    drop _all
    quietly set obs 10
    quietly generate double x = _n if _n > 3
    mi set mlong
    mi register imputed x
    mi set M = 2
    quietly mi query
    matrix LEFT[`++row', 1] = (c(k), _N, r(M))
}
* Observations without a variable.
drop _all
quietly set obs 5
mi set flong
mi set M = 2
quietly mi xeq: generate byte x = _n
matrix LEFT[`++row', 1] = (c(k), _N, x[15])
"#;
