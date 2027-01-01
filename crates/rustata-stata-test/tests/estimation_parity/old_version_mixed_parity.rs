//! Clean-room synthetic parity tests for `mixed` and `xtmixed` under an old version, where the
//! default is restricted maximum likelihood, and for `lrtest` between such fits.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

fn compare(case: DiffCase) {
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{} parity failed: {e:?}", case.case_id));
}

/// The version in force where the command runs decides: a prefix, a line in a program, or the caller of
/// a program without one. `mle` and `reml` go first.
#[test]
fn default_method_by_version() {
    let case = DiffCase::new(
        "mixed_default_method_by_version",
        BY_VERSION.replace("DATA", DATA),
    )
    .require_matrices(["FITS"])
    .tolerances(1e-7, 1e-6);
    compare(case);
}

/// What restricted maximum likelihood does not allow is refused as after `reml`, but only once the
/// variables and the rows are found.
#[test]
fn refusals_by_version() {
    let case = DiffCase::new("mixed_refusals_by_version", REFUSALS.replace("DATA", DATA))
        .require_matrices(["CODES"]);
    compare(case);
}

/// Restricted likelihoods can be compared only with the same number of fixed effects. Stata looks at
/// that while the results of such a model are the active ones.
#[test]
fn likelihood_ratios_of_restricted_fits() {
    let case = DiffCase::new(
        "mixed_restricted_likelihood_ratios",
        RATIOS.replace("DATA", DATA),
    )
    .require_matrices(["TESTS"])
    .tolerances(1e-6, 1e-5);
    compare(case);
}

const DATA: &str = r"
clear
set seed 57
set obs 120
generate id = ceil(_n / 6)
generate g = ceil(id / 5)
generate w = 1 + mod(id, 2)
generate double u = rnormal()
bysort id: replace u = u[1]
generate double x = rnormal()
generate double y = 1 + .5 * x + u + rnormal()
generate byte b = y > 1
";

const BY_VERSION: &str = r#"
DATA
generate double slope = rnormal()
by id: replace slope = slope[1]
generate double y2 = y + slope * x
capture program drop fit_old fit_new fit_plain note_fit
program fit_old
    version 11.2
    `0'
end
program fit_new
    version 12
    `0'
end
program fit_plain
    `0'
end
program note_fit
    matrix b = e(b)
    matrix S = e(V)
    matrix FITS = FITS \ (e(method) == "REML", e(ll), e(ll_c), b[1, 1], S[1, 1], b[1, colsof(b)])
end
matrix FITS = J(1, 6, .)
foreach c in mixed xtmixed {
    foreach v in 8.2 10 11 11.2 12 13 19 {
        quietly version `v': `c' y x || id:
        note_fit
    }
    quietly version 11: `c' y x || id:, mle
    note_fit
    quietly version 12: `c' y x || id:, reml
    note_fit
    quietly fit_old `c' y2 x || id: x, covariance(unstructured)
    note_fit
    quietly version 11: fit_new `c' y x || id:
    note_fit
    quietly version 11: fit_plain `c' y x || id:
    note_fit
    quietly version 11: `c' y x
    note_fit
    quietly version 11: by w, sort: `c' y x || id:
    note_fit
    version 10
    quietly `c' y i.w x if x > -1 || id:
    note_fit
    version 19
}
"#;

const REFUSALS: &str = r#"
DATA
matrix CODES = J(1, 1, .)
foreach v in 11 12 {
    foreach c in mixed xtmixed {
        foreach fit in "y x || id:, vce(robust)" "y x || id:, vce(cluster g)" "y x, vce(robust)" ///
            "y x [pw = w] || id:" "y x [fw = w] || id:" "y x || id:, pweight(w)" ///
            "y nope || id:, vce(robust)" "y x if x > 99 || id:, vce(robust)" ///
            "y x [aw = w] || id:, vce(robust)" "y x || id:, mle vce(robust)" {
            capture version `v': `c' `fit'
            matrix CODES = CODES \ _rc
        }
    }
}
foreach w in pw fw iw aw {
    capture xtmelogit b x [`w' = w] || id:
    matrix CODES = CODES \ _rc
    capture xtmelogit b x [`w' = w] || id:, vce(robust)
    matrix CODES = CODES \ _rc
}
"#;

const RATIOS: &str = r#"
DATA
generate double z = rnormal() + .3 * y
quietly xtmixed y x || id:, reml
estimates store one
quietly xtmixed y x z || id:, reml
estimates store two
quietly xtmixed y x z || id: z, reml
estimates store slope
quietly xtmixed y x z || id:, mle
estimates store ml
quietly xtmixed y x z, reml
estimates store none
quietly regress y x
estimates store other
quietly melogit b x || id:
estimates store effects
generate double t = exp(-y / 3)
quietly stset t
quietly stcox x, breslow
estimates store early
quietly stcox x z, efron
estimates store late
matrix TESTS = J(1, 3, .)
foreach active in one ml other effects {
    foreach pair in "one two" "two slope" "ml slope" "none two" "one ml" "one slope, force" ///
        "early late" {
        quietly estimates restore `active'
        capture lrtest `pair'
        local rc = _rc
        matrix TESTS = TESTS \ (`rc', cond(`rc', 0, r(chi2)), cond(`rc', 0, r(df)))
    }
}
"#;
