//! Functions whose value in a row depends on more than the arguments: random numbers in the order
//! of the rows, elements of a matrix, ranges of time, and texts repeated as often as a row says.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

const DATA: &str = r#"
clear
set obs 40
generate byte k = mod(_n, 7) - 1
generate byte g = ceil(_n / 11)
generate double x = cond(mod(_n, 11) == 0, ., (_n - 18) / 2)
generate double p = _n / 41
generate str4 s = substr("abcdefg", k + 1, mod(_n, 4))
"#;

/// Compares the data that the case leaves and what it prints.
fn check(name: &str, script: &str) {
    let case = DiffCase::new(name, format!("{DATA}{script}\n* @OBSERVE\n"));
    let case = case.compare_dataset(true).compare_stdout(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{}: {err}", case.case_id));
}

/// Several draws in one row, draws that a row skips, and draws on both sides of `if`. The state of
/// the generator afterwards shows a draw too many.
#[test]
fn random_numbers_in_the_order_of_the_rows() {
    check(
        "random_numbers_in_the_order_of_the_rows",
        r#"
set seed 4711
local k 0
quietly foreach call in "runiform() + rt(5)" "rnormal() * rnormal(x, 2)" "cond(x > 0, rpoisson(4), rgamma(2, 3))" "cond(runiform() < .3, ., rnormal())" "rnormal(rnormal(), runiform())" "runiform(x, 3)" "rnormal(1, k)" "rnormal(2, 0)" "runiformint(k, 5)" "rbinomial(9, p)" "rbinomial(k, .3)" "rchi2(k)" "rbeta(p, p)" "rbeta(2, 3)" "rnbinomial(3, p)" "rhypergeometric(20, 8, k)" "rweibull(2, x)" "rlogistic()" "max(runiform(), rexponential(2), p)" "inlist(rpoisson(1), 0, rpoisson(1), 3)" "x + (k > 2) * runiform()" {
    local ++k
    generate double v`k' = `call'
    noisily display "`call' " substr("`c(rngstate)'", -24, .)
    generate float w`k' = `call' if k > 1 in 7/38
    noisily display substr("`c(rngstate)'", -24, .)
}
quietly {
    replace v1 = rnormal() if runiform() < .5
    noisily display substr("`c(rngstate)'", -24, .)
    replace v2 = 7 if rnormal(x) > 0
    noisily display substr("`c(rngstate)'", -24, .)
    replace v2 = runiform() if v2 > 1 in 5/27
    replace w1 = rpoisson(3) if rnormal() > x
    bysort g: replace w2 = runiform() + _n if _n > 3
    bysort g: generate double grouped = rgamma(_n, 2) / _N
    generate byte whole = rpoisson(60) * 3
    replace whole = rpoisson(500) if runiform() < .2
}
count if runiform() < .5
count if rchi2(3) > 2 & x < 5
quietly summarize p if runiform() < p
display r(N) " " %21x r(max)
display substr("`c(rngstate)'", -24, .)
capture generate v = rnormal(1, 2, 3)
display _rc " " substr("`c(rngstate)'", -24, .)
capture generate v = rpoisson("a")
display _rc " " substr("`c(rngstate)'", -24, .)
quietly keep if runiform() < .8
display _N " " substr("`c(rngstate)'", -24, .)
"#,
    );
}

/// The place depends on the row: missing, a fraction, outside of the matrix, or a name. The matrix
/// changes between the statements.
#[test]
fn elements_of_a_matrix_by_row() {
    check(
        "elements_of_a_matrix_by_row",
        r#"
matrix M = (1, 2.5, .a \ -4, 5, 6 \ 7, 8, .)
matrix colnames M = one two three
matrix row = (3, 1, 4, 1, 5)
quietly regress p x
local k 0
quietly foreach call in "M[1, k]" "M[k, 2]" "M[k, k]" "row[1, k + 1]" "row[1, k / 2 + .75]" "M[k, x]" "el(M, k, 2)" "el(M, 2, x)" "el(row, 1, _n)" "e(b)[1, k]" "el(e(V), k, k)" "M[1, k] + M[2, k] * x" "cond(k > 2, M[3, 1], M[1, k])" "M[1 + (x > 0), 1 + (p > .5)]" {
    local ++k
    capture generate double v`k' = `call'
    noisily display "`call' " _rc
}
generate double total = 0
quietly forvalues i = 1/4 {
    matrix M[1, 2] = `i' * 10
    replace total = total + M[1, k] if M[1, k] < 35
    count if M[1, k] > 25
    noisily display r(N)
    matrix row = row, `i'
    count if row[1, 5 + k] < .
    noisily display r(N)
}
"#,
    );
}

/// Bounds are read with the format of the time variable, and either can be left out.
#[test]
fn ranges_of_time_by_row() {
    check(
        "ranges_of_time_by_row",
        r#"
generate int t = 4 * _n + 80
generate int back = 250 - 4 * _n
local k 0
quietly foreach time in "t %td 1apr1960 1jul1960" "t %tq 1985q1 1999q3" "back %tm 1970m1 1975m6" "t %9.0g 100 150" "back %ty 120 180" {
    tokenize `time'
    format `1' `2'
    tsset `1'
    foreach range in "`3', `4'" "`4', `3'" ", `4'" "`3', " {
        local ++k
        generate byte v`k' = tin(`range')
        count if twithin(`range')
        noisily display "`range' " r(N)
        summarize x if tin(`range') & k > 1
        noisily display %21x r(sum)
        replace p = p + 1 if twithin(`range')
    }
}
quietly foreach time in t back t {
    tsset `time', yearly
    count if tin(120, 150)
    noisily display r(N)
}
"#,
    );
}

/// A missing time is later than every other one, so that it is in a range without an end. Outside of
/// rows the first one counts, as for a variable.
#[test]
fn ranges_of_time_without_an_end() {
    check(
        "ranges_of_time_without_an_end",
        r#"
generate byte id = 1 + (_n > 20)
bysort id: generate int t = _n
generate double y = x + mod(_n * 5, 3)
quietly replace t = . in 20
quietly replace t = .b in 40
quietly tsset id t
local k 0
quietly foreach range in "17, " ", 3" ", " "" " " "-3, " "19.5, " "2, 18" "200, " "-1.7e308, " ", 8.9e307" {
    local ++k
    generate byte in`k' = tin(`range')
    generate byte within`k' = twithin(`range')
    count if tin(`range')
    noisily display "tin(`range') " r(N) _continue
    count if !twithin(`range') & id == 2
    noisily display " " r(N) _continue
    by id: count if twithin(`range')
    noisily display " " r(N) _continue
    capture assert tin(`range')
    noisily display " assert " _rc _continue
    capture assert tin(`range') if t < .
    noisily display " " _rc _continue
    capture assert x < 5 if twithin(`range')
    noisily display " " _rc _continue
    capture assert _N == 40 if twithin(`range'), null
    noisily display " " _rc _continue
    capture by id: assert tin(`range')
    noisily display " " _rc _continue
    noisily display " first " tin(`range') twithin(`range')
}
quietly foreach range in "17, " "2, 18" ", " "9, " {
    regress y x if tin(`range')
    noisily display e(N) " " %9.6f _b[x]
    regress y L.x if twithin(`range')
    noisily display e(N) " " %9.6f _b[L.x]
    summarize y if tin(`range') in 5/33
    noisily display r(N) " " r(sum)
}
quietly replace p = p + 1 if tin(18, )
quietly replace p = -p if !twithin(3, ) | tin(, 1)
egen late = total(x * tin(15, )), by(id)
egen latest = max(y) if twithin(15, ), by(g)
generate byte gone = missing(t)
quietly foreach order in "t id" "-t id" "-gone t" {
    gsort `order'
    noisily display "first " t[1] " " tin(9, ) tin(1, 40) tin() _continue
    if tin(9, ) noisily display " late" _continue
    scalar both = 2 * tin(9, ) + tin(1, 40)
    local strict = twithin(9, )
    noisily display " " both " `strict' " cond(tin(, 9), "early", "not early")
}
gsort -id t
quietly foreach range in "., " ", ." "1.7e308, " "abc, " "2" "2, 3, 4" "k, " `""2", 3"' {
    capture count if tin(`range')
    noisily display `"`range' "' _rc
}
quietly foreach call in "TIN(2, 5)" "Tin(2, )" "TWITHIN()" "tWithin(, 5)" {
    capture count if `call'
    noisily display "`call' " _rc _continue
    capture assert `call'
    noisily display " " _rc _continue
    capture generate wrong = `call'
    noisily display " " _rc
}
quietly tsset, clear
capture count if tin(2, )
display _rc
quietly generate day = _n
quietly tsset day, daily
quietly replace day = . in 3
capture assert tin(01jan1960, 31dec1960)
display _rc
capture assert tin(01jan1960, )
display _rc
capture assert tin(01jan1960, 31dec1960) | missing(day)
display _rc
quietly tostring day, generate(text)
quietly drop day
rename text day
capture count if tin(01jan1960, )
display _rc
"#,
    );
}

#[test]
fn texts_repeated_by_row() {
    check(
        "texts_repeated_by_row",
        r#"
local k 0
quietly foreach call in "s * 2" "3 * s" "s * 0" "s * -1" "s * 1.9" "s * k" "k * s" "s * x" "s * ." "(s + s) * k" "s * k * 2" "s * (k > 2)" "s * s" "s * 2 == s + s" {
    local ++k
    capture generate v`k' = `call'
    noisily display `"`call' "' _rc
}
generate padded = "0" * (6 - strlen(s)) + s
generate both = s * k + "-" * (x > 0) + s
generate str3 short = s * k
generate upper = upper(s * 2)
generate count = strlen(s * 3)
replace s = "." * (3 - strlen(s)) + s if k > 1
"#,
    );
}
