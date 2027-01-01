//! Clean-room synthetic parity tests for `truncreg` and `heckprobit` with calendar years as regressors
//! and with outcomes in very small units, and for the correlation of `heckman, twostep`.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

fn compare(name: &str, tolerance: f64, fits: &str) {
    let commands = format!("{DATA}{}", RUN.replace("FITS_HERE", fits));
    let case = DiffCase::new(name, commands)
        .require_matrices(["FITS"])
        .tolerances(tolerance, tolerance);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{name} parity failed: {e:?}"));
}

/// `truncreg` starts from `regress`, without the offset, and steps in the coefficients and sigma.
/// Its standard errors agree to about five digits.
#[test]
fn truncated_regression_takes_the_steps_of_stata() {
    compare(
        "truncreg_calendar_years",
        1e-4,
        r#""truncreg t x year, ll(0)" "truncreg small x year i.g, ll(0)" "truncreg large x year, ll(0)" "truncreg t x year, ll(0) iterate(0)" "truncreg t x year, ll(0) iterate(2)" "truncreg t x z, ll(-1) ul(3) vce(robust)" "truncreg t x year, ll(0) offset(o)" "truncreg t x [pw=w], ll(0) iterate(0)" "truncreg t x [aw=w], ll(0) vce(cluster id)" "truncreg t x [fw=w], ll(0) iterate(0)""#,
    );
}

/// `heckprobit` starts from a probit with the inverse of Mills' ratio, or from zeros.
#[test]
fn probit_with_selection_takes_the_steps_of_stata() {
    compare(
        "heckprobit_calendar_years",
        1e-6,
        r#""heckprobit d x year, select(s = x z year)" "heckprobit d x year, select(s = x z year) iterate(0)" "heckprobit d x year i.g, select(s = x z year i.g) vce(cluster id)" "heckprobit d x year [pw=w], select(s = x z year)" "heckprobit d x, select(s = x z) offset(o)" "heckprobit d x year, select(s = z year, offset(o))" "heckprobit far x, select(s = x z) iterate(0)" "heckprobit d x year, select(s = x z year) tol(.1) ltol(.1) nrtol(.1)""#,
    );
}

/// What becomes of a correlation beyond 1.
#[test]
fn two_step_correlations_beyond_one() {
    compare(
        "heckman_two_step_correlation",
        1e-6,
        r#""heckman beyond x, select(s = x z) twostep" "heckman beyond x, select(s = x z) twostep rhosigma" "heckman beyond x, select(s = x z) twostep rhotrunc" "heckman beyond x, select(s = x z) twostep rholim" "heckman beyond x, select(s = x z) twostep rhoforce" "heckman opposite x, select(s = x z) twostep rhot" "heckman opposite x, select(s = x z) twostep rhoforce" "heckman within x, select(s = x z) twostep rhoforce" "heckman within x, select(s = x z) twostep rholimited" "heckman steep x, select(s = x z) twostep rhoforce" "heckman tiny x, select(s = x z) twostep" "heckman beyond x, select(s = x z) twostep rhotrunc rhoforce" "heckman beyond x, select(s = x z) twostep rho" "heckman beyond x, select(s = x z) twostep RHOTRUNC""#,
    );
}

const DATA: &str = r#"
clear all
set seed 2024
quietly set obs 600
generate double x = rnormal()
generate double z = rnormal()
generate double e = rnormal()
generate double o = rnormal() / 3
generate g = 1 + mod(_n, 4)
generate w = 1 + mod(_n, 3)
generate id = ceil(_n / 8)
generate year = 1998 + mod(_n * 7, 23)
generate double t = 1 + .8 * x + .05 * (year - 2009) + 1.2 * e
generate double small = t * 1e-6
generate double large = t * 1e6
generate double v = .5 * e + sqrt(.75) * rnormal()
generate byte s = .2 + .7 * z + .3 * x + .02 * (year - 2009) + v > 0
generate byte d = -.1 + .8 * x + .03 * (year - 2009) + e > 0
generate byte far = x + 5 * z > 0
generate double beyond = 1 + x + .8 * v + .3 * e + .4 * v * (z < 0) if s
generate double opposite = 2 - beyond
generate double within = 1 + x + 2 * e if s
generate double tiny = within * 1e-8
quietly probit s x z
predict double index, xb
generate double steep = 1 + x + 10 * normalden(index) / normal(index) + .01 * e if s
"#;

/// One row for each fit: `_rc`, the steps, the likelihoods, the sum of the coefficients over the
/// largest one, the largest and the smallest t ratio, and what the commands keep of sigma and rho.
const RUN: &str = r#"
local count : word count FITS_HERE
matrix FITS = J(`count', 15, .)
local at 0
quietly foreach fit in FITS_HERE {
    local ++at
    ereturn clear
    capture `fit'
    matrix FITS[`at', 1] = _rc
    if _rc continue
    matrix b = e(b)
    matrix v = e(V)
    local last = colsof(b)
    matrix FITS[`at', 2] = e(ic), e(converged), e(ll), e(ll_0), e(ll_c), e(N)
    local large = 0
    local sum = 0
    local low = 0
    local high = 0
    forvalues i = 1/`last' {
        local large = max(`large', abs(b[1, `i']))
        local sum = `sum' + b[1, `i']
        if v[`i', `i'] > 0 & v[`i', `i'] < . {
            local low = min(`low', b[1, `i'] / sqrt(v[`i', `i']))
            local high = max(`high', b[1, `i'] / sqrt(v[`i', `i']))
        }
    }
    matrix FITS[`at', 8] = `sum' / `large', `low', `high', b[1, 1] / `large', b[1, `last'] / `large'
    if "`e(rhometh)'" != "" matrix FITS[`at', 13] = e(rho), e(sigma), e(selambda)
}
clear
"#;
