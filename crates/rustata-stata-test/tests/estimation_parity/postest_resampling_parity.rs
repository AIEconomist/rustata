//! Post-estimation inference & resampling parity: `suest` (aligned scores, overlapping
//! and unequal samples, clustered), cross-equation `test`/`lincom`, `nlcom`, standalone
//! `margins` (regress / areg / reghdfe, factor variables, `c.x##c.x`, the 42-point `at()` grid),
//! `bsample` and the `bootstrap` prefix.
//!
//! Resampling uses a two-tier gate:
//! - Tier 1 (exact, structural): pinned seeds reproduce every drawn frequency, the in-place
//!   layout and distinct `idcluster()` ids, cluster counts, misreplication accounting, the
//!   replicate values (stored as `float`), the exact covariance formula and the generator state
//!   after the run.
//! - Tier 2 (distributional): a larger clustered bootstrap compares replicate moments, standard
//!   errors and every confidence-interval flavor.

use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env, scalar_key};

/// `mkmat`-like helper (`mymk varlist, matrix(name)`) defined inside each script.
const MYMK: &str = r#"
capture program drop mymk
program define mymk
    syntax varlist, matrix(name)
    local k : word count `varlist'
    matrix `matrix' = J(`=_N', `k', .)
    forvalues i = 1/`=_N' {
        local j = 0
        foreach v of local varlist {
            local ++j
            scalar __mk = `v'[`i']
            matrix `matrix'[`i', `j'] = __mk
        }
    }
    scalar drop __mk
end
"#;

/// Sixty-observation fixture shared by the `suest` / `nlcom` / `margins` cases.
const FIXTURE_60: &str = r#"
clear
set obs 60
gen int id = _n
gen double x = mod(_n * 7, 13) / 3
gen double z = 1 + mod(_n * 5, 11) / 2
gen int g = mod(_n, 3) + 1
gen int g6 = mod(_n, 6) + 1
gen double y = 1 + 0.5 * x - 0.1 * x^2 + 0.25 * z + g / 3 + mod(_n * 3, 7) / 4
gen double y2 = 2 - 0.3 * x + 0.4 * z + mod(_n * 11, 9) / 5
gen byte d = mod(_n * 13, 7) > 2
"#;

fn scalars(names: &[&str]) -> Vec<String> {
    names.iter().map(|n| scalar_key::scalar(n)).collect()
}

fn run(case: &DiffCase) {
    run_case_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

fn case(id: &str, body: &str, scalar_names: &[&str], matrices: &[&str]) -> DiffCase {
    let script = format!("{MYMK}\n{body}\n* @OBSERVE\n");
    DiffCase::new(id, script)
        .require_scalars(scalars(scalar_names))
        .require_matrices(matrices.iter().map(|m| (*m).to_string()))
        .timeout_secs(600)
}

// =============================================================================================
// suest
// =============================================================================================

#[test]
fn postest_resampling_suest_regress_pair_equal_samples() {
    let body = format!(
        "{FIXTURE_60}
quietly regress y x z
estimates store m1
quietly regress y2 x
estimates store m2
suest m1 m2
matrix sb = e(b)
matrix sV = e(V)
matrix sbp = e(b_pclass)
scalar sN = e(N)
scalar srank = e(rank)
scalar scmd = \"`e(cmd)'\"
scalar snames = \"`e(names)'\"
scalar svce = \"`e(vce)'\"
scalar svcetype = \"`e(vcetype)'\"
scalar seq1 = \"`e(eqnames1)'\"
scalar seq2 = \"`e(eqnames2)'\"
scalar sprop = \"`e(properties)'\"
matrix st = r(table)
quietly suest m1
matrix s1b = e(b)
matrix s1V = e(V)
"
    );
    run(&case(
        "postest_resampling_suest_regress_pair",
        &body,
        &[
            "sN", "srank", "scmd", "snames", "svce", "svcetype", "seq1", "seq2", "sprop",
        ],
        &["sb", "sV", "sbp", "st", "s1b", "s1V"],
    )
    .tolerances(1e-9, 1e-9));
}

#[test]
fn postest_resampling_suest_unequal_samples_cluster_logit_probit() {
    let body = format!(
        "{FIXTURE_60}
quietly logit d x z
estimates store l1
quietly probit d x if id > 10
estimates store p1
quietly regress y x if id <= 45
estimates store r1
suest l1 p1 r1, vce(cluster g6)
matrix sb = e(b)
matrix sV = e(V)
scalar sN = e(N)
scalar sNc = e(N_clust)
scalar scl = \"`e(clustvar)'\"
scalar svce = \"`e(vce)'\"
scalar seq1 = \"`e(eqnames1)'\"
scalar seq2 = \"`e(eqnames2)'\"
scalar seq3 = \"`e(eqnames3)'\"
gen byte ss = e(sample)
quietly count if ss
scalar nss = r(N)
quietly suest l1 r1
matrix sV2 = e(V)
scalar sN2 = e(N)
"
    );
    // Logit/probit iterate to convergence (1e-9-level coefficient differences).
    run(&case(
        "postest_resampling_suest_unequal_cluster",
        &body,
        &[
            "sN", "sNc", "scl", "svce", "seq1", "seq2", "seq3", "nss", "sN2",
        ],
        &["sb", "sV", "sV2"],
    )
    .tolerances(1e-7, 1e-6));
}

#[test]
fn postest_resampling_suest_cross_equation_test_lincom_and_errors() {
    let body = format!(
        "{FIXTURE_60}
quietly regress y x z, vce(robust)
estimates store rr
capture suest rr
scalar rc_robust = _rc
quietly regress y x z, vce(cluster g)
estimates store rc
capture suest rc
scalar rc_cluster = _rc
quietly areg y x z, absorb(g)
estimates store ar
capture suest ar
scalar rc_areg = _rc
quietly regress y x z
estimates store m1
quietly regress y2 x z
estimates store m2
quietly suest m1 m2
test [m1_mean]x = [m2_mean]x
scalar t1chi = r(chi2)
scalar t1df = r(df)
scalar t1p = r(p)
test [m1_mean=m2_mean]: x z
scalar t2chi = r(chi2)
scalar t2df = r(df)
test [m1_mean=m2_mean]
scalar t3chi = r(chi2)
scalar t3df = r(df)
lincom [m1_mean]x - [m2_mean]x
scalar lest = r(estimate)
scalar lse = r(se)
scalar lz = r(z)
scalar lp = r(p)
scalar llb = r(lb)
scalar lub = r(ub)
capture suest m1 nosuch
scalar rc_nosuch = _rc
capture suest
scalar rc_replay = _rc
"
    );
    run(&case(
        "postest_resampling_suest_test_lincom",
        &body,
        &[
            "rc_robust",
            "rc_cluster",
            "rc_areg",
            "t1chi",
            "t1df",
            "t1p",
            "t2chi",
            "t2df",
            "t3chi",
            "t3df",
            "lest",
            "lse",
            "lz",
            "lp",
            "llb",
            "lub",
            "rc_nosuch",
            "rc_replay",
        ],
        &[],
    )
    .tolerances(1e-9, 1e-9));
}

// =============================================================================================
// nlcom
// =============================================================================================

#[test]
fn postest_resampling_nlcom_named_unnamed_post_and_math_functions() {
    let body = format!(
        "{FIXTURE_60}
quietly regress y x z
nlcom (ratio: _b[x]/_b[z]) (ex: exp(_b[x]) - 1)
matrix nb = r(b)
matrix nV = r(V)
matrix nt = r(table)
scalar nN = r(N)
scalar nlev = r(level)
scalar ecmd = \"`e(cmd)'\"
nlcom _b[x]/_b[z]
matrix ub = r(b)
nlcom _b[x]*_b[z], post
matrix pb = e(b)
matrix pV = e(V)
scalar pcmd = \"`e(cmd)'\"
scalar pN = e(N)
quietly logit d x z
nlcom (p: invlogit(_b[_cons] + _b[x])) (s: sqrt(_b[x]^2 + _b[z]^2)) (l: ln(abs(_b[x])))
matrix lb = r(b)
matrix lV = r(V)
matrix lt = r(table)
nlcom ([d]_b[x] / [d]_b[z]), level(90)
matrix l90 = r(table)
"
    );
    run(&case(
        "postest_resampling_nlcom",
        &body,
        &["nN", "nlev", "ecmd", "pcmd", "pN"],
        &["nb", "nV", "nt", "ub", "pb", "pV", "lb", "lV", "lt", "l90"],
    )
    .tolerances(1e-7, 1e-7));
}

// =============================================================================================
// standalone margins
// =============================================================================================

#[test]
fn postest_resampling_margins_regress_factor_quadratic() {
    let body = format!(
        "{FIXTURE_60}
quietly regress y c.x##c.x z i.g
margins
matrix m1b = r(b)
matrix m1V = r(V)
matrix m1at = r(at)
matrix m1t = r(table)
scalar m1cmd = \"`r(cmd)'\"
scalar m1ecmd = \"`r(est_cmd)'\"
scalar m1pl = \"`r(predict_label)'\"
scalar m1xv = \"`r(xvars)'\"
scalar m1title = \"`r(title)'\"
scalar m1expr = \"`r(expression)'\"
scalar m1vce = \"`r(vce)'\"
scalar m1vcetype = \"`r(vcetype)'\"
scalar m1N = r(N)
scalar m1kp = r(k_predict)
scalar m1kat = r(k_at)
scalar m1dfr = r(df_r)
scalar m1lev = r(level)
scalar m1ecmd2 = \"`e(cmd)'\"
margins, at(x=(0(1)3)) dydx(x)
matrix m2b = r(b)
matrix m2V = r(V)
matrix m2at = r(at)
scalar m2xv = \"`r(xvars)'\"
scalar m2atstat = \"`r(atstats1)'\"
scalar m2kat = r(k_at)
margins g
matrix m3b = r(b)
matrix m3V = r(V)
matrix m3at = r(at)
margins, dydx(*)
matrix m4b = r(b)
matrix m4V = r(V)
margins, at(x=(0.1 0.3))
matrix q1at = r(at)
matrix q1b = r(b)
margins, atmeans
matrix q2at = r(at)
matrix q2b = r(b)
matrix q2V = r(V)
scalar q2kat = r(k_at)
scalar q2title = \"`r(title)'\"
scalar q2as = \"`r(atstats1)'\"
margins, over(g)
matrix q3b = r(b)
matrix q3V = r(V)
scalar q3over = \"`r(over)'\"
margins, at(x=(1 2) z=(3 4))
matrix q5b = r(b)
matrix q5at = r(at)
scalar q5title = \"`r(title)'\"
margins g, at(x=(1 2))
matrix q6b = r(b)
matrix q6V = r(V)
margins, dydx(x) over(g)
matrix q7b = r(b)
margins, at(x=1) at(x=2 z=3)
matrix q8b = r(b)
matrix q8at = r(at)
scalar q8kat = r(k_at)
margins, eyex(x)
matrix q9b = r(b)
matrix q9V = r(V)
margins, eydx(x) at(x=2)
matrix q10b = r(b)
matrix q10V = r(V)
margins, asbalanced
matrix q11b = r(b)
margins, dyex(z) level(90)
matrix q13t = r(table)
margins if g == 2
matrix q14b = r(b)
scalar q14N = r(N)
margins, at(x=(1 2)) post
matrix q12b = e(b)
matrix q12V = e(V)
scalar q12cmd = \"`e(cmd)'\"
scalar q12N = e(N)
scalar q12dfr = e(df_r)
test _b[1bn._at] = _b[2._at]
scalar q12F = r(F)
"
    );
    run(&case(
        "postest_resampling_margins_regress",
        &body,
        &[
            "m1cmd",
            "m1ecmd",
            "m1pl",
            "m1xv",
            "m1title",
            "m1expr",
            "m1vce",
            "m1vcetype",
            "m1N",
            "m1kp",
            "m1kat",
            "m1dfr",
            "m1lev",
            "m1ecmd2",
            "m2xv",
            "m2atstat",
            "m2kat",
            "q2kat",
            "q2title",
            "q2as",
            "q3over",
            "q5title",
            "q8kat",
            "q14N",
            "q12cmd",
            "q12N",
            "q12dfr",
            "q12F",
        ],
        &[
            "m1b", "m1V", "m1at", "m1t", "m2b", "m2V", "m2at", "m3b", "m3V", "m3at", "m4b", "m4V",
            "q1at", "q1b", "q2at", "q2b", "q2V", "q3b", "q3V", "q5b", "q5at", "q6b", "q6V", "q7b",
            "q8b", "q8at", "q9b", "q9V", "q10b", "q10V", "q11b", "q13t", "q14b", "q12b", "q12V",
        ],
    )
    .tolerances(1e-10, 1e-10));
}

#[test]
fn postest_resampling_margins_areg_grid_and_reghdfe() {
    let body = r#"
clear
set obs 80
gen int id = _n
gen double x = mod(_n * 7, 13) / 3
gen double z = 1 + mod(_n * 5, 11) / 2
gen int g = mod(_n, 5) + 1
gen int h = mod(_n, 3) + 1
gen double y = 1 + 0.5 * x - 0.1 * x^2 + 0.25 * z + g / 3 + mod(_n * 3, 7) / 4
quietly areg y c.x##c.x z, absorb(g)
margins, at(x=(0(0.1)4.1))
matrix a1b = r(b)
matrix a1V = r(V)
matrix a1t = r(table)
matrix a1at = r(at)
scalar a1pl = "`r(predict_label)'"
scalar a1kat = r(k_at)
scalar a1N = r(N)
scalar a1dfr = r(df_r)
scalar a1ecmd = "`r(est_cmd)'"
margins, dydx(x) at(x=(0(0.5)4))
matrix a2b = r(b)
matrix a2t = r(table)
quietly areg y c.x##c.x z, absorb(g) vce(cluster h)
margins, dydx(x z)
matrix a3b = r(b)
matrix a3t = r(table)
scalar a3mvt = "`r(model_vcetype)'"
scalar a3vce = "`r(vce)'"
scalar a3vcetype = "`r(vcetype)'"
quietly reghdfe y c.x##c.x z, absorb(g h)
margins, at(x=(1 2))
matrix h1b = r(b)
matrix h1t = r(table)
scalar h1pl = "`r(predict_label)'"
scalar h1ecmd = "`r(est_cmd)'"
margins, dydx(x)
matrix h2b = r(b)
matrix h2t = r(table)
"#;
    run(&case(
        "postest_resampling_margins_areg_reghdfe",
        body,
        &[
            "a1pl",
            "a1kat",
            "a1N",
            "a1dfr",
            "a1ecmd",
            "a3mvt",
            "a3vce",
            "a3vcetype",
            "h1pl",
            "h1ecmd",
        ],
        &[
            "a1b", "a1V", "a1t", "a1at", "a2b", "a2t", "a3b", "a3t", "h1b", "h1t", "h2b", "h2t",
        ],
    )
    .require_addons(["ftools", "reghdfe"])
    .tolerances(1e-9, 1e-9));
}

// =============================================================================================
// bsample (Tier 1: exact draws)
// =============================================================================================

#[test]
fn postest_resampling_bsample_tier1_exact_draws() {
    let body = r#"
clear
set obs 20
gen int id = _n
set seed 123
preserve
bsample
mymk id, matrix(C20)
restore
gen int c = ceil(_n / 3)
gen int s = 1 + (_n > 11)
set seed 123
preserve
bsample, cluster(c) idcluster(nc)
mymk id c nc, matrix(CL)
scalar ncl = _N
quietly summarize nc
scalar ncl_ids = r(max)
restore
scalar aftercl = runiform()
set seed 123
preserve
bsample 4, cluster(c) idcluster(nc)
mymk id c nc, matrix(CL4)
restore
foreach sd in 777 2024 99 {
    set seed `sd'
    preserve
    bsample 3, cluster(c) idcluster(nc)
    mymk c nc, matrix(CLS`sd')
    restore
    scalar after`sd' = runiform()
}
gen int w = .
set seed 123
bsample, cluster(c) weight(w)
sort id
mymk id c w, matrix(CW)
set seed 123
bsample, strata(s) weight(w)
mymk id s w, matrix(SW)
scalar afters = runiform()
sort id
set seed 123
preserve
bsample 3 if id > 4
mymk id, matrix(IF3)
restore
sort id
set seed 123
bsample 5, weight(w)
mymk id w, matrix(W5)
sort id
set seed 123
preserve
bsample 5
mymk id, matrix(P5)
restore
"#;
    run(&case(
        "postest_resampling_bsample_tier1",
        body,
        &[
            "ncl",
            "ncl_ids",
            "aftercl",
            "after777",
            "after2024",
            "after99",
            "afters",
        ],
        &[
            "C20", "CL", "CL4", "CLS777", "CLS2024", "CLS99", "CW", "SW", "IF3", "W5", "P5",
        ],
    )
    .tolerances(0.0, 0.0));
}

// =============================================================================================
// bootstrap (Tier 1: exact replicates, accounting and variance formula)
// =============================================================================================

#[test]
fn postest_resampling_bootstrap_tier1_default_b() {
    let body = r#"
clear
set obs 30
gen int id = _n
gen double x = mod(_n * 7, 13) / 3
gen int c = ceil(_n / 3)
gen double y = 1 + 0.5 * x + mod(_n * 3, 7) / 4
set seed 123
local st0 `c(rngstate)'
bootstrap _b, reps(6) seed(123) saving(bs1, replace) nodots: regress y x
matrix b = e(b)
matrix V = e(V)
matrix bbs = e(b_bs)
matrix se = e(se)
matrix bias = e(bias)
matrix cin = e(ci_normal)
matrix cip = e(ci_percentile)
matrix cibc = e(ci_bc)
matrix reps = e(reps)
scalar sN = e(N)
scalar sNreps = e(N_reps)
scalar sNmis = e(N_misreps)
scalar skexp = e(k_exp)
scalar skeexp = e(k_eexp)
scalar slevel = e(level)
scalar sprefix = "`e(prefix)'"
scalar svce = "`e(vce)'"
scalar svcetype = "`e(vcetype)'"
scalar scmd = "`e(cmd)'"
scalar scmdname = "`e(cmdname)'"
scalar scommand = "`e(command)'"
scalar sexp1 = "`e(exp1)'"
scalar sexp2 = "`e(exp2)'"
* e(seed)/e(rngstate) hold the generator state the replications started from.
scalar sseed = ("`e(seed)'" == "`st0'") + ("`e(rngstate)'" == "`st0'")
scalar after = runiform()
matrix rt = r(table)
use bs1, clear
scalar bsN = _N
mymk _b_x _b_cons, matrix(BS)
"#;
    run(&case(
        "postest_resampling_bootstrap_tier1_default",
        body,
        &[
            "sN", "sNreps", "sNmis", "skexp", "skeexp", "slevel", "sprefix", "svce", "svcetype",
            "scmd", "scmdname", "scommand", "sexp1", "sexp2", "sseed", "after", "bsN",
        ],
        &[
            "b", "V", "bbs", "se", "bias", "cin", "cip", "cibc", "reps", "rt", "BS",
        ],
    )
    .tolerances(1e-10, 1e-10));
}

#[test]
fn postest_resampling_bootstrap_tier1_esample_rclass_misreps_explist() {
    let body = r#"
clear
set obs 30
gen int id = _n
gen double x = mod(_n * 7, 13) / 3
gen double y = 1 + 0.5 * x + mod(_n * 3, 7) / 4
replace y = . if inlist(id, 5, 12, 20)
bootstrap _b, reps(3) seed(1) saving(bsm, replace) nodots: regress y x
scalar m_N = e(N)
matrix MV = e(V)
preserve
use bsm, clear
mymk _b_x _b_cons, matrix(BSM)
restore
bootstrap r(mean), reps(3) seed(1) saving(bsr, replace) nodots: summarize y
scalar r_N = e(N)
scalar r_cmd = "`e(cmd)'"
scalar r_cmdname = "`e(cmdname)'"
scalar r_kexp = e(k_exp)
scalar r_keexp = e(k_eexp)
scalar r_exp1 = "`e(exp1)'"
matrix RB = e(b)
matrix RV = e(V)
preserve
use bsr, clear
mymk _bs_1, matrix(BSR)
restore
capture program drop myfail
program define myfail, rclass
    quietly summarize x
    if r(mean) > 2.1 {
        error 459
    }
    return scalar m = r(mean)
end
bootstrap m=r(m), reps(8) seed(1) saving(bsf, replace) nodots: myfail
scalar f_Nreps = e(N_reps)
scalar f_Nmis = e(N_misreps)
matrix FREPS = e(reps)
matrix FV = e(V)
matrix FB = e(b)
matrix FBBS = e(b_bs)
matrix FCIP = e(ci_percentile)
preserve
use bsf, clear
mymk m, matrix(BSF)
restore
bootstrap (sl: _b[x]) diff=(_b[x]-_b[_cons]) _b[x], reps(3) seed(1) nodots: regress y x
matrix NB = e(b)
matrix NV = e(V)
scalar n_kexp = e(k_exp)
scalar n_keexp = e(k_eexp)
scalar n_keq = e(k_eq)
scalar n_exp1 = "`e(exp1)'"
scalar n_exp2 = "`e(exp2)'"
scalar n_exp3 = "`e(exp3)'"
scalar n_cmd = "`e(cmd)'"
bootstrap _b, reps(5) seed(7) mse nodots: regress y x
matrix MSEV = e(V)
scalar mse_after = runiform()
"#;
    run(&case(
        "postest_resampling_bootstrap_tier1_accounting",
        body,
        &[
            "m_N",
            "r_N",
            "r_cmd",
            "r_cmdname",
            "r_kexp",
            "r_keexp",
            "r_exp1",
            "f_Nreps",
            "f_Nmis",
            "n_kexp",
            "n_keexp",
            "n_keq",
            "n_exp1",
            "n_exp2",
            "n_exp3",
            "n_cmd",
            "mse_after",
        ],
        &[
            "MV", "BSM", "RB", "RV", "BSR", "FREPS", "FV", "FB", "FBBS", "FCIP", "BSF", "NB", "NV",
            "MSEV",
        ],
    )
    .tolerances(1e-10, 1e-10));
}

#[test]
fn postest_resampling_bootstrap_tier1_bca_strata_size_reject_level() {
    let body = r#"
clear
set obs 40
gen int id = _n
gen int c = ceil(_n / 4)
gen int s = 1 + (_n > 20)
gen double x = mod(_n * 7, 13) / 3
gen double y = 1 + 0.5 * x + mod(_n * 3, 7) / 4
bootstrap _b, reps(20) seed(11) bca nodots: regress y x
matrix A1 = e(accel)
matrix C1 = e(ci_bca)
matrix Z1 = e(z0)
scalar a1after = runiform()
bootstrap _b, reps(20) seed(11) bca cluster(c) nodots: regress y x
matrix A2 = e(accel)
matrix C2 = e(ci_bca)
bootstrap _b, reps(15) seed(5) strata(s) nodots: regress y x
matrix V3 = e(V)
scalar s3after = runiform()
scalar s3strata = "`e(strata)'"
bootstrap _b, reps(15) seed(5) size(25) nodots: regress y x
matrix V4 = e(V)
scalar s4after = runiform()
scalar s4size = e(size)
bootstrap m=r(mean), reps(12) seed(3) reject(r(mean) > 2.05) nodots: summarize x
matrix V5 = e(V)
scalar r5n = e(N_reps)
scalar r5m = e(N_misreps)
bootstrap _b, reps(10) seed(3) level(90) nodots: regress y x
matrix C6 = e(ci_normal)
matrix P6 = e(ci_percentile)
scalar l6 = e(level)
"#;
    // `e(accel)` comes from float jackknife replicates (agreement ~1e-7 relative); every
    // interval, covariance and generator state is exact.
    run(&case(
        "postest_resampling_bootstrap_tier1_options",
        body,
        &[
            "a1after", "s3after", "s3strata", "s4after", "s4size", "r5n", "r5m", "l6",
        ],
        &["A1", "C1", "Z1", "A2", "C2", "V3", "V4", "V5", "C6", "P6"],
    )
    .tolerances(1e-8, 1e-5));
}

// =============================================================================================
// bootstrap (Tier 2: larger clustered bootstrap, distributional parity)
// =============================================================================================

#[test]
fn postest_resampling_bootstrap_tier2_clustered_moments() {
    let body = r#"
clear
set obs 400
gen int id = _n
gen int c = ceil(_n / 10)
gen double u = mod(c * 37, 17) / 8
gen double x = mod(_n * 7, 13) / 3 + u / 2
gen double y = 1 + 0.5 * x + u + mod(_n * 3, 11) / 4
bootstrap _b, reps(200) seed(2024) cluster(c) idcluster(nc) saving(bst2, replace) nodots: areg y x, absorb(nc)
matrix b = e(b)
matrix V = e(V)
matrix se = e(se)
matrix bias = e(bias)
matrix cin = e(ci_normal)
matrix cip = e(ci_percentile)
matrix cibc = e(ci_bc)
scalar sN = e(N)
scalar sNreps = e(N_reps)
scalar sNclust = e(N_clust)
scalar sclust = "`e(cluster)'"
scalar after = runiform()
bootstrap ratio=(_b[x]/_b[_cons]), reps(150) seed(99) cluster(c) nodots: regress y x
matrix rb = e(b)
matrix rV = e(V)
matrix rcip = e(ci_percentile)
matrix rcibc = e(ci_bc)
use bst2, clear
quietly summarize _b_x, detail
scalar m_mean = r(mean)
scalar m_sd = r(sd)
scalar m_skew = r(skewness)
scalar m_kurt = r(kurtosis)
scalar m_p5 = r(p5)
scalar m_p95 = r(p95)
scalar m_N = r(N)
"#;
    run(&case(
        "postest_resampling_bootstrap_tier2_cluster",
        body,
        &[
            "sN", "sNreps", "sNclust", "sclust", "after", "m_mean", "m_sd", "m_skew", "m_kurt",
            "m_p5", "m_p95", "m_N",
        ],
        &[
            "b", "V", "se", "bias", "cin", "cip", "cibc", "rb", "rV", "rcip", "rcibc",
        ],
    )
    .tolerances(1e-6, 1e-6));
}
