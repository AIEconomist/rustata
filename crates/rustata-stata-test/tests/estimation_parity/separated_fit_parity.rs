//! Clean-room synthetic parity tests for likelihood fits in which one level is perfectly predicted.
//! Its coefficient has no maximum, so the numbers depend on where a fit starts, on every step it
//! takes and on where it stops.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

fn compare(name: &str, fits: &str) {
    compare_commands(name, format!("{DATA}{}", RUN.replace("FITS_HERE", fits)));
}

fn compare_commands(name: &str, commands: String) {
    let case = DiffCase::new(name, commands)
        .require_matrices(["FITS"])
        .tolerances(1e-6, 1e-6);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{name} parity failed: {e:?}"));
}

/// The fit ends with the step that meets the tolerances.
#[test]
fn separated_level_in_categorical_fits() {
    compare(
        "separated_level_categorical",
        r#""mlogit m x i.g" "mlogit m x i.g, vce(cluster id)" "mlogit m x i.g [fw=w], base(3)" "ologit m x i.g" "ologit m x i.g, vce(robust)" "oprobit m x i.g" "oprobit m x i.g [pw=w]""#,
    );
}

/// `poisson` starts one Newton step after a least-squares fit.
#[test]
fn separated_level_in_poisson() {
    compare(
        "separated_level_poisson",
        r#""poisson c x i.g" "poisson c x i.g, iterate(0)" "poisson c x i.g, iterate(1)" "poisson c x i.g, vce(robust)" "poisson c x i.g [fw=w]" "poisson c x i.g, offset(o)" "poisson c x i.g, offset(o) iterate(0)" "poisson c x z, noconstant iterate(0)" "poisson c x ibn.g, noconstant" "poisson big x fourth, offset(o) iterate(0)" "poisson big x fourth, iterate(0)" "poisson c, offset(o)""#,
    );
}

/// `fracreg` starts from the coefficients of `regress`.
#[test]
fn separated_level_in_fracreg() {
    compare(
        "separated_level_fracreg",
        r#""fracreg logit s x i.g" "fracreg probit s x i.g" "fracreg logit s x i.g, iterate(0)" "fracreg probit s x i.g [pw=w], offset(o) iterate(0)" "fracreg logit s x i.g, offset(o) iterate(2)""#,
    );
}

/// `tobit` steps in the coefficients and the variance.
#[test]
fn separated_level_in_tobit() {
    compare(
        "separated_level_tobit",
        r#""tobit t x i.g, ll(0)" "tobit t x i.g, ll(0) iterate(1)" "tobit t x i.g, ll(0) iterate(3)" "tobit t x i.g, ll(0) vce(cluster id)" "tobit t x i.g [aw=w], ll(0)" "tobit t x i.g [pw=w], ll(0) offset(o)" "tobit t x z, ll(0) ul(2) iterate(2)""#,
    );
}

/// The two `probit` fits behind the start of `biprobit` are those of `probit`.
#[test]
fn separated_level_in_biprobit() {
    compare(
        "separated_level_biprobit",
        r#""biprobit d e x i.g" "biprobit d e x i.g, iterate(0)" "biprobit (d = x i.g, offset(o)) (e = x)" "biprobit d e x i.g [pw=w]""#,
    );
}

/// `tolerance()`, `ltolerance()` and `nrtolerance()` move the last step.
#[test]
fn tolerances_of_separated_fits() {
    compare(
        "separated_level_tolerances",
        r#""ologit m x i.g, nrtolerance(1e-9)" "ologit m x i.g, ltolerance(1e-3) nrtol(1e-2)" "mlogit m x i.g, ltol(1e-3) nrtol(1e-1)" "oprobit m x i.g, tol(1e-3) nrtol(1e-3)" "poisson c x i.g, nrtol(1e-9)" "poisson c x i.g, ltol(1e-4) nrtol(1)" "tobit t x i.g, ll(0) nrtol(1e-7)" "fracreg logit s x i.g, ltol(1e-3) nrtol(1e-2)" "biprobit d e x i.g, nrtol(1e-9)" "ologit m x i.g, tol(-1)" "poisson c x, nrtol(-2)" "tobit t x, ll(0) ltol(a)""#,
    );
}

/// The start and the tolerances of a fit are those of its own units: outcomes near zero, sums of
/// weights far from the number of rows, offsets far from zero. A tolerance of zero can be met.
#[test]
fn separated_levels_in_small_and_large_units() {
    compare(
        "separated_level_units",
        r#""tobit t4 x i.g, ll(0)" "tobit t x i.g [pw=tiny], ll(0)" "tobit t x i.g, ll(0) noconstant" "fracreg logit s x i.g [pw=huge]" "fracreg logit s x i.g [pw=tiny]" "fracreg logit s x i.g, tol(.1) ltol(1e-12) nrtol(1)" "ologit m x i.g, offset(far)" "oprobit m x i.g, offset(far)" "ologit m x, ltol(0)" "ologit m x i.g, tol()" "biprobit d e x i.g [pw=tiny]" "biprobit above e x z""#,
    );
}

/// `fracreg` inverts the information of the regressors as they are: a level far out keeps its variance
/// and counts in the rank and the test of the model.
#[test]
fn far_separated_levels_keep_their_variance() {
    compare(
        "separated_level_variances",
        r#""fracreg logit s x i.g [pw=huge]" "fracreg probit s x i.g [pw=huge]" "fracreg logit s x i.g, nrtol(1e-10)" "fracreg probit s x i.g, nrtol(1e-10) vce(cluster id)" "fracreg logit s x ibn.g [pw=huge], noconstant" "fracreg logit s year i.g [pw=huge]" "fracreg probit s x i.g c.x#i.g [pw=huge]" "poisson c x i.g, nrtol(1e-7) vce(robust)" "ologit m x i.g, nrtol(1e-10) vce(robust)" "mlogit m x i.g, nrtol(1e-10) vce(robust)""#,
    );
}

/// At the maximum the steps only move the last digits. A step down is no change, so a tolerance of zero
/// is met instead of a cycle. How many steps that takes is left to rounding.
#[test]
fn zero_tolerances_end_on_ordinary_data() {
    let fits = r#"
clear all
matrix FITS = J(21, 3, .)
local at 0
quietly foreach seed in 8 45 0 {
    clear
    set obs 200
    set seed `seed'
    generate double x = cond(`seed', rnormal(), sin(_n * 1.3) + .5 * cos(_n * .7))
    generate double z = cond(`seed', rnormal(), cos(_n * 2.1) - .3 * sin(_n * .4))
    generate double u = cond(`seed', rnormal(), sin(_n * 3.7) * .8 + cos(_n * 5.3) * .6)
    generate double limited = max(0, .5 + .7 * x - .3 * z + .8 * u)
    generate double share = 1 / (1 + exp(-(.2 + .5 * x - .3 * z + .5 * u)))
    generate level = cond(x + u < -.6, 1, cond(x + .7 * z + u < .8, 2, 3))
    generate count = floor(exp(.2 + .3 * x + .3 * u))
    foreach fit in "tobit limited x z, ll(0)" "fracreg logit share x z," "fracreg probit share x z," "ologit level x z," "oprobit level x z," "mlogit level x z," "poisson count x z," {
        local ++at
        capture `fit' tolerance(0) ltolerance(0)
        matrix FITS[`at', 1] = _rc
        if _rc continue
        matrix b = e(b)
        matrix FITS[`at', 2] = e(ll), b[1, 1]
    }
}
clear
"#;
    compare_commands("separated_level_zero_tolerances", fits.to_string());
}

const DATA: &str = r#"
clear all
set seed 27
set obs 480
generate id = ceil(_n / 8)
generate g = mod(_n, 5)
generate double x = rnormal()
generate double z = runiform()
generate double u = rnormal()
generate double o = rnormal() / 4
generate w = 1 + mod(_n, 3)
generate fourth = x^4
generate m = cond(x + u < -.5, 1, cond(x + rnormal() < .7, 2, 3))
replace m = 1 if g == 3
generate c = cond(g == 3, 0, rpoisson(exp(.3 + .4 * x)))
generate big = rpoisson(exp(1 + 4 * x))
generate byte d = x + u > 0 & g != 3
generate byte e = z + u > .5
generate double s = d * z
generate double t = cond(g == 3, 0, max(0, x + u))
generate double t4 = t * 1e-4
generate double tiny = w * 1e-5
generate double huge = w * 1e4
generate double far = 3 + rnormal() / 2
generate byte above = x > 0
generate year = 1990 + mod(_n, 23)
"#;

/// Per fit: return code, iterations, log likelihood, the first coefficient and its variance, the last
/// one, the smallest one (the separated level), the largest variance, the sum of all coefficients, the variance of
/// the smallest one, the rank and the test of the model.
const RUN: &str = r#"
local rows : word count FITS_HERE
matrix FITS = J(`rows', 12, .)
local at 0
quietly foreach fit in FITS_HERE {
    local ++at
    capture `fit'
    matrix FITS[`at', 1] = _rc
    if _rc continue
    matrix b = e(b)
    matrix v = e(V)
    local last = colsof(b)
    matrix FITS[`at', 2] = e(ic), e(ll), b[1, 1], v[1, 1], b[1, `last']
    local small = 0
    local spread = 0
    local large = 0
    local sum = 0
    forvalues i = 1/`last' {
        if b[1, `i'] < `small' local spread = v[`i', `i']
        local small = min(`small', b[1, `i'])
        local large = max(`large', v[`i', `i'])
        local sum = `sum' + b[1, `i']
    }
    matrix FITS[`at', 7] = `small', `large', `sum', `spread', e(rank), e(chi2)
}
clear
"#;
