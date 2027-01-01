//! Clean-room synthetic parity tests for `stcox, shared()`.

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

fn compare(case: DiffCase) {
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("{} parity failed: {e:?}", case.case_id));
}

fn with_data(script: &str) -> String {
    script.replace("DATA", DATA).replace("KEEP", KEEP)
}

/// Stata stops looking for `theta` in its sixth digit, so all other numbers agree up to there.
#[test]
fn shared_frailty_fits() {
    let case = DiffCase::new("stcox_shared_frailty_fits", with_data(FITS))
        .require_matrices(["FITS", "COUNTS", "V"])
        .tolerances(1e-5, 2e-5);
    compare(case);
}

/// Several records for a subject, a covariate that changes, and groups that are subjects.
#[test]
fn shared_frailty_with_split_records() {
    let case = DiffCase::new("stcox_shared_frailty_split", with_data(SPLIT))
        .require_matrices(["FITS", "COUNTS", "V", "CODES"])
        .tolerances(1e-5, 2e-5);
    compare(case);
}

#[test]
fn shared_frailty_return_codes() {
    let case =
        DiffCase::new("stcox_shared_frailty_codes", with_data(CODES)).require_matrices(["CODES"]);
    compare(case);
}

/// Without a frailty in the data, the likelihood grows until `theta` is 0. What Stata does then hangs
/// on its last digits. The fit is that of `stcox` alone.
#[test]
fn no_frailty_is_the_fit_without_it() {
    let mut session = StataSession::new(std::env::temp_dir());
    let script = DATA.replace("rgamma(2, .5)", "1").replace("77", "201");
    session.run_script(&script).expect("the data");
    session.run_script(BOUNDARY).expect("the fit without it");
}

const DATA: &str = r"
clear
set seed 77
quietly set obs 160
generate id = _n
generate g = ceil(_n / 8)
generate double u = rgamma(2, .5)
quietly bysort g: replace u = u[1]
generate double x = rnormal()
generate byte z = runiform() < .5
generate double t = -ln(runiform()) / (u * exp(.5 * x - .3 * z))
generate byte d = t < 1.5
quietly replace t = min(t, 1.5)
generate double off = z / 4
generate byte h = mod(id, 3)
quietly stset t, failure(d) id(id)
";

const KEEP: &str = r#"
capture program drop note_fit
program note_fit
    matrix b = e(b)
    matrix S = e(V)
    local k = colsof(b)
    matrix FITS = nullmat(FITS) \ (e(ll), e(ll_c), e(theta), e(se_theta), e(chi2), e(chi2_c), e(p_c), ///
        b[1, 1], b[1, `k'])
    matrix V = nullmat(V) \ (S[1, 1], S[`k', `k'], S[1, `k'])
    matrix COUNTS = nullmat(COUNTS) \ (e(N), e(N_g), e(g_min), e(g_avg), e(g_max), e(N_sub), ///
        e(N_fail), e(rank), e(df_m), e(converged))
end
"#;

const FITS: &str = r#"
DATA
KEEP
quietly stcox x z, shared(g) effects(nu)
note_fit
assert "`e(cmd)' `e(cmd2)' `e(shared)' `e(chi2type)' `e(fr_title)'" == ///
    "stcox_fr stcox g Wald Gamma shared frailty"
predict double hr
predict double xb, xb
predict double se, stdp
quietly test x z
matrix FITS = FITS \ (r(chi2), r(df), J(1, 7, 0))
foreach v in nu hr xb se {
    quietly summarize `v'
    matrix FITS = FITS \ (r(mean), r(sd), r(min), r(max), r(N), J(1, 4, 0))
}
quietly stcox x z, shared(g) offset(off)
note_fit
quietly stcox c.x##i.z if g < 16, shared(g) nohr
note_fit
quietly replace t = ceil(t * 5)
quietly stset t, failure(d)
quietly stcox x z, shared(g)
note_fit
quietly stcox x z, shared(g) efron
note_fit
assert "`e(method)' `e(ties)'" == "efron efron"
generate name = "group " + string(g) if g != 3
quietly stcox x z, shared(name)
note_fit
quietly stcox x i.h, shared(g)
quietly pwcompare h
matrix P = r(b_vs)
matrix S = r(V_vs)
matrix FITS = FITS \ (P, S[1, 1], S[2, 2], S[3, 3], S[1, 2], J(1, 2, 0))
quietly jackknife, cluster(g): stcox x z, shared(g)
matrix P = r(table)
matrix FITS = FITS \ (P[1, 1], P[2, 1], P[1, 2], P[2, 2], J(1, 5, 0))
generate double twice = 2 * x
quietly stcox x twice z, shared(g)
note_fit
"#;

const SPLIT: &str = r#"
DATA
KEEP
quietly expand 2 if t > .4
bysort id: replace d = 0 if _n < _N
by id: replace t = .4 if _n < _N
sort id t
quietly stset t, failure(d) id(id)
generate double w = rnormal()
quietly stcox x z, shared(g)
note_fit
quietly stcox x w, shared(g)
note_fit
quietly stcox x w, shared(g) efron forceshared
note_fit
* Some come late, then some are away for a while.
capture stcox x w if _t0 > 0 | mod(id, 5), shared(g)
matrix CODES = _rc
quietly stcox x w if _t0 > 0 | mod(id, 5), shared(g) forceshared
note_fit
generate double begin = cond(_t0 > 0 & mod(id, 4) == 0, min(.45, (.4 + t) / 2), _t0)
quietly stset t, failure(d) id(id) time0(begin)
capture stcox x w, shared(g)
matrix CODES = CODES \ _rc
quietly stcox x w, shared(g) forceshared
note_fit
"#;

const CODES: &str = r#"
DATA
generate one = 1
generate double w = 1 + mod(g, 2)
matrix CODES = J(1, 1, .)
foreach options in "shared(one)" "shared(nope)" "shared(g z)" "shared()" "shared(g) shared(g)" ///
    "shared(g) strata(z)" "shared(g) vce(robust)" "shared(g) vce(cluster g)" "shared(g) robust" ///
    "shared(g) effects(x)" "effects(e1)" "forceshared" "sh(g)" "shar(g) effects(e2)" {
    capture stcox x z, `options'
    matrix CODES = CODES \ _rc
}
foreach weight in pw fw {
    quietly stset t [`weight' = w], failure(d)
    capture stcox x z, shared(g)
    matrix CODES = CODES \ _rc
}
quietly stset t, failure(d) enter(time t / 2)
capture stcox x z, shared(g)
matrix CODES = CODES \ _rc
"#;

const BOUNDARY: &str = r#"
quietly stcox x z
matrix b = e(b)
matrix V = e(V)
local ll = e(ll)
quietly stcox x z, shared(g) effects(nu)
assert e(theta) == 0 & e(se_theta) == 0 & e(chi2_c) == 0 & e(p_c) == .5
assert e(ll) == `ll' & e(ll_c) == `ll' & nu == 0
matrix c = e(b)
matrix W = e(V)
assert mreldif(b, c) == 0 & mreldif(V, W) == 0
"#;
