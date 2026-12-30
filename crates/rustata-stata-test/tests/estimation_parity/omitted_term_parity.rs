//! Clean-room synthetic parity tests for omitted terms next to interactions, and for outcomes with
//! an `o.` inside nested groups.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

fn compare(name: &str, commands: &str, matrices: &str) {
    let case = DiffCase::new(name, format!("{DATA}{commands}"))
        .require_matrices(matrices.split(' '))
        .tolerances(1e-7, 1e-6);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{name} parity failed: {e:?}"));
}

/// An omitted term is listed all the same: with `o.z`, `i.g#c.z` has a base level.
#[test]
fn omitted_terms_give_interactions_a_base() {
    compare("omitted_terms_interaction_base", LISTS, "LISTS");
}

/// So in every estimator with factor terms.
#[test]
fn omitted_terms_in_other_estimators() {
    compare("omitted_terms_estimators", ESTIMATORS, "FITS");
}

/// `stepwise` fits the whole list first and removes what that fit omits: `o.x` takes `x` along,
/// but not out of a locked first term. The single cells of `i.g#c.z` name no base, those of a
/// group do. Stata's `logit` stops with r(507) after `o.x` and `x`, so the last lists run with
/// `regress` only.
#[test]
fn omitted_terms_in_stepwise() {
    compare("omitted_terms_stepwise", STEPWISE, "FITS");
}

/// The jackknife refuses an outcome with an `o.` before it or before any group around it.
#[test]
fn omitted_outcomes_in_nested_groups() {
    compare("omitted_outcomes_nested", OUTCOMES, "CODES");
}

const DATA: &str = r#"
clear all
set obs 120
generate t = _n
tsset t
generate firm = ceil(_n / 6)
generate g = 1 + mod(_n, 3)
generate h = mod(_n * 7, 11) > 4
generate double x = mod(_n * 37, 61) / 10 - 3
generate double z = mod(_n * 23, 59) / 10 - 3
generate double y = x / 3 + z * g / 2 + mod(_n * 41, 53) / 9 + h
generate byte d = y > 3
generate byte c = mod(_n * 13, 7)
"#;

/// The last column has one digit for each coefficient: whether its name marks it as omitted.
const LISTS: &str = r#"
matrix LISTS = J(45, 5, .)
local at 0
quietly foreach list in "o.z i.g#c.z" "i.g#c.z o.z" "co.z ib2.g#c.z" "o.z 1.g#c.z 2.g#c.z 3.g#c.z" "o.z i(1 2).g#c.z" ///
    "o.z i.g#c.z i.h#c.z" "o.z i.g#i.h#c.z" "o.z i.g##c.z" "o.z z i.g#c.z" "o.z i.g#c.z x" "o.z ibn.g#c.z" ///
    "o.z c.x#c.z" "o.z i.g#c.z#c.x" "oL.z i.g#cL.z" "o.L.z i.g#c.z" "o.z o.x i.g#c.z i.h#c.x" ///
    "co.z#co.x i.g#c.z#c.x" "o.(c.z#c.x) i.g#c.x#c.z" "co.z#co.z c.z#c.z#i.g" "co.z#c.x i.g#c.z#c.x" "co.z#co.x i.g#c.z" ///
    "i.g#co.z i.g#i.h" "i.g#co.z i.h#c.z" "2o.g#co.z i.g#i.h#c.z" "1o.g#1o.h i.g#c.z" "o.i.g i.g#i.h" "o2.g i.g#i.h" ///
    "o2.g i.h i.g#i.h" "o2.g 2.g#i.h" "2.g#i.h o2.g" "o2.g i.g#c.z" "o(1 2 3).g i.g#i.h" ///
    "2o.g i.g#i.h" "o.i.g o.i.h i.g#i.h" "o2.g i.g#i.h#c.z" "o2.g#co.z i.g#i.h#c.z" "o(1 2 3).g#co.z i.g#i.h#c.z" ///
    "o.i.g#co.z i.g#i.h#c.z" "o.i.g#o.i.h i.g#i.h" "o.i.g#o.i.h i.g#i.h#c.z" "i.g#c.z" "z i.g#c.z" "2.g#i.h" "o.z i.g" "o.z o.i.g" {
    local ++at
    capture regress y `list'
    matrix LISTS[`at', 1] = _rc
    if _rc continue
    matrix LISTS[`at', 2] = colsof(e(b)), e(df_m), e(rss)
    local code 0
    local names : colnames e(b)
    foreach name of local names {
        local code = 2 * `code' + (strpos("`name'", "o.") > 0)
    }
    matrix LISTS[`at', 5] = `code'
}
clear
"#;

const ESTIMATORS: &str = r#"
matrix FITS = J(40, 3, .)
local at 0
quietly foreach list in "o.z i.g#c.z" "o.i.h i.g#i.h" "co.x#co.z x i.g#c.x#c.z" "o.z i.g#c.z x" {
    foreach fit in "logit d" "probit d" "poisson c" "nbreg c" "ologit c" "regress y" "areg y, absorb(firm)" "xtreg y, fe i(firm)" "tobit y, ll(0)" "qreg y" {
        gettoken fit options : fit, parse(",")
        local ++at
        capture `fit' `list' `options'
        matrix FITS[`at', 1] = _rc
        if _rc continue
        matrix FITS[`at', 2] = e(df_m)
        local value = cond(e(cmd) == "qreg", e(sum_adev), cond(inlist(e(cmd), "areg", "xtreg"), e(rss), e(ll)))
        matrix FITS[`at', 3] = `value'
    }
}
clear
"#;

const STEPWISE: &str = r#"
matrix FITS = J(48, 3, .)
generate double u = mod(_n * 19, 31) / 10
local at 0
quietly foreach list in "o.z i.g#c.z" "(o.z i.g#c.z)" "o.z (i.g#c.z)" "o2.g i.g#i.h" "o.z i.h#c.z (i.g#c.x)" "(o.z) i.g#c.z (2.g#c.z 3.g#c.z)" ///
    "o.z (i.g#c.z) i.g#i.h#c.z" "o.x ibn.g i.g#c.z" "(o.z L.x) i.g#c.z" "o.z (1.g#c.z 2.g#c.z) i.g#cL.z" "o.z 1.g#c.z 2.g#c.z 3.g#c.z x" ///
    "x o.x z" "(x u) o.x z" "x o.x" "o.z (i.g##c.z)" "u o.x x" {
    foreach fit in "stepwise, pr(.5): regress y `list'" "stepwise, pr(.6) lockterm1: regress y `list'" "stepwise, pe(.6): logit d `list'" {
        local ++at
        if `at' > 33 & strpos("`fit'", "logit") continue
        capture `fit'
        matrix FITS[`at', 1] = _rc
        if _rc continue
        matrix FITS[`at', 2] = e(df_m), e(ll)
    }
}
clear
"#;

const OUTCOMES: &str = r#"
quietly keep in 1/36
matrix CODES = J(23, 4, .)
local at 0
quietly foreach outcome in "d" "(d)" "o.d" "(o.d)" "o.(d)" "(o.(d))" "((o.(d)))" "(((o.(d))))" "(o.(o.d))" "(o.L.(d))" "(L.o.(d))" ///
    "(oL.(d))" "(L.(o.d))" "(L.(d))" "((o.(d)) x)" "(o.(d) x)" "(o.d x)" "(d x)" "(d o.(x))" "(d o.x)" "((d) o.(x))" "( o.(d) )" "(o.(d*))" {
    local ++at
    capture logit `outcome' z, vce(jackknife)
    matrix CODES[`at', 1] = _rc
    capture logit `outcome' z
    matrix CODES[`at', 2] = _rc
    capture probit `outcome' z, vce(jackknife)
    matrix CODES[`at', 3] = _rc
    capture logistic `outcome' z, vce(jackknife)
    matrix CODES[`at', 4] = _rc
}
clear
"#;
