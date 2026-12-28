//! Clean-room synthetic parity tests for the grammar and the error codes of `mi`, the model test of
//! `mi estimate`, the macro functions `: all globals`, `: all scalars` and `: all matrices`, and the
//! steps of the optimizer.

use super::wave2c_m30_parity::{DATA, compare_with};
use rustata_kernel::session::StataSession;

#[test]
fn wave2c_m32_grammar() {
    compare_with(DATA, "wave2c_m32_mi_grammar", GRAMMAR, "GW GL GF");
}

#[test]
fn wave2c_m32_estimate_options() {
    compare_with(DATA, "wave2c_m32_mi_options", OPTIONS, "OPT GONE");
}

#[test]
fn wave2c_m32_model_tests() {
    compare_with(DATA, "wave2c_m32_mi_tests", TESTS, "TEST EFORM MORE");
}

/// The standard deviations at the end have the names of equations, and an outcome can have them too.
#[test]
fn wave2c_m32_printed_deviations() {
    let mut session = StataSession::new(std::env::temp_dir());
    let data = "set seed 5\nset obs 60\ngenerate g = ceil(_n / 6)\ngenerate double x = rnormal()\n\
        generate double sigma_e = x + rnormal()\nreplace x = . in 1/5\nmi set wide\nmi xtset g\n\
        mi register imputed x\nmi impute regress x = sigma_e, add(2)\n";
    session.run_script(data).unwrap();
    // The old version of `xttobit` prints a test for them.
    for (command, tested) in [
        ("xtreg sigma_e x, mle noconstant", false),
        ("xtreg sigma_e x, mle", false),
        ("version 14: xttobit sigma_e x, ll(-9)", true),
    ] {
        let (old, model) = command
            .split_once(": ")
            .unwrap_or(("version 19.5", command));
        let command = format!("{old}: mi estimate, cmdok eform: {model}");
        let lines = session.output().lines().count();
        session.run_script(&command).unwrap();
        let printed = session.output().lines().skip(lines);
        let row = printed.filter(|line| line.contains("sigma_e:_cons")).last();
        let cells = row.and_then(|row| row.split_once('|')).unwrap().1;
        let cells: Vec<&str> = cells.split_whitespace().collect();
        let check = format!(
            "assert reldif({}, e(b_mi)[1, colsof(e(b_mi))]) < 1e-7",
            cells[0]
        );
        assert_eq!(cells[2] != ".", tested, "{command}");
        session.run_script(&check).expect(&command);
    }
}

#[test]
fn wave2c_m32_all_names() {
    compare_with("clear all", "wave2c_m32_all_names", NAMES, "ALL CODES");
}

/// Without residuals a robust variance stops. The path along a curved ridge needs Stata's last bit.
#[test]
fn wave2c_m32_exact_fit_and_steps() {
    compare_with(
        "clear all",
        "wave2c_m32_exact_fit_and_steps",
        STEPS,
        "FIT RIDGE",
    );
}

const GRAMMAR: &str = r#"
matrix ROW = J(1, 5, .)
program grid
    gettoken into 0 : 0
    gettoken row 0 : 0
    state ROW 1 `0'
    matrix `into'[`row', 1] = (ROW[1, 1] * 10 + c(changed), ROW[1, 4] * 1000 + ROW[1, 5])
end
foreach s in wide mlong flong {
    local S = cond("`s'" == "wide", "GW", cond("`s'" == "mlong", "GL", "GF"))
    matrix `S' = J(65, 2, .)
    local row 0
    quietly ready `s' `flong'
    generate str3 name = "n" + string(g)
    quietly mi passive: generate double pas = x * 2
    tempfile start
    quietly save `start'
    foreach c in "xtset x*" "xtset pa*" "xtset name" "xtset g x*" "svyset x*" "svyset g [pw = x*]" "stset x*" "stset y, failure(x*)" "xtset nosuch" "xtset g id" "tsset id" "register imputed name" "register passive name" "register regular name" "register imputed name z" "register imputed nosuch" "register imputed" "register imputed z z" "register regular z z" "register passive y y" "register imputed z" "unregister pas p*" "unregister nosuch" "unregister pa" "unregister z" "set" "set M" "set M = 5" "set M+= 1" "set M=2" "set M += 1" "set M+=1" "set M += -1" "set M -= 5" "set M = -1" "set foo" "passive: replace pa = x * 3" "passive: replace x = 1" "passive: replace nosuch = 3" "passive: replace pas = 3 in 1/5" "passive: generate q = 1 in 1/5" "passive: bysort g (id): generate q = _n" "passive: by g (id): generate q = _n" "passive: by id: replace pa = _N + x" "svyset g*" "register regular z z*" "stset y, id(p*)" "svyset g, strata(p*)" "unregister x pas" "passive: drop z" "passive: summarize x" "passive, foo: generate q = 1" "passive: generate q = nosuch" "passive: replace pas" "passive:" "xeq 1:" "xeq 1: ; generate q = 1" "xeq 1: generate q = 1;" "xeq 1: drop _mi_id" "xeq: clear" "xeq: keep id" "xeq a: generate q = 1" "xeq, foo: generate q = 1" {
        use `start', clear
        grid `S' `++row' mi `c'
    }
    use `start', clear
    grid `S' `++row' mi xeq 1: generate q = 1; generate p = strpos("a;b", ";")
    use `start', clear
    grid `S' `++row' mi passive: generate str5 t = "a"
}
"#;

const OPTIONS: &str = r#"
matrix OPT = J(27, 4, .)
local row 0
quietly ready mlong `flong'
foreach o in "imputations(1 2) nimputations(2)" "imputations(1 1 2)" "imputations(1 2) imputations(1 3)" "nimputations(2) nimputations(3)" "imputations(0 1)" "imputations(1)" "imputations(1 4)" "imputations(3 1)" "nimputations(1)" "nimputations(4)" "nimputations(0)" "nimputations(-1)" "nimputations(2)" "imputations(a)" "imputations(1,2)" "post post" "dots dots" "level(90) level(95)" "cmdok cmdok" "nosmall nosmall" "or or" "or irr" "noupdate noupdate" "nocitable nocitable" "level(9)" "esample(q r)" "esample(z)" {
    ereturn clear
    capture mi estimate, `o': regress y x z
    matrix OPT[`++row', 1] = (_rc, e(M_mi), e(F_mi), c(k))
    capture drop q
}
matrix GONE = J(60, 1, .)
local row 0
foreach s in wide flong {
    foreach first in "xtset g id" "xtset id" "svyset g [pw = cl]" "stset cl, failure(d)" "stset cl, failure(d) id(id)" {
        foreach gone in id g cl _t _st _d {
            quietly ready `s' `flong'
            quietly mi `first'
            capture drop `gone'
            capture mi estimate: regress y x z
            matrix GONE[`++row', 1] = _rc
        }
    }
}
"#;

const TESTS: &str = r#"
matrix TEST = J(31, 4, .)
matrix EFORM = J(8, 3, .)
local row 0
quietly ready flong `flong'
quietly mi xtset cl
generate double y2 = y + 1
generate double t = exp(z / 2 + mod(id * 7, 11) / 5)
quietly mi stset t, failure(d)
foreach c in "regress y x z" "regress y" "xtreg y x z, mle" "xtreg y x z, re" "xtreg y x z, fe" "xtlogit d x z" "xtpoisson n x z" "nbreg n x z" "gnbreg n x z, lnalpha(z)" "glm n x z, family(poisson)" "truncreg y x z, ll(-3)" "tobit y x z, ll(0)" "intreg y y2 x z" "ologit o x z" "mlogit o x z" "logit d x z" "cloglog d x z" "clogit d x z, group(cl)" "qreg y x z" "areg y x z, absorb(g)" "mean y x" "total y x" "proportion o" "mixed y x z || cl:" "melogit d x z || cl:" "stcox x z" "streg x z, distribution(weibull)" "ivregress 2sls y z (x = b)" "sureg (y x z) (n z)" "zip n x z, inflate(z)" "biprobit d b x z" {
    ereturn clear
    capture mi estimate, cmdok: `c'
    local code = _rc
    * The engines integrate with other points: one digit of these statistics is the same.
    local round = cond(strpos("xtlogit xtpoisson gnbreg melogit", "`: word 1 of `c''"), .1, 1e-9)
    matrix TEST[`++row', 1] = (`code', e(k_eq_model_mi), e(df_m_mi), round(e(F_mi), `round'))
}
local row 0
foreach c in "mlogit o x z" "ologit o x z" "poisson n x z" "mean y x" {
    foreach o in level(90) eform {
        quietly mi estimate, `o': `c'
        matrix T = r(table)
        mata: st_matrix("two", (digest(invtokens(st_matrixcolstripe("T")[., 2]')), quadsum(editmissing(st_matrix("T")[(1, 2, 5), .], 0))))
        matrix EFORM[`++row', 1] = (colsof(T), two)
    }
}
* The first of two levels or the last one, a test with terms that drop out, names like a parameter.
matrix MORE = J(32, 1, .)
local row 0
foreach o in "level(95) level(90)" "level(80) level(90)" "level(90) level(80) level(95)" "level(95) level(90) level(90)" {
    foreach c in ": regress y x z" "" {
        capture mi estimate, `o'`c'
        matrix MORE[`++row', 1] = cond(_rc, _rc, r(level))
    }
}
foreach c in "x z, inflate(o.b)" "x z, inflate(z o.b)" "x z o.b, inflate(z)" "x z o.b, inflate(z b)" "x i.o, inflate(z)" "x z b, inflate(z) vce(cluster g)" "x z b, inflate(z) vce(cluster cl)" {
    quietly mi estimate, cmdok: zip n `c'
    matrix MORE[`++row', 1] = round(e(F_mi), 1e-4)
}
foreach name in sigma_e sigma_u lnsigma {
    foreach y in d y {
        rename `y' `name'
        quietly mi estimate`=cond("`y'" == "d", ", or: logit", ": glm")' `name' x z
        matrix T = r(table)
        matrix MORE[`++row', 1] = T[1, 1] + T[3, 1]
        rename `name' `y'
    }
}
* Fewer sampling units than slopes, clusters that vary by imputation, equations named like a parameter.
quietly mi svyset g
foreach c in "regress y x z b i.o" "logit d x z b" "poisson n x z b" "fracreg logit d x z b" "regress y" {
    quietly mi estimate, cmdok: svy: `c'
    matrix MORE[`++row', 1] = cond("`c'" == "regress y", e(df_m_mi), round(e(F_mi), .01))
}
generate byte some = cond(_mi_m == 1, cl < 3, cl < 9)
generate byte rest = cond(_mi_m == 1, cl < 9, cl < 3)
foreach v in some rest {
    quietly mi estimate, cmdok esampvaryok: zip n x z b if `v', inflate(g) vce(cluster cl)
    matrix MORE[`++row', 1] = round(e(F_mi), .01)
}
label define o 1 "a" 2 "sigma_e" 3 "lnsigma"
label values o o
rename y sigma_e
foreach c in "rrr: mlogit o" "cmdok: sureg (z = x) (sigma_e =)" "cmdok eform: sureg (z = x) (d x) (sigma_e =)" {
    quietly mi estimate, `c'
    matrix T = r(table)
    matrix MORE[`++row', 1] = T[1, colsof(T)] + T[3, colsof(T)]
}
version 14: quietly mi estimate, cmdok: xttobit sigma_e x z, ll(-1)
matrix MORE[`++row', 1] = round(e(F_mi), .01)
mata: st_matrix("MORE", colshape(st_matrix("MORE"), 4))
"#;

const NAMES: &str = r#"
matrix ALL = J(32, 5, .)
matrix CODES = J(15, 1, .)
mata: real scalar digest(string scalar s) return(sum(ascii(s) :* (1..strlen(s))))
program listing
    args row
    local kind 0
    foreach k in "globals" "scalars" "matrices" "numeric scalars" "string scalars" {
        local names : all `k' "q*"
        mata: st_local("sum", strofreal(digest(" " + st_local("names")), "%14.0g"))
        matrix ALL[`row', `++kind'] = `sum'
    }
end
local row 0
#delimit ;
foreach c in "global qa 1" "global qb 2" "global qa 3" "global qc" "global qB x" "macro drop qb" "global qb 5"
    "scalar qs1 = 1" "scalar qs2 = 2" "scalar qs1 = 3" "scalar qs1 = c(os)" "scalar qs2 = 5" "scalar qs1 = c(os)"
    "scalar qs1 = c(os) + c(os)" "scalar qs1 = 4" "scalar drop qs2" "scalar qs2 = 1" "matrix qm1 = J(1, 2, 0)"
    "matrix qm2 = J(2, 2, 1)" "matrix qm1 = J(1, 2, 3)" "matrix qm2[1, 1] = 5" "matrix colnames qm2 = a b"
    "matrix qm1 = qm1 + qm1" "matrix rename qm2 qm3" "matrix drop qm1" "matrix input qm4 = (1, 2)" "scalar qs3 = qm3[1, 1]"
    "local qlocal 1" "global qa" "matrix drop qm3 qm4" "scalar drop _all" "macro drop q*" {;
    `c';
    listing `++row';
};
#delimit cr
global qone 1
global q_two 2
global zz 3
local step 0
foreach p in "globals q*" "global" "Globals" "all" "scalar" "strings scalars" "numeric globals" "globals, foo" {
    capture local names : all `p'
    matrix CODES[`++step', 1] = _rc
}
foreach p in "q?ne" "q_*" "zz" "" "nosuch" "[q]*" "*z" {
    capture local names : all globals "`p'"
    mata: st_local("sum", strofreal(digest(" " + st_local("names")), "%14.0g"))
    matrix CODES[`++step', 1] = cond("`p'" == "", 0, `sum')
}
"#;

const STEPS: &str = r#"
matrix FIT = J(48, 1, .)
local row 0
set obs 12
generate double x = _n
generate byte g = 1 + mod(_n, 4)
generate double line = 2 + 3 * x
generate double same = 7
generate double curve = exp(.3 * x) + mod(_n, 5)
quietly tsset x
foreach v in 19.5 15 {
    foreach y in line same curve {
        foreach o in "" ", vce(robust)" ", vce(cluster g)" ", vce(hc2)" ", vce(hc3)" ", vce(hac nwest 1)" ", vce(gnr)" " [pw = x]" {
            capture version `v': nl (`y' = {a} + {b} * x)`o'
            matrix FIT[`++row', 1] = _rc
        }
    }
}
mata:
void ridge(todo, p, v, g, H) v = -(100 * (p[2] - p[1]^2)^2 + (1 - p[1])^2)
real rowvector climb(real scalar seed)
{
    transmorphic S
    real rowvector p
    rseed(seed)
    S = optimize_init()
    optimize_init_evaluator(S, &ridge())
    optimize_init_params(S, runiform(1, 2) * 2)
    optimize_init_tracelevel(S, "none")
    p = optimize(S)
    return((p, optimize_result_iterations(S)))
}
st_matrix("RIDGE", (climb(1) \ climb(2) \ climb(3) \ climb(4) \ climb(5) \ climb(6) \ climb(7)))
end
"#;
