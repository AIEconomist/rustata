//! Clean-room synthetic parity tests for the text of `mi estimate`, for `o.( )` in lists of
//! covariates, and for the weights of `sts test, fh()` when observations enter late.

use super::wave2c_m30_parity::compare_with;
use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

/// Both engines must print the same for `calls`, one command per line.
#[track_caller]
fn printed(id: &str, calls: &str) {
    printed_for(PEOPLE, id, calls);
}

#[track_caller]
fn printed_for(data: &str, id: &str, calls: &str) {
    let show = format!("{data}\nprogram show\nset linesize 80\n{calls}\nend\n");
    let case = DiffCase::new(
        format!("mi_estimate_{id}"),
        "run show.do\nshow\n* @OBSERVE\n",
    )
    .with_input_file("show.do", show.into_bytes())
    .compare_stdout(true);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("{id}: Stata and Rustata must print the same: {err}"));
}

#[test]
fn mi_estimate_headers() {
    printed("headers", HEADERS);
}

#[test]
fn mi_estimate_names_and_levels() {
    printed("names_and_levels", NAMES);
}

#[test]
fn mi_estimate_equations_and_ratios() {
    printed("equations_and_ratios", EQUATIONS);
}

/// A value label gives even a single level a heading, and a base alone leaves its blank line.
#[test]
fn mi_estimate_factors_with_one_row() {
    printed_for(LABELS, "factors_with_one_row", ONE_ROW);
}

/// Only the base outcome is called so, and `/lnalpha` is `lnalpha:_cons` before version 15.
#[test]
fn mi_estimate_outcomes_and_lone_parameters() {
    printed_for(LABELS, "outcomes_and_lone_parameters", LONE);
}

/// A program can store some of the results of `mi estimate` by hand.
#[test]
fn mi_estimate_replay_of_partial_results() {
    compare_with(
        "clear all\n",
        "mi_estimate_partial_results",
        PARTIAL,
        "CODES",
    );
}

#[test]
fn mi_estimate_stored_sizes_and_refused_ratios() {
    compare_with(PEOPLE, "mi_estimate_stored", STORED, "SIZES CODES");
}

/// `e(k_aux)` says how many parameters outside the model the test allows, and an omitted term allows
/// one more. `eform` is only for the first equation.
#[test]
fn mi_estimate_model_test_beside_other_parameters() {
    compare_with(
        PEOPLE,
        "mi_estimate_model_test",
        OTHERS,
        "PROGRAMS COMMANDS",
    );
}

#[test]
fn survival_omitted_groups() {
    compare_with("clear all\n", "survival_omitted_groups", OMITTED, "FITS");
}

#[test]
fn survival_late_entry_and_replays() {
    compare_with(
        "clear all\n",
        "survival_late_entry_and_replays",
        LATE,
        "CHI CODES",
    );
}

/// Forty panels of five years, with labels and names of many lengths.
const PEOPLE: &str = r#"
clear all
quietly {
    set seed 17
    set obs 200
    generate id = ceil(_n / 5)
    generate year = mod(_n - 1, 5) + 1
    generate double x = mod(_n * 37, 61) / 10 - 3
    generate double z = mod(_n * 23, 59) / 7 - 4
    generate byte g = mod(_n, 3) + 1
    generate byte sex = mod(_n * 7, 11) > 4
    generate byte arm = mod(_n * 5, 4)
    generate double y = 1 - x + z / 2 + mod(_n * 41, 53) / 9 - 3 + 3 * mod(id, 5)
    generate byte died = y > mod(_n * 13, 17) / 2
    generate byte cases = mod(_n * 11, 7) + (y > 0)
    generate byte score = 1 + (y > 2) + (y > 5)
    generate double w = 1 + mod(_n, 3) / 2
    generate psu = mod(_n, 20) + 1
    generate double days = 1 + mod(_n * 29, 31) / 3
    generate double a_really_long_variable_name = y * 3 + mod(_n * 31, 43)
    generate long wide = 1000000 * (1 + mod(_n, 5))
    generate byte ten = 9 + mod(_n, 3)
    generate double abcdefghijkl = x + mod(_n, 13)
    generate byte abcdefghijklm = mod(_n * 3, 5) > 2
    generate byte long34 = mod(_n * 5, 17) > 6
    generate double miss = x if mod(_n, 6)
    generate byte part = sex if mod(_n, 5)
    generate int kilo = 1000 + mod(_n, 2)
    label define sexes 0 "a rather long label of men" 1 "women" 1001 "beyond"
    label values sex kilo sexes
    label define arms 0 "none" 1 "low dose" 2 "high dose" 3 "all_three_of_them"
    label values arm arms
    label define long34 0 "zero" 1 "a label with exactly 34 characters"
    label values long34 long34
    mi set wide
    mi register imputed miss part
    mi impute regress miss y z, add(4)
    foreach m in 1 2 3 4 {
        replace _`m'_part = mod(_n / 5 + `m', 2) if missing(part)
    }
    mi xtset id year
    mi stset days, failure(died)
    mi svyset psu [pw = w]
}
"#;

const HEADERS: &str = r#"
mi estimate: regress y miss z
mi estimate, or level(90): logit died miss, vce(cluster id)
mi estimate: svy: regress y miss
mi estimate: xtreg y miss z, fe
mi estimate, nogroup: xtreg y miss z, re
mi estimate, notable: xtreg y miss z, mle
mi estimate, hr: stcox miss, strata(g) efron
mi estimate, notable: stcox miss
mi estimate, notable: qreg y miss, quantile(.75)
mi estimate: mean miss y, over(sex)
mi estimate: proportion g, level(99)
mi estimate, esampvaryok: total miss if miss > 0, over(sex)
mi estimate, esampvaryok noheader: regress y miss if miss > 0, vce(cluster id)
mi estimate, esampvaryok: xtreg y miss if miss > 1.5, fe vce(cluster id)
mi estimate, esampvaryok: svy, subpop(sex): mean y if miss > 1.5
mi estimate: svy, subpop(part): mean y
mi estimate, esampvaryok: mean y if part == 1"#;

const NAMES: &str = r#"
mi estimate, noheader: regress y miss i.sex##i.arm c.x#c.z x
mi estimate, noheader: regress a_really_long_variable_name miss i.g#i.sex abcdefghijkl
mi estimate, noheader: regress y miss i.long34#i.g i.g#i.ten i.wide
mi estimate, noheader: regress y miss i.g#i.abcdefghijklm c.a_really_long_variable_name#c.x 2.arm
mi estimate, noheader: regress y miss L.x L2.x x D.z i.g#c.x 2.g
mi estimate, noheader: regress y miss i.g#c.x 2.g i.g#i.sex 2.year i.g#c.x#c.x
mi estimate, noheader: regress y miss i.sex##i.long34 if !(sex & long34)
mi estimate, noheader: mean x a_really_long_variable_name, over(long34 g)
mi estimate, noheader: total miss, over(ten abcdefghijklm)
mi estimate, noheader: regress y miss i.long34#i.ten#c.x i.ten#c.x 1000000.wide i.kilo z"#;

const EQUATIONS: &str = r#"
mi estimate, rrr noheader: mlogit g i.sex miss, baseoutcome(3)
mi estimate, or noheader: ologit score miss, offset(z)
mi estimate, irr noheader: poisson cases miss z, exposure(w)
mi estimate, irr noheader: nbreg cases miss
mi estimate, noheader: xtreg y miss, mle
mi estimate, hr noheader: streg miss, distribution(weibull)
mi estimate, hr noheader: streg miss, distribution(exponential) time
mi estimate, eform("My title") noheader: logit died miss i.g
mi estimate, eform: mean miss
quietly mi estimate: logit died miss
mi estimate, or noheader
mi estimate, irr level(99) noheader
mi estimate
quietly mi estimate: streg miss, distribution(exponential) time
mi estimate, hr noheader level(99)
mi estimate, irr cmdok noheader: ztp score miss
mi estimate, noheader: gnbreg cases miss, lnalpha(z) offset(x)
mi estimate, noheader: ologit score, offset(w)
mi estimate, cmdok eform noheader: heckman y miss, select(died = z) twostep
quietly generate double sigma_u = x - z / 3
quietly generate double lnalpha = x + z / 7
mi estimate, noheader: nbreg id miss lnalpha
rename (x lnalpha) (sigma_e sigma2_u)
mi estimate, noheader: regress y miss sigma2_u sigma_u sigma_e, noconstant"#;

const STORED: &str = r#"
matrix SIZES = J(5, 8, .)
matrix CODES = J(1, 20, 0)
local at 0
foreach c in "fe" "re vce(cluster id)" "mle" "fe vce(cluster id)" {
    quietly mi estimate, esampvaryok: xtreg y miss if miss > 1.5, `c'
    local ++at
    local j 0
    foreach s in N_g_mi g_min_mi g_avg_mi g_max_mi N_mi N_clust_mi sigma_u_mi sigma_e_mi {
        matrix SIZES[`at', `++j'] = e(`s')
    }
}
quietly mi estimate, esampvaryok: mixed y miss if miss > 1.5 || id:
matrix SIZES[5, 1] = e(N_g_mi), e(g_min_mi), e(g_avg_mi), e(g_max_mi)
local at 0
foreach c in "or: regress y miss" "irr: logit died miss" "hr: poisson cases miss" "rrr: ologit score miss" "or: mlogit arm miss" "or: probit died miss" "irr: total miss" "or: svy: logit died miss" "or: svy: regress y miss" "or: quietly logit died miss" "or irr: logit died miss" "or eform(x): logit died miss" "irr cmdok: tobit y miss, ll(0)" "hr: stcox miss" "eform: regress y miss" "or: ologit score miss" "shr: stcox miss" "dots: regress y, noconstant" "or: clogit died, group(id)" {
    capture mi estimate, `c'
    matrix CODES[1, `++at'] = _rc
}
quietly mi estimate: regress y miss
capture mi estimate, or
matrix CODES[1, 20] = _rc
clear
"#;

/// Outside `#`, a bare `o.` in front of a group has no effect, but `o.x` alone leaves out `x`.
const OMITTED: &str = r#"
matrix FITS = J(56, 4, .)
quietly {
    set seed 7201
    set obs 80
    generate double x = rnormal()
    generate double y = rnormal()
    generate double z = rnormal()
    generate g = 1 + mod(_n, 3)
    generate double t = 1 + int(20 * runiform())
    generate byte f = runiform() < 0.75
    generate double w = 1 + mod(_n, 4) / 3
    local at 0
    foreach weight in "" "[pw = w]" {
        stset t `weight', failure(f)
        foreach list in "o.(x y) x y z" "o.(x y) z" "o.x z" "x o.x z" "o.(x o.y) z" "co.(x y) i.g" "o.(x y)#c.z z" {
            foreach c in "stcox `list'" "stcox `list', vce(robust)" "streg `list', distribution(weibull)" "regress t `list'" {
                capture `c'
                matrix FITS[`++at', 1] = _rc
                if _rc continue
                matrix FITS[`at', 2] = colsof(e(b))
                matrix FITS[`at', 3] = e(df_m)
                matrix FITS[`at', 4] = e(ll)
            }
        }
    }
}
clear
"#;

/// Those with small weights fail before the others enter.
const LATE: &str = r#"
matrix CHI = J(64, 2, .)
matrix CODES = J(6, 2, .)
local at 0
quietly foreach late in 0 2 {
    foreach small in 1e-5 1 1e-9 1e3 {
        foreach large in 1e6 1 {
            clear
            set obs 6
            generate g = 1 + mod(_n - 1, 2)
            generate t0 = cond(_n <= 2, 0, 1 + `late')
            generate t = cond(_n == 1, 1, cond(_n == 2, 4, 2 + _n))
            generate d = inlist(_n, 1, 3, 4)
            generate double w = cond(_n <= 2, `small', `large')
            stset t [iw = w], failure(d) time0(t0)
            foreach p in "0 1" "1 0" "1 1" ".5 .5" {
                capture sts test g, fh(`p')
                matrix CHI[`++at', 1] = _rc
                if !_rc matrix CHI[`at', 2] = r(chi2)
            }
        }
    }
}
local at 0
quietly foreach o in "show noshow clear" "show noshow" "noshow show clear" "clear" "show clear" "noshow clear" {
    clear
    set obs 8
    generate t = _n + 2
    generate f = mod(_n, 2)
    stset t, failure(f) noshow
    capture stset, `o'
    matrix CODES[`++at', 1] = _rc
    capture confirm variable _t
    matrix CODES[`at', 2] = _rc
}
clear
"#;

/// Labels on both levels, on one of them, on no level of the data, and none.
const LABELS: &str = r#"
clear all
quietly {
    set seed 91
    set obs 400
    generate double x = rnormal()
    generate double z = rnormal()
    generate double miss = x + rnormal() / 2 if mod(_n, 5)
    generate double y = 1 + x + rnormal()
    generate byte both = mod(_n, 2)
    generate byte low = both
    generate byte high = both
    generate byte other = both
    generate byte bare = both
    generate int kilo = 1000 + both
    generate byte three = mod(_n, 3)
    generate byte arm = mod(_n * 5, 3)
    generate int cases = cond(runiform() < 0.3, 0, rpoisson(exp(0.4 + 0.5 * x) * rgamma(1.2, 1 / 1.2)))
    label define both 0 "zero" 1 "one"
    label define low 0 "zero"
    label define high 1 "only_one_labelled"
    label define other 9 "nine"
    label define kilo 1000 "thousand"
    foreach v in both low high other kilo {
        label values `v' `v'
    }
    label values three low
    mi set wide
    mi register imputed miss
    mi impute regress miss x, add(3)
}
program old, eclass
    version 14
    quietly regress y miss z
    tempname b V
    matrix `b' = e(b), 0.25
    matrix `V' = (e(V), J(3, 1, 0)) \ (J(1, 3, 0), 0.01)
    foreach m in b V {
        matrix colnames ``m'' = y:miss y:z y:_cons lnsigma:_cons
    }
    matrix rownames `V' = y:miss y:z y:_cons lnsigma:_cons
    ereturn post `b' `V', obs(400) depname(y)
    ereturn scalar k_eq = 2
    if "`1'" != "" ereturn scalar k_aux = 1
    ereturn local cmd "old"
end
"#;

const ONE_ROW: &str = r#"
mi estimate, noheader: regress y miss ib1.high z
mi estimate, noheader: regress y miss i.high z
mi estimate, noheader: regress y miss i.low z
mi estimate, noheader: regress y miss i.other z
mi estimate, noheader: regress y miss i.bare z
mi estimate, noheader: regress y miss i.kilo z
mi estimate, noheader: regress y ib1.high miss i.low i.bare
mi estimate, noheader: regress y miss 0b.high z
mi estimate, noheader: regress y miss 0b.bare z
mi estimate, noheader: regress y miss 0b.arm z i.arm#c.z
mi estimate, noheader: regress y miss 0b.bare z i.bare#c.z
mi estimate, noheader: regress y 0b.high miss 0b.low 0b.both z
mi estimate, noheader: regress y miss 1.three i.both
mi estimate, noheader: regress y ib2.three miss i.arm
mi estimate, noheader: regress y miss 0o.high 1o.low z
mi estimate, noheader: regress y miss ib1.high##i.bare
label values bare nowhere
mi estimate, noheader: regress y miss i.bare z"#;

const LONE: &str = r#"
mi estimate, noheader: mlogit arm 0b.bare, noconstant
mi estimate, noheader: mlogit arm 0b.bare o.x, noconstant baseoutcome(1)
mi estimate, noheader rrr: mlogit arm o.x, noconstant baseoutcome(2)
mi estimate, noheader: mlogit arm miss ib1.high, baseoutcome(1)
mi estimate, noheader: mprobit arm 0b.bare, noconstant
version 14: mi estimate, cmdok: zinb cases miss, inflate(z)
version 14: mi estimate, cmdok noheader irr: zinb cases miss, inflate(z)
mi estimate, noheader level(90)
version 14: mi estimate, cmdok: zinb cases miss, inflate(z x)
mi estimate, cmdok: zinb cases miss, inflate(z)
mi estimate, cmdok noheader: intreg y y miss
mi estimate, cmdok noheader: old
mi estimate, cmdok noheader: old 1"#;

const PARTIAL: &str = r#"
matrix CODES = J(1, 5, .)
program partial, eclass
    matrix b = (1, 2)
    matrix colnames b = u v
    matrix V = I(2)
    matrix rownames V = u v
    matrix colnames V = u v
    ereturn post b V
    if `1' >= 1 ereturn local mi "mi"
    matrix M = (1, 2)
    if `1' >= 2 ereturn matrix b_mi = M
    matrix M = I(2)
    if `1' >= 3 ereturn matrix V_mi = M
    matrix M = (5, 6)
    if `1' >= 4 ereturn matrix df_mi = M
end
forvalues i = 0/4 {
    partial `i'
    capture mi estimate
    matrix CODES[1, `i' + 1] = _rc
}
"#;

/// The program adds an equation with slopes and lone parameters to those of `regress`.
const OTHERS: &str = r#"
program added, eclass
    syntax varlist(fv), slopes(integer) lone(integer) aux(integer) [models(integer 1) slash none cons]
    quietly regress `varlist'
    tempname b V
    matrix `b' = e(b)
    matrix `V' = e(V)
    local df = e(df_m)
    local names : colnames `b'
    local all
    foreach name of local names {
        local all `all' y:`name'
    }
    forvalues j = 1/`slopes' {
        local all `all' two:`: word `j' of x z w'
    }
    if `slopes' local all `all' two:_cons
    forvalues j = 1/`lone' {
        if "`slash'" == "" local all `all' lnp`j':_cons
        else if "`cons'" == "" local all `all' /lnp`j'
        else local all `all' /:_cons
    }
    local more = `: word count `all'' - colsof(`b')
    matrix `V' = (`V', J(rowsof(`V'), `more', 0)) \ (J(`more', colsof(`V'), 0), 0.02 * I(`more'))
    matrix `b' = `b', J(1, `more', 0.25)
    if "`none'" != "" {
        matrix `b'[1, colsof(`b')] = 0
        matrix `V'[rowsof(`V'), rowsof(`V')] = 0
    }
    matrix colnames `b' = `all'
    matrix colnames `V' = `all'
    matrix rownames `V' = `all'
    ereturn post `b' `V', obs(200) depname(y)
    if `aux' ereturn scalar k_aux = `aux'
    if `models' ereturn scalar k_eq_model = `models'
    ereturn scalar df_m = `df'
    ereturn local cmd "added"
end
matrix PROGRAMS = J(61, 5, .)
matrix COMMANDS = J(16, 5, .)
local at 0
quietly foreach list in "miss z" "miss z o.x" {
    foreach shape in "slopes(0) lone(2)" "slopes(1) lone(1)" "slopes(2) lone(2)" "slopes(3) lone(1)" "slopes(0) lone(2) slash" "slopes(1) lone(1) slash" "slopes(0) lone(1) slash none" {
        foreach aux in 0 1 2 3 {
            local ++at
            capture mi estimate, cmdok: added y `list', `shape' aux(`aux')
            matrix PROGRAMS[`at', 1] = _rc
            if _rc continue
            matrix PROGRAMS[`at', 2] = e(df_m_mi), e(F_mi), e(df_r_mi), e(p_mi)
        }
    }
}
quietly foreach shape in "slopes(0) lone(1) aux(1) models(0)" "slopes(0) lone(2) aux(0) models(0)" "slopes(1) lone(1) aux(1) models(0)" "slopes(2) lone(2) aux(2) models(2)" {
    capture mi estimate, cmdok eform: added y miss z, `shape'
    matrix T = r(table)
    matrix PROGRAMS[`++at', 1] = _rc, colsof(T), T[9, 1], T[9, colsof(T)], T[1, colsof(T)]
}
quietly capture mi estimate, cmdok: added y miss z, slopes(0) lone(1) aux(0) slash cons
matrix PROGRAMS[`++at', 1] = _rc, e(df_m_mi), e(F_mi), e(df_r_mi), e(p_mi)
local at 0
quietly foreach c in "nbreg cases miss" "tobit y miss, ll(0)" "ologit score miss" "gnbreg cases miss, lnalpha(z)" "zip cases miss, inflate(z)" "zinb cases miss, inflate(z)" "heckman y miss, select(died = z)" "xttobit y miss, ll(0)" "xtlogit died miss, re" "streg miss, distribution(weibull)" "streg miss, distribution(loglogistic)" "streg miss o.z, distribution(loglogistic)" "streg miss, distribution(lognormal)" "streg miss, distribution(weibull) ancillary(z)" "meologit score miss || id:" "biprobit died sex miss" {
    capture mi estimate, cmdok: `c'
    matrix COMMANDS[`++at', 1] = _rc
    if !_rc matrix COMMANDS[`at', 2] = e(df_m_mi), e(F_mi) < .
}
clear
"#;
