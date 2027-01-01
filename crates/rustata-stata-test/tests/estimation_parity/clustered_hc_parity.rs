//! Clean-room synthetic parity tests for `regress, vce(hc2 clustvar [, dfadjust])` and `vce(hc3 ...)`.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

const DATA: &str = r#"clear all
set obs 60
generate byte cl = 1 + mod(_n * 7, 9)
generate str3 name = "c" + string(cl)
generate byte few = cond(_n == 7, ., cl)
generate byte uneven = cond(_n <= 20, 1, _n - 18)
generate byte g = 1 + mod(_n * 7, 4)
generate byte treated = cl <= 4
generate byte third = cl == 3
generate double x = mod(_n * 37, 101) / 20 + cos(_n)
generate double x2 = 2 * x
generate double far = 1e6 + x / 1000
generate double z = mod(_n * 53, 89) / 20 + sin(_n) + cl / 5
generate double y = 1 + .5 * x - .3 * z + mod(_n * 31, 47) / 15 + cos(cl)
generate byte w = 1 + mod(_n, 5)
generate double share = .5 + mod(_n * 3, 7) / 3
"#;

/// Each fit is compared by its return code (negative), the scalars of the model test, and the lower bounds and
/// degrees of freedom of its first coefficients.
const FITS: &str = r#"
program define keep_fit
    args at rc
    matrix FITS[`at', 1] = -`rc'
    if `rc' exit
    matrix FITS[`at', 1] = e(N_clust), e(df_m), e(F), e(rank)
    matrix T = r(table)
    local cols = min(2, colsof(T))
    forvalues col = 1/`cols' {
        matrix FITS[`at', 3 + 2 * `col'] = T[5, `col'], T[7, `col']
    }
end
"#;

fn compare(name: &str, commands: &str, matrices: &[&str]) {
    let case = DiffCase::new(name, format!("{DATA}{FITS}{commands}clear\n"))
        .require_matrices(matrices.iter().copied())
        .tolerances(1e-7, 1e-6);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{name} parity failed: {e:?}"));
}

#[test]
fn variances_and_degrees_of_freedom() {
    let commands = r#"
matrix FITS = J(34, 8, .)
local at 0
quietly foreach vce in "hc2 cl, dfadjust" "hc3 cl, dfadjust" {
    foreach model in "x z" "x z [aw=share]" "x z [pw=share]" "i.g x x2" "treated third x" ///
        "third x" "far z" "" "x z if cl <= 2" "treated##c.x" ///
        "2.cl 3.cl x" "x z g if cl <= 4" "x z g if cl <= 5" "x if cl <= 3, noconstant" {
        local ++at
        local comma = cond(strpos("`model'", ","), "", ",")
        capture regress y `model'`comma' vce(`vce')
        keep_fit `at' `=_rc'
    }
    local ++at
    capture regress y x z, vce(`vce') noconstant
    keep_fit `at' `=_rc'
    local clustvar : subinstr local vce "cl" "uneven"
    local ++at
    capture regress y x z, vce(`clustvar')
    keep_fit `at' `=_rc'
    local clustvar : subinstr local vce "cl" "few"
    local ++at
    capture regress y x z, vce(`clustvar') level(90)
    keep_fit `at' `=_rc'
}
"#;
    compare("clustered_hc_fits", commands, &["FITS"]);
}

#[test]
fn spellings_of_clustered_hc() {
    let commands = r#"
matrix FITS = J(27, 8, .)
local at 0
quietly foreach options in "vce(hc2 cl, dfa)" "vce(hc2 cl, df)" "vce(hc2 cl, dfadjusted)" "vce(hc2 cl, dfadjust dfadjust)" ///
    "vce(hc2 cl,)" "vce(hc3 cl,, dfadjust)" "vce(hc2 cl g)" "vce(hc2 cl, other)" "vce(HC2 cl)" "vce(hc2 cl if)" "vce(hc2 i.cl)" ///
    "vce(hc2 c*)" "vce(hc2 nothere)" "vce(hc2 unev)" "vce(hc2 name)" "vce(cluster cl, dfadjust)" "vce(robust, dfadjust)" ///
    "vce(hc2 cl) robust" "vce(hc2 cl) cluster(cl)" "vce(hc2 cl) hc2" "vce(hc2 cl) vce(hc2 cl)" "vce(hc2 cl) beta" ///
    "vce() vce(hc2 cl)" "vce(hc2 cl) hascons" "vce(hc2 cl) tsscons" "hc2 cluster(cl)" "vce(hc2,)" {
    local ++at
    capture regress y x z, `options'
    keep_fit `at' `=_rc'
}
matrix SPELLINGS = FITS[1..., 1], FITS[1..., 5..6]
"#;
    compare("clustered_hc_spellings", commands, &["SPELLINGS"]);
}

/// `test` and `margins` count the clusters, a replay keeps the adjusted degrees of freedom, and
/// `lincom` counts the rows.
#[test]
fn results_after_clustered_hc() {
    let commands = r#"
matrix FITS = J(8, 8, .)
matrix AFTER = J(4, 13, .)
local at 0
quietly foreach fit in "x z i.g, vce(hc2 cl)" "x z i.g, vce(hc2 cl, dfadjust)" "x z [fw=w], vce(hc3 cl, dfadjust)" "x x2 z, vce(hc3 cl) noconstant" {
    local ++at
    regress y `fit'
    capture matrix list e(adj_df)
    matrix AFTER[`at', 1] = _rc
    if !_rc matrix DF`at' = e(adj_df)
    test x z
    matrix AFTER[`at', 2] = r(df_r), r(p)
    capture hettest
    matrix AFTER[`at', 10] = _rc, r(chi2)
    capture estat imtest
    matrix AFTER[`at', 12] = _rc
    lincom 2 * x - z
    matrix AFTER[`at', 4] = r(df), r(se), r(p), r(lb)
    regress, level(90)
    keep_fit `at' 0
    estimates store kept
    regress y x
    estimates restore kept
    estimates replay
    keep_fit `=`at' + 4' 0
    if `at' == 2 {
        assert e(vce) == "hc2" & e(vcetype) == "Robust HC2" & e(clustvar) == "cl"
        margins g
        matrix M = r(table)
        matrix AFTER[`at', 8] = M[7, 1], M[4, 1]
        capture by g, sort: regress y x, vce(hc2 cl)
        matrix AFTER[`at', 13] = _rc
    }
}
matrix MODEL = J(8, 4, .)
local at 0
quietly foreach fit in "x z, vce(hc2 cl)" "x z [aw=share], vce(hc3 cl)" "x z [pw=share], vce(hc2 cl)" "x z [fw=w], vce(hc2 cl)" ///
    "x z [iw=share], vce(hc3 cl) hc3" "ibn.g, vce(hc2 cl) noconstant tsscons" "x z in 1/3, vce(hc2 cl)" ", vce(hc2 cl) noconstant" {
    capture regress y `fit'
    matrix MODEL[`++at', 1] = -_rc
    if _rc continue
    matrix V = e(V_modelbased)
    matrix MODEL[`at', 1] = V[1, 1], e(r2_a), e(rmse)
    estimates store full
    regress y
    capture lrtest full
    matrix MODEL[`at', 4] = _rc
}
"#;
    let matrices = ["FITS", "AFTER", "DF2", "DF3", "MODEL"];
    compare("clustered_hc_after", commands, &matrices);
}

/// The dummies of the clusters leave no residual sum in any cluster. The standard errors are rounding,
/// and what Stata shows as degrees of freedom is too.
#[test]
fn dummies_of_the_clusters_have_no_adjusted_degrees_of_freedom() {
    let mut session = rustata_kernel::session::StataSession::new(std::env::temp_dir());
    let checks = "regress y i.cl, vce(hc2 cl, dfadjust)\nassert e(adj_df)[1, 3] >= .\n\
        assert _se[3.cl] < 1e-12\nregress y i.cl x, vce(hc2 cl, dfadjust)\n\
        assert inrange(e(adj_df)[1, 10], 1, 8)\n";
    session.run_script(DATA).unwrap();
    session.run_script(checks).unwrap();
}

/// Forms that were not measured, or that Stata computes in a way not known here, stop.
#[test]
fn unmeasured_forms_stop() {
    let mut session = rustata_kernel::session::StataSession::new(std::env::temp_dir());
    session.run_script(DATA).unwrap();
    session
        .run_script("generate double exact = 1 + x\ngenerate byte one = 1\n")
        .unwrap();
    for options in [
        "y x, vce(hc2, dfadjust)",
        "y x [aw=share], vce(hc3, dfadjust)",
        "y x, vce(hc2 cl) hc3",
        "y x, vce(hc2 cl) mse1",
        "exact x, vce(hc2 cl, dfadjust)",
        "y x one, vce(hc2 cl) hascons",
    ] {
        let refusal = session.run_script(&format!("regress {options}\n"));
        assert_eq!(refusal.unwrap_err().rc(), 199, "{options}");
    }
}
