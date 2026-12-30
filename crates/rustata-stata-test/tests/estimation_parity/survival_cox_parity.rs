//! Clean-room synthetic parity tests for Cox models with groups that have no failures, the weights of
//! `sts test, fh()` with late entry, and expressions that count rows in the options of `stset`.

use super::wave2c_m30_parity::compare_with;
use rustata_kernel::session::StataSession;

/// `row M # numbers` fills a row of `M`.
const START: &str = r#"clear all
program row
    gettoken into 0 : 0
    gettoken at 0 : 0
    local j 0
    foreach x of local 0 {
        matrix `into'[`at', `++j'] = `x'
    }
end
"#;

#[test]
fn survival_cox_groups_without_failures() {
    compare_with(
        START,
        "survival_cox_groups_without_failures",
        COX,
        "FITS TESTS STEPS",
    );
}

#[test]
fn survival_cox_efron_tvc_and_strata() {
    compare_with(
        START,
        "survival_cox_efron_tvc_and_strata",
        TIES,
        "FITS OFFSET",
    );
}

#[test]
fn survival_cox_units_and_options() {
    compare_with(START, "survival_cox_units_and_options", UNITS, "FITS CODES");
}

#[test]
fn survival_cox_late_entry_weights() {
    compare_with(START, "survival_cox_late_entry_weights", LATE, "CHI SMALL");
}

#[test]
fn survival_cox_stset_rows() {
    compare_with(START, "survival_cox_stset_rows", ROWS, "TIMES CODES");
}

/// All at risk fail at 3, and others enter then. Whether the estimate is zero from there on is a
/// matter of rounding, unless the weights add up exactly.
#[test]
fn survival_cox_weights_whose_rounding_decides() {
    for (weight, test, rc) in [
        ("g", "fh(0 1)", 0),
        ("g / 4", "fh(0 1)", 0),
        ("g * .37", "fh(0 1)", 199),
        ("g * .37", "fh(1 0)", 199),
        ("g * .37", "fh(0 0)", 0),
        ("g * .37", "peto", 0),
    ] {
        let script = format!(
            "set obs 14\ngenerate g = 1 + mod(_n, 2)\ngenerate t = cond(_n < 7, 1 + mod(_n, 3), 5 + mod(_n, 4))\n\
             generate t0 = cond(_n < 7, 0, 3)\ngenerate double w = {weight}\n\
             stset t [iw = w], failure(t) time0(t0)\nsts test g, {test}\n"
        );
        let result = StataSession::new(".").run_script(&script);
        let got = result.map_or_else(|error| error.rc(), |done| done.rc);
        assert_eq!(got, rc, "{weight} {test}");
    }
}

/// Whether the level without failures counts in `e(df_m)` hangs on the last bits of the sums.
const COX: &str = r#"
matrix FITS = J(80, 3, .)
matrix TESTS = J(14, 2, .)
matrix STEPS = J(24, 3, .)
local fit 0
local test 0
quietly forvalues seed = 1/10 {
    clear
    set seed `seed'
    set obs `=20 + 9 * `seed''
    generate g = 1 + int(`=3 + mod(`seed', 3)' * runiform())
    generate double x = rnormal()
    generate s = 1 + int(2 * runiform())
    generate t = 1 + int(`=cond(mod(`seed', 2), 15, 300)' * runiform())
    generate t0 = int(t * runiform() * .7)
    generate f = runiform() < .8 & g != 1 + mod(`seed', 3)
    generate w = 1 + int(3 * runiform())
    if mod(`seed', 3) == 0 stset t, failure(f) time0(t0)
    if mod(`seed', 3) == 1 stset t, failure(f)
    if mod(`seed', 3) == 2 stset t [fw = w], failure(f)
    foreach c in "i.g" "i.g x" "ib2.g x" "i.g x, strata(s)" "i.g, vce(robust)" "i.g x, iterate(2)" "i.g##c.x" "x" {
        stcox `c'
        local chi = cond(strpos("`c'", "robust"), 0, e(chi2))
        row FITS `++fit' `chi' e(df_m)+10*e(rank)+100*e(converged) e(ll)
    }
    if mod(`seed', 3) != 2 {
        foreach c in "" "strata(s)" {
            sts test g, cox `c'
            row TESTS `++test' r(chi2) r(df)
        }
    }
}
* the scale of a covariate decides whether a step is small enough to be the last
clear
set seed 3
set obs 40
generate double x = rnormal()
generate t = 1 + int(30 * runiform())
quietly stset t
local step 0
quietly foreach k in 1e-6 1 1e4 1e5 1e6 1e8 {
    generate double z = x * `k'
    forvalues i = 0/3 {
        stcox z, iterate(`i')
        row STEPS `++step' e(ll) _b[z]*`k' e(converged)
    }
    drop z
}
clear
"#;

/// The same with Efron ties and `tvc()`, with strata below zero, and with `pweight`s. An offset that
/// drowns the risk set of the later times must not end the fit.
const TIES: &str = r#"
matrix FITS = J(48, 3, .)
matrix OFFSET = J(5, 2, .)
local fit 0
quietly forvalues seed = 1/8 {
    clear
    set seed `=40 + `seed''
    set obs `=24 + 8 * `seed''
    generate g = 1 + int(3 * runiform())
    generate double x = rnormal()
    generate s = int(4 * runiform()) - 2
    generate t = 1 + int(`=cond(mod(`seed', 2), 12, 300)' * runiform())
    generate t0 = int(t * runiform() * .7)
    generate f = runiform() < .8 & g != 1 + mod(`seed', 3)
    generate double w = .5 + runiform()
    stset t, failure(f) time0(t0)
    foreach c in "i.g x, efron" "i.g x, efron strata(s)" "i.g x, strata(s)" "i.g, tvc(x)" "x, tvc(i.g) efron texp(ln(_t))" {
        stcox `c'
        row FITS `++fit' e(chi2) e(df_m)+10*e(rank)+100*e(converged) e(ll)
    }
    stset t [pw = w], failure(f)
    stcox i.g x
    row FITS `++fit' 0 e(df_m)+10*e(rank)+100*e(converged) e(ll)
}
clear
quietly {
    set obs 20
    generate t0 = cond(_n < 5 | _n == 20, 0, 5)
    generate t = cond(_n < 5, 3, cond(_n == 20, 30, 5 + _n))
    generate double x = mod(_n, 3) - 1
    generate double off = 0
    generate f = mod(_n, 2)
    stset t, failure(f) time0(t0)
    local at 0
    foreach k in 5 20 38 {
        replace off = `k' if _n < 5
        stcox x, offset(off)
        row OFFSET `++at' _b[x] e(ll)
    }
    set obs 30
    replace t0 = cond(_n < 5 | _n == 30, 0, 5)
    replace t = cond(_n < 5, 3, cond(_n == 30, 40, 5 + _n))
    replace x = mod(_n, 3) - 1
    replace f = mod(_n, 2)
    generate double z = mod(_n, 5) - 2
    replace off = 45 * (_n < 5)
    stset t, failure(f) time0(t0)
    foreach c in "x, offset(off)" "x, tvc(z) offset(off) efron" {
        stcox `c'
        row OFFSET `++at' _b[x] e(ll)
    }
}
clear
"#;

/// Calendar years, variables in units of a billion, tied failures with weights and `tvc()`, a single
/// failure, `o.x` before `x`; the options of `stset` alone.
const UNITS: &str = r#"
matrix FITS = J(16, 2, .)
matrix CODES = J(1, 3, 0)
local fit 0
quietly {
    set obs 60
    set seed 501
    generate double x = rnormal()
    generate double z = rnormal()
    generate double big = 1e9 * x
    generate year = 2000 + int(11 * runiform())
    generate g = 1 + int(3 * runiform())
    generate t = 1 + int(15 * runiform())
    generate t0 = int(t * runiform() * .5)
    generate f = g != 3 & runiform() < .75
    generate double w = .5 + runiform()
    generate one = _n == 7
}
quietly foreach how in "t, failure(f) time0(t0)" "t [iw = w], failure(f) time0(t0)" "t [pw = w], failure(f) time0(t0)" "t, failure(one)" {
    stset `how'
    local models `""i.g, tvc(x)" "x z, tvc(z)" "x z, tvc(z) iterate(1)""'
    if strpos("`how'", "t, f") local models `"`models' "o.x x z, vce(robust)" "year z" "z, tvc(year)" "big z" "z, tvc(big) efron""'
    if strpos("`how'", "one") local models `""i.g" "i.g, tvc(z)""'
    foreach model of local models {
        stcox `model'
        row FITS `++fit' e(chi2) e(df_m)+10*e(rank)+100*e(converged)
    }
}
local at 0
quietly foreach o in s sho show no nos noshow c clear "show noshow" "noshow noshow" "show show" "clear(1)" "show(1)" "noshow show" "id(g)" "s noshow" "show clear" "time0(t0)" {
    local k = 1 + int(`at++' / 6)
    stset t, failure(f) noshow
    capture stset, `o'
    local show : char _dta[st_show]
    matrix CODES[1, `k'] = 10 * CODES[1, `k'] + 2 * !_rc + ("`show'" == "noshow")
}
clear
"#;

/// Records enter at failure times, and in every third data set all at risk fail before others enter.
const LATE: &str = r#"
matrix CHI = J(18, 8, .)
quietly forvalues seed = 1/18 {
    clear
    set seed `seed'
    set obs `=14 + 3 * mod(`seed', 5)'
    generate g = int(`=2 + mod(`seed', 2)' * runiform())
    generate s = 1 + int(2 * runiform())
    generate t = 1 + int(12 * runiform())
    generate f = runiform() < .6
    generate t0 = cond(runiform() < .5, int(t * runiform()), 0)
    generate w = 1 + int(3 * runiform())
    if mod(`seed', 3) == 0 {
        replace f = 1 if t == 3
        replace t = 3 if t < 3 & mod(_n, 3) == 0
        replace f = 1 if t == 3
        replace t0 = 3 + int((t - 3) * runiform()) if t > 3
    }
    if mod(`seed', 2) stset t, failure(f) time0(t0)
    else stset t [iw = w], failure(f) time0(t0)
    local at 0
    foreach o in "fh(0 0)" "fh(0 1)" "fh(1 0)" "fh(1 1)" "fh(.5 2)" "fh(0 1) strata(s)" "fh(1 .5) strata(s)" "peto" {
        sts test g, `o'
        matrix CHI[`seed', `++at'] = r(chi2)
    }
}
* few and small weights at risk are not the same as none
matrix SMALL = J(1, 3, .)
clear
quietly {
    set obs 8
    generate g = mod(_n, 2)
    generate t = cond(_n < 3, _n, cond(_n < 5, 3, cond(_n < 7, _n, 7)))
    generate f = !inlist(t, 3, 7)
    generate t0 = 2 * (_n > 4)
    generate double w = cond(_n > 4, .3, cond(_n > 2, 3e-7, 1e-7))
    stset t [iw = w], failure(f) time0(t0)
    local at 0
    foreach o in "fh(1 0)" "fh(0 1)" "peto" {
        sts test g, `o'
        matrix SMALL[1, `++at'] = r(chi2)
    }
}
clear
"#;

/// With `id()` an expression sees the rows of a subject that are in the `if` sample, by time.
const ROWS: &str = r#"
matrix TIMES = J(40, 3, .)
matrix CODES = J(2, 23, .)
set obs 40
set seed 9
generate id = 1 + int((_n - 1) / 4)
generate u = runiform()
sort u
generate t = 3 + 2 * _n
replace u = runiform()
sort u
generate f = mod(_n, 3) > 0
generate big = _n > 11
generate sel = mod(_n, 7) > 0
replace t = . in 5
generate o1 = 1
generate o2 = 2
scalar half = .5
scalar word = "half"
local at 0
quietly foreach q in "" "id(id)" {
    foreach s in "" "if sel" {
        foreach e in _n _N-2 "_n / 4" "sum(big)" "t[_n-1] / 50" "t[1] / 9" "f[_N] + 1" half "half * _n" "cond(1, sum(big), 0)" {
            local ++at
            local j 0
            foreach k in origin enter exit {
                stset t `s', failure(f) `q' `k'(time `e')
                generate double all = _n * (_t0 + 3 * _t + 7 * _d) if _st
                summarize all
                matrix TIMES[`at', `++j'] = r(sum)
                drop all
            }
        }
    }
}
local at 0
quietly foreach c in "t, failure(f) failure(f)" "t, failure(f) f(big)" "t, id(id) id(id)" "t, noshow noshow" "t, origin(time o1) origin(time o1)" "t, scale(2) scale(2)" "t, enter(time o1) enter(time o2)" "t, exit(time 9) exit(time 9)" "t, noshow show" "t, time0(o1) time0(o1)" "t, origin(time o*)" "t, enter(time o*)" "t, exit(time o*)" "t, origin(time o1 +)" "t, origin(time *)" "t, origin(time nosuch)" "t, origin(time half)" "t, origin(time _pi)" "t, origin(time o1)" "t, origin(time word)" "t, origin(time _cons)" ", noshow noshow" ", clear clear" {
    capture stset `c'
    matrix CODES[1, `++at'] = _rc
    summarize _t
    matrix CODES[2, `at'] = r(sum)
}
clear
"#;
