//! Clean-room synthetic parity tests for the weights of `stset` and what the commands after it make
//! of them, records of one subject that overlap, `mi extract` without a variable, and the blanks of
//! `: list clean`.

use super::wave2c_m30_parity::compare_with;
use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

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
program settings
    local a : char _dta[st_wv]
    local b : char _dta[st_w]
    local c : char _dta[st_wt]
    local d : char _dta[st_id]
    local e : char _dta[st_bd]
    local f : char _dta[st_bt0]
    c_local text `a' `b' `c' | `d' `e' `f'
end
program fresh
    clear
    quietly set obs 12
    generate int id = _n
    generate byte f = mod(_n, 2)
    generate double t = 10 + mod(_n * 7, 13)
    generate double x = 1 + mod(_n, 2)
    generate double x1 = 1 + mod(_n, 3)
    generate double x2 = 2 + mod(_n, 2)
    generate double x3 = cond(_n < 4, ., 3)
    generate double weight1 = 2
    generate double w_2 = 4
    generate double z0 = mod(_n, 2)
    generate double neg = cond(_n < 3, -1, 2)
    generate double half = 1.5
    generate str2 s = "a"
    generate byte g = mod(_n, 2)
end
"#;

#[test]
fn wave2c_m34_weight_names() {
    compare_with(START, "wave2c_m34_weight_names", NAMES, "PLAIN REST");
}

#[test]
fn wave2c_m34_weight_values() {
    compare_with(START, "wave2c_m34_weight_values", VALUES, "USED");
}

#[test]
fn wave2c_m34_after_weights() {
    compare_with(START, "wave2c_m34_after_weights", AFTER, "COX TEST");
}

#[test]
fn wave2c_m34_overlaps() {
    compare_with(START, "wave2c_m34_overlaps", OVERLAPS, "HAND MANY");
}

#[test]
fn wave2c_m34_small_items() {
    compare_with(START, "wave2c_m34_small_items", SMALL, "LEFT CLEAN OPTIONS");
}

const NAMES: &str = r#"
matrix PLAIN = J(7, 10, .)
matrix REST = J(6, 10, .)
#delimit ;
local names x1 x wei weight1 w zz s x3 z0 neg half x*1 x*2 x*4 x*x1 ~x1 ~zz x1* *x1 ?1 x? x~1 wei*1 w*2 w_*2 z*0 x1-x1 x1-x2
    (x1) (x*1) ((x1)) x1+1 x1/2 2*x1 x1*2 x1^2 -x1 sqrt(x1) x1[1] x1==1 _n _all 1 2 1*1 1+0 k*b runiform();
#delimit cr
set varabbrev on
local row 0
foreach w of local names {
    local ++row
    local rest
    foreach m in plain off mi svy {
        quietly fresh
        if "`m'" == "off" set varabbrev off
        if inlist("`m'", "mi", "svy") {
            quietly mi set wide
            quietly mi register imputed x3
            quietly mi set M = 1
        }
        local c = cond("`m'" == "svy", "svyset id [pw = `w']", "stset t [pw = `w'], failure(f)")
        capture `=cond(inlist("`m'", "mi", "svy"), "mi", "")' `c'
        local code = cond("`w'" == "runiform()" | "`m'`w'" == "svy1", 1, _rc)
        set varabbrev on
        settings
        if "`m'" == "svy" {
            capture mi svyset
            local text `r(wvar)'
        }
        if "`m'" == "plain" cell PLAIN `row' `code' "`text'"
        else local rest `rest' `m' `code' `text'
    }
    cell REST `row' 0 "`rest'"
}
foreach w in "[w = x1]" "[fw = x*1]" "[iw = (x*1)]" "[aw = x1]" "[x1]" "[fw = 1]" "[iw=1]" "[pw = ( x1 )]" "[pw = wei]" "[fw = half]" {
    quietly fresh
    capture stset t `w', failure(f)
    local code = _rc
    settings
    cell PLAIN `++row' `code' "`text'"
}
"#;

const VALUES: &str = r#"
matrix USED = J(11, 10, .)
local row 0
#delimit ;
foreach change in "id = id" "w = 0 in 2" "w = 3 in 2" "w = . in 5" "w = . if id == 2" "w = 0 if id == 1" "w = -2 if id == 1" "w = -1 in 7" "w = 1.5 if id == 2"
    "w = 3 if t == 4" "w = 3 if id == ." "w = 3 if t == ." {;
    foreach kind in pw fw iw {;
        foreach rest in ", failure(f)" ", failure(f) id(id)" "if ok, failure(f) id(id)" {;
            clear;
            quietly set obs 12;
            generate int id = cond(_n == 12, ., 1 + int((_n - 1) / 4));
            generate double t = cond(_n == 11, ., 2 + mod(_n - 1, 4) * 2);
            generate byte f = mod(_n, 4) == 0;
            generate byte ok = t != 4;
            generate double w = 1 + mod(id, 2);
            quietly replace w = 1 if w == .;
            quietly replace `change';
            capture stset t [`kind' = w] `rest';
            local code = _rc;
            local used = -`code';
            if `code' == 0 {;
                quietly summarize _t if _st == 1;
                local used = r(N) * 1e6 + r(sum) * 1e3;
                quietly summarize _d if _st == 1;
                local used = `used' + r(sum);
            };
            put USED `++row' `used';
        };
    };
};
#delimit cr
"#;

const AFTER: &str = r#"
matrix COX = J(24, 7, .)
matrix TEST = J(6, 10, .)
program many
    clear
    set seed 12
    quietly set obs 48
    generate byte g = mod(_n, 2)
    generate byte h = mod(_n, 3)
    generate double x = rnormal()
    generate double t = ceil(-20 * ln(runiform()) * exp(-.4 * x))
    generate byte f = runiform() < .7
    generate double odd = 1.37 + mod(_n, 5) / 7
    generate double small = .01
    generate double half = cond(_n == 1, 1.5, 1)
    generate double whole = 1 + mod(_n, 3)
    generate int id = _n
end
local row 0
foreach w in "iw = odd" "iw = small" "iw = half" "iw = whole" "pw = odd" "fw = whole" {
    foreach c in "x" "x if g, strata(h)" "i.h x" "x, tvc(i.h)" {
        quietly many
        quietly stset t [`w'], failure(f) id(id)
        quietly stcox `c' `=cond(strpos("`c'", ","), "", ",")' nolog
        matrix COX[`++row', 1] = (e(N), e(N_sub), e(N_fail), 0, e(ll), e(chi2), _b[x])
        quietly estat ic
        matrix S = r(S)
        matrix COX[`row', 4] = S[1, 1] * 1e4 + e(risk)
    }
}
* With pweights the test is the Wald test of a Cox model, and there is no other.
local row 0
foreach w in "[pw = odd]" "[pw = whole]" "[iw = odd]" "" {
    foreach c in "g" "g, strata(h)" "g h" "g if t > 3" "g in 5/40" "g, logrank" "g, cox" "g, wilcoxon" "g, tware" "g, peto" "g, fh(1 1)" "g, detail" "g, cox detail" {
        quietly many
        quietly stset t `w', failure(f)
        capture sts test `c'
        local code = _rc
        local ++row
        put TEST `row' `code'
        if `code' == 0 put TEST `row' r(chi2)*10+r(df)
    }
}
clear
ereturn clear
"#;

const OVERLAPS: &str = r#"
matrix HAND = J(3, 10, .)
matrix MANY = J(24, 5, 0)
program used
    c_local a
    forvalues i = 1/9 {
        local a `a' `=cond(_st[`i'] == 1, 1e6 * _d[`i'] + 1e3 * _t0[`i'] + _t[`i'], -1)'
    }
    c_local a `a'
end
* Subject 1 has no overlap. In subject 2 a record starts within the one before, in subject 3 one
* without a start fails first.
local row 0
#delimit ;
foreach rest in "time0(o)" "" "time0(o) exit(time .)" "time0(o) exit(failure)" "time0(o) exit(time 9)" "time0(o) origin(time 1)" "time0(o) enter(time 3)"
    "time0(o) origin(h == 1)" "time0(o) enter(h == 1) exit(time 11)" "time0(o) exit(h == 2)" "time0(o) exit(h == 2 time 8)" "time0(o) origin(min)" "time0(o) scale(2)" {;
    foreach order in "sort id t" "gsort -t id" {;
        clear;
        matrix DATA = (1, 0, 3, 0, 1 \ 1, 3, 6, 0, 0 \ 1, 8, 12, 1, 2 \ 2, 0, 5, 0, 1 \ 2, 3, 8, 0, 0 \ 2, 6, 10, 1, 2 \ 2, 10, 13, 0, 0 \ 3, ., 4, 1, 1 \ 3, 1, 9, 0, 2);
        matrix colnames DATA = id o t f h;
        quietly svmat double DATA, names(col);
        quietly `order';
        capture stset t, id(id) failure(f) `rest';
        local code = _rc;
        quietly sort id t;
        local a;
        if `code' == 0 used;
        cell HAND `++row' `code' "`a'";
    };
};
#delimit cr
forvalues seed = 1/24 {
    clear
    set seed `seed'
    quietly set obs 40
    generate int id = runiformint(1, 5)
    generate double t = runiformint(1, 60) + _n / 100
    generate double o = max(0, t - runiformint(0, 9) * cond(mod(`seed', 2), 1, 3))
    quietly replace o = . if runiform() < .05
    generate byte f = runiform() < .15
    generate byte h = runiformint(0, 9)
    local form = mod(`seed', 6)
    local rest : word `=`form' + 1' of "" "exit(time .)" "origin(h == 1)" "enter(time 5)" "exit(h == 2)" "exit(time 40)"
    capture stset t, id(id) failure(f) time0(o) `rest'
    quietly summarize _t if _st == 1
    matrix MANY[`seed', 1] = (_rc * 1000 + r(N), r(sum))
    quietly summarize _t0 if _st == 1
    matrix MANY[`seed', 3] = r(sum)
    quietly summarize _d if _st == 1
    matrix MANY[`seed', 4] = r(sum)
    capture stcox h, nolog
    if _rc == 0 capture matrix MANY[`seed', 5] = cond(abs(_b[h]) > 5, 0, _b[h])
}
ereturn clear
"#;

const SMALL: &str = r#"
matrix LEFT = J(12, 6, .)
matrix CLEAN = J(1, 10, .)
matrix OPTIONS = J(6, 10, .)
local row 0
* `mi` data without a variable of the user.
foreach s in wide mlong flong {
    foreach n in 0 5 {
        foreach m in 0 1 {
            clear
            if `n' quietly set obs `n'
            label data "My data"
            capture mi set `s'
            capture mi set M = 1
            char _dta[mine] bar
            capture mi extract `m', clear
            local code = _rc
            local label : data label
            local names : char _dta[]
            matrix LEFT[`++row', 1] = (`code', _N, c(k), c(changed), "`label'" != "", `: word count `names'')
        }
    }
}
* Only the blank is one, not the other blanks of Unicode.
local row 0
foreach u in 160 8195 12288 {
    local c = uchar(`u')
    foreach text in "a`c'b" "`c'a b`c'" "a  `c'  b" {
        local x `"`text'"'
        local y : list clean x
        local size = strlen(`"`y'"') * 100 + ustrlen(`"`y'"')
        put CLEAN `++row' `size'
    }
}
local row 0
foreach prefix in "" "mi " {
    foreach o in id failure time0 {
        foreach a in "x1" "(x1)" "((x1))" "( x1 )" "(x*1)" "((x*1))" "( x*1 )" "~x1" {
            quietly fresh
            if "`prefix'" != "" {
                quietly mi set wide
                quietly mi register imputed x3
                quietly mi set M = 1
            }
            capture `prefix'stset t, `=cond("`o'" == "failure", "", "failure(f)")' `o'(`a')
            local code = _rc
            settings
            cell OPTIONS `++row' `code' "`text'"
        }
    }
}
foreach c in "svyset id [pw = x1], strata(g)" "svyset x*1 [pw = x1], strata(g)" "svyset id [pw = x1], psu(x*1)" "stset t, failure(f=1)" "stset t, failure(f*=1)" "stset t, failure(x*3 = 3)" {
    quietly fresh
    quietly mi set wide
    quietly mi register imputed x3
    quietly mi set M = 1
    capture mi `c'
    local code = _rc
    settings
    cell OPTIONS `++row' `code' "`text'"
}
"#;

/// Both engines must print the same for `calls`.
#[track_caller]
fn printed(id: &str, calls: &str) {
    let show = format!("clear all\nprogram show\nset linesize 80\n{calls}\nend\n");
    let case = DiffCase::new(id, "run show.do\nshow\n* @OBSERVE\n")
        .with_input_file("show.do", show.into_bytes())
        .compare_stdout(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{id}: Stata and Rustata must print the same: {err}"));
}

/// `_n`, `min`, `failure` and `time` keep their meaning beside variables whose names start so.
#[test]
fn wave2c_m34_words_of_the_commands() {
    let calls = r#"
foreach style in wide mlong {
    foreach c in "stset t, failure(f) origin(min)" "stset t, id(id) failure(f) exit(failure)" "stset t, failure(f) origin(time time_var == 0)" "stset t, failure(f) enter(time (time_var == 1))" "stset t, failure(f) origin(time minu)" "stset t, failure(f) origin(tim~r==2)" "stset t, failure(f) origin(mi?)" "stset t, failure(f) id(i~d*)" "svyset _n [pw = w]" "svyset _n, strata(minu)" "svyset _nu [pw = w]" {
        clear
        quietly {
            set obs 12
            gen id = 1 + int((_n - 1) / 2)
            gen t = 3 * _n + mod(_n, 5)
            gen f = mod(_n, 3) != 0
            gen w = 1 + mod(_n, 3)
            gen _num = 1 + mod(_n, 4)
            gen minutes = 1 + mod(_n, 2)
            gen min = mod(_n, 4)
            gen failure_flag = 20
            gen time_var = mod(_n, 3)
            gen inc = cond(_n < 4, ., mod(_n * 5, 13))
            mi set `style'
            mi register imputed inc
            mi set M = 2
            if "`style'" == "wide" replace _2_inc = 9 if missing(inc)
            if "`style'" == "wide" replace _1_inc = 5 if missing(inc)
            if "`style'" == "mlong" replace inc = 1 + 4 * _mi_m if _mi_m > 0
        }
        capture mi `c'
        local text = _rc
        capture confirm variable _st
        if _rc == 0 {
            foreach v in _st _t _t0 {
                quietly summarize `v'
                local text `text' `=r(sum)'
            }
        }
        capture mi estimate: svy: mean inc
        if _rc == 0 {
            matrix V = e(V_mi)
            local text `text' `=string(V[1, 1], "%9.6f")'
        }
        display "`c': `text' `_dta[st_orig]' `_dta[st_exit]'"
    }
}
"#;
    printed("wave2c_m34_words_of_the_commands", calls);
}

/// A row without a weight or a start is not used, but its events and times count. The groups of
/// `sts test` may be text or any numbers.
#[test]
fn wave2c_m34_rows_and_groups() {
    let calls = r#"
foreach w in "[pw = w]" "[fw = w]" {
    foreach o in "origin(min)" "origin(ev==1)" "enter(ev==1)" "exit(ev==2)" "origin(time o)" "time0(o) origin(min)" "id(id) origin(min)" "scale(0) time0(o)" {
        clear
        quietly set obs 6
        gen t = 3 + mod(_n * 5, 7)
        gen f = mod(_n, 3) > 0
        gen ev = mod(_n, 3)
        gen o = cond(_n == 5, ., mod(_n, 4))
        gen id = 1 + int((_n - 1) / 2)
        gen w = cond(id == 1, 0, id)
        quietly stset t `w', failure(f) `o'
        local text
        forvalues i = 1/6 {
            local text `text' `=_st[`i']' `=_t[`i']' `=_t0[`i']',
        }
        display "`w' `o': `text'"
    }
}
gen str2 s = "hi"
gen s1 = 2
capture stset t [pw = s*1], failure(f)
display _rc
label define kept 1 "one"
mi set wide
drop _all
capture mi extract 0, clear
label list kept
clear
quietly set obs 48
gen t = 1 + mod(_n * 11, 17)
gen f = mod(_n, 5) > 0
gen g = mod(_n, 3)
gen city = cond(g == 0, "low", cond(g == 1, "mid", "High"))
gen half = g / 2 - 1
gen h = mod(_n, 2)
gen w = 1 + mod(_n, 4) / 2
foreach w in "" "[pw = w]" {
    quietly stset t `w', failure(f)
    foreach c in "city" "half" "city h" "city if city == \"low\"" "h, strata(city)" "city, strata(h)" {
        foreach o in "" "cox" {
            return clear
            capture sts test `c' `=cond(strpos(`"`c'"', ","), "", ",")' `o'
            display `"`w' `c' `o': "' _rc " " r(df) " " %9.6f r(chi2) " `r(by)' " r(p)
        }
    }
}
sts test city, noshow
sts test half h
replace w = w / 8
quietly stset t [iw = w], failure(f)
foreach o in "" wilcoxon peto {
    quietly sts test city, `o'
    display "`o'" %9.6f r(chi2)
}
capture sts test city if t < 0
display _rc " " r(chi2)
gen arm = _n > 24
replace w = cond(arm, .3 + mod(_n, 7) / 5, 1)
replace t = 30 in 1
gen str8 town = cond(g == 0, "New", cond(g == 1, "New York", "N" + char(233)))
gen str9 part = cond(g == 0, "York East", "East")
gen some = cond(g == 0, ., h)
foreach w in "" "[iw = w]" "[pw = w]" {
    quietly stset t `w', failure(f)
    foreach c in "arm" "town part" "arm, strata(town part)" "g, strata(some)" {
        capture sts test `c'
        display _rc " " r(df) %9.5f r(chi2)
    }
}
quietly stset t, failure(f)
sts test part town, noshow
"#;
    printed("wave2c_m34_rows_and_groups", calls);
}

/// Two records are left whose weights add up to one, after others with weights of a third. In
/// double, Stata's running sum is one but for rounding there, and its statistic is noise. The
/// numbers for the other data are Stata's.
#[test]
fn wave2c_m34_rounded_risk_set_of_one() {
    let check = |kind: &str, last: &str, result: &str| {
        let calls = format!(
            "clear
            quietly set obs 14
            generate a = mod(_n, 2)
            generate t = 1 + mod(_n * 5, 11)
            generate {kind} w = cond(_n < 3 | _n > 8, .5, cond(a, 2/3, 1/3))
            quietly replace t = 20 + _n in 1/{last}
            if {last} == 1 quietly replace w = 1 in 1
            quietly stset t [iw = w]
            capture sts test a
            assert {result}"
        );
        StataSession::new(std::env::temp_dir())
            .run_script(&calls)
            .unwrap_or_else(|err| panic!("{kind}, {last} left: {err}"));
    };
    check("double", "2", "_rc == 199");
    check("double", "1", "reldif(r(chi2), .0002850903) < 1e-7");
    check("float", "2", "reldif(r(chi2), .617620484) < 1e-6");
}
