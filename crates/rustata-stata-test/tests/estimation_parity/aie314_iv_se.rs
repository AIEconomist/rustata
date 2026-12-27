//! Standard errors and model tests of instrumental-variable and panel estimators.
//!
//! `xtivreg2` and `condivreg` are not in the default reference install. To record their goldens,
//! set `RUSTATA_REFERENCE_PLUS_DIR` to a `PLUS` folder with ranktest, ivreg2, xtivreg2, st0033_2.

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

fn check(case: DiffCase, scalars: &str) {
    let mut case = case.require_scalars(scalars.split_whitespace().map(|s| format!("scalar({s})")));
    if let Some(dir) = std::env::var_os("RUSTATA_REFERENCE_PLUS_DIR") {
        case = case.with_reference_plus_dir(dir);
    }
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

const IV_DATA: &str = "
gen double z = sin(_n * 1.3)
gen double z2 = cos(_n * .7)
gen double e = sin(_n * .31) + cos(_n * 2.3) * .4
gen double x = .7 * z - .5 * z2 + .4 * e + sin(_n * 1.9) * .3
gen double y = 1 + 2 * x + e
";

/// `delta()` above 1024 needs an exponent with a hexadecimal digit in `_dta[_TSdelta]`.
#[test]
fn ivreg2_bw_follows_delta() {
    let script = format!(
        "clear
set obs 120
gen t = _n
gen double t2 = 2 * t
gen double tc = t * 86400000
{IV_DATA}
tsset t2, delta(2)
ivreg2 y (x = z z2), robust bw(auto)
scalar auto = _se[x]
tsset tc, delta(86400000)
ivreg2 y (x = z z2), robust bw(4)
scalar all = _se[x]
ivreg2 y (x = z z2) if mod(t, 10) > 0 [aw = 1 + mod(t, 3)], robust bw(3) kernel(parzen)
scalar gaps = _se[x]
* @OBSERVE
"
    );
    let case = DiffCase::new("aie314_ivreg2_bw_delta", script)
        .with_reference_ssc_packages(["ranktest", "ivreg2"]);
    check(case, "auto all gaps");
}

#[test]
fn ivreghdfe_bw_follows_delta() {
    let script = format!(
        "clear
set obs 160
gen id = ceil(_n / 16)
bysort id: gen double tc = _n * 86400000
{IV_DATA}
xtset id tc, delta(86400000)
ivreghdfe y (x = z z2), absorb(id) robust bw(4)
scalar se = _se[x]
* @OBSERVE
"
    );
    let case = DiffCase::new("aie314_ivreghdfe_bw_delta", script)
        .with_reference_ssc_packages(["ivreghdfe"]);
    check(case, "se");
}

#[test]
fn xtivreg2_bw_follows_delta() {
    let script = format!(
        "clear
set obs 320
gen id = ceil(_n / 8)
bysort id: gen wave = _n
gen year = 2000 + 2 * wave
gen double tc = wave * 86400000
{IV_DATA}
xtset id year, delta(2)
xtivreg2 y (x = z z2), fe robust bw(3)
scalar fe = _se[x]
xtivreg2 y (x = z z2) if wave > 2, fd robust bw(3)
scalar fd = _se[D.x]
xtivreg2 y (x = z z2) if !(wave == 4 & id < 10), fe bw(2) kernel(tru)
scalar gaps = _se[x]
xtset id tc, delta(86400000)
xtivreg2 y (x = z z2), fe robust bw(3)
scalar daily = _se[x]
* @OBSERVE
"
    );
    let case = DiffCase::new("aie314_xtivreg2_bw_delta", script)
        .with_reference_ssc_packages(["ranktest", "ivreg2", "xtivreg2"]);
    check(case, "fe fd gaps daily");
}

/// The confidence sets scale with the outcome, and the LM interval around the estimate comes first.
#[test]
fn condivreg_sets_in_any_unit() {
    let script = "clear
set obs 400
set seed 7
gen double z1 = rnormal()
gen double z2 = rnormal()
gen double e = rnormal()
gen double v = rnormal()
gen double x = .5 * z1 + .4 * z2 + .5 * e + v
gen double low = .5 * z1 + .4 * z2 - .5 * e + v
gen double weak = .12 * z1 + .06 * z2 + e + v
gen double none = .001 * z1 + e + v
gen double y = .
local fits 0
foreach fit in \"x .00001\" \"x 1500\" \"x 30000\" \"x -600\" \"low 1\" \"weak 5000\" \"none 5000\" {
    local ++fits
    gettoken var unit : fit
    replace y = (`var' + e) * `unit'
    condivreg y (`var' = z1 z2), ar lm
    matrix row = J(1, 11, .)
    local col 0
    foreach set in AR LR LM {
        matrix row[1, `++col'] = real(\"`e(`set'_type)'\")
        forvalues end = 1/`=cond(\"`set'\" == \"LM\", 4, 2)' {
            matrix row[1, `++col'] = e(`set'_x`end')
        }
    }
    matrix sets = nullmat(sets) \\ row
}
* @OBSERVE
";
    let case = DiffCase::new("aie314_condivreg_units", script)
        .with_reference_ssc_packages(["st0033_2"])
        .require_matrices(["sets"])
        // Stata's end points carry a relative error of about 1e-6 where the sets are wide.
        .tolerances(1e-13, 5e-6);
    check(case, "");
}

/// Daily clock times and yyyymmdd dates leave millions of empty time slots between observations.
#[test]
fn population_averaged_fits_with_distant_times() {
    let script = "clear
set obs 90
gen id = ceil(_n / 3)
bysort id: gen k = _n
gen double tc = clock(\"01jan2020 00:00:00\", \"DMYhms\") + (k + id) * 86400000
gen long ymd = 19900101 + (k - 1) * 10000 + id
gen wave = k + (k > 1) * mod(id, 2) + (k > 2) * mod(id, 3)
gen double u = sin(id * 1.1)
gen double x = sin(_n * 1.3) + .3 * u
gen double y = 1 + x + u + cos(_n * 2.3)
gen byte b = y > 1
gen w = 1 + mod(id, 2)
local fits 0
foreach time in tc ymd wave {
    xtset id `time'
    foreach fit in \"xtgee y x\" \"xtgee y x [pw = w], corr(independent) vce(robust)\" \"xtgee y x, corr(ar 1) force\" \"xtgee y x, corr(ar 1)\" \"xtlogit b x if _n > 2, pa\" {
        local ++fits
        `fit'
        matrix fit = _b[x], _se[x], e(N), e(g_max), rowsof(e(R)), colsof(e(R))
        matrix fits = nullmat(fits) \\ fit
    }
}
* @OBSERVE
";
    let case = DiffCase::new("aie314_xtgee_distant_times", script)
        .require_matrices(["fits"])
        .tolerances(1e-7, 1e-6);
    check(case, "");
}

/// With few clusters the rank of the variance matrix sets `e(rank)`, `e(df_m)` and the model test.
#[test]
fn xtivreg_model_test_with_few_clusters() {
    let script = "clear
set obs 60
gen id = ceil(_n / 6)
bysort id: gen t = _n
gen c3 = mod(id, 3)
gen c4 = mod(id, 4)
gen double u = sin(id * 1.7)
forvalues j = 1/4 {
    gen double x`j' = sin(_n * (1.1 + `j' * .37)) + .2 * cos(id * `j')
}
gen double z1 = cos(_n * 1.9) + .2 * sin(id)
gen double z2 = sin(_n * .77) + .2 * cos(id * 2)
gen double e = cos(_n * 2.9) * .5
gen double w = z1 - z2 + e + .3 * u
gen double y = 1 + 2 * w + x1 - x2 + x3 + .5 * x4 + u + e
xtset id t
capture program drop fit
program define fit
    `0'
    matrix fit = e(chi2), e(F), e(df_m), e(df_r), e(rank), sqrt(el(e(V), 1, 1)), sqrt(el(e(V), 2, 2))
    matrix fits = nullmat(fits) \\ fit
end
foreach model in re be ec2sls fe fd {
    foreach small in \"\" small {
        fit xtivreg y x1 x2 x3 x4 (w = z1 z2), `model' `small' vce(cluster c3)
        fit xtivreg y x1 (w = z1 z2), `model' `small' vce(cluster c4)
        if \"`model'\" != \"fd\" fit xtivreg y x1 i.t (w = z1 z2) if t != 5, `model' `small' vce(cluster c4)
        fit xtivreg y x1 x2 (w = z1 z2), `model' `small'
    }
}
drop if mod(_n, 7) == 3
fit xtivreg y x1 x2 x3 (w = z1 z2), re vce(cluster c3)
scalar sigma_u = e(sigma_u)
fit xtivreg y x1 x2 x3 (w = z1 z2), re nosa vce(cluster c3)
fit xtivreg y x1 x2 x3 (w = z1 z2), be vce(cluster c3)
fit xtivreg y x1 x2 x3 (w = z1 z2), ec2sls vce(cluster c4)
* @OBSERVE
";
    let case = DiffCase::new("aie314_xtivreg_few_clusters", script)
        .require_matrices(["fits"])
        .tolerances(1e-8, 1e-6);
    check(case, "sigma_u");
}

/// `technique(bhhh)` alone sets the default variance; a list that Stata cannot read is refused.
#[test]
fn technique_sets_the_default_variance() {
    let script = "clear
set obs 200
gen double x = sin(_n * 1.3)
gen double x2 = cos(_n * .7)
gen id = ceil(_n / 10)
gen w = 1 + mod(_n, 3)
gen double u = mod(_n * .6180339887, 1)
gen y = floor(-ln(u) * exp(.5 + .4 * x) * 1.5)
gen double c = max(0, 1 + x + 2 * (u - .5))
gen double c2 = cond(c > 2, ., c)
gen o = 1 + (x + 2 * u > .6) + (x + 2 * u > 1.6)
global tight tolerance(1e-10) ltolerance(1e-10) nrtolerance(1e-10)
capture program drop fit
program define fit
    ereturn clear
    capture `0'
    local rc = _rc
    matrix fit = `rc', ., .
    if `rc' == 0 matrix fit = 0, _se[x], (\"`e(vcetype)'\" == \"OPG\") + 2 * (\"`e(vcetype)'\" == \"Robust\")
    matrix fits = nullmat(fits) \\ fit
end
fit poisson y x x2, technique(bhhh) $tight
fit poisson y x x2 [fw = w], technique(BHHH 0) $tight
fit poisson y x x2 [pw = w], technique(bhhh) $tight
fit poisson y x x2, technique(nr 5 bhhh) $tight
fit nbreg y x x2, technique(bhhh) $tight
fit nbreg y x x2, technique(bhhh) dispersion(constant) $tight
fit nbreg y x x2, technique(bhhh) vce(cluster id) $tight
fit tobit c x x2, ll(0) technique(bhhh) $tight
fit truncreg c x x2 if c > 0, ll(0) technique(bhhh) $tight
fit gnbreg y x x2, technique(bhhh) $tight
fit intreg c c2 x x2, technique(bhhh) $tight
fit glm y x x2, family(poisson) technique(bhhh) $tight
fit glm c x x2 [iw = w], technique(bhhh) $tight
fit glm y x x2, family(poisson) technique(bhhh) scale(x2) $tight
fit glm c x x2, technique(bhhh) vce(oim) scale(2) $tight
scalar chi2 = e(chi2)
fit glm c x x2, technique(bhhh) vce(opg) $tight
scalar chi2_opg = e(chi2)
fit poisson y x x2 [iw = w], vce(opg) $tight
fit ologit o x x2, technique(bhhh nr) $tight
fit mlogit o x x2, technique(bhhh) vce(cluster id) $tight
fit poisson y x, technique(newton)
fit nbreg y x, technique(5 nr)
fit tobit c x, ll(0) technique(nr -3)
fit ologit o x, technique(bhh)
fit mlogit o x, technique
gen b = x + 2 * u > 1
bysort id: gen t = _n
xtset id t
fit xtlogit b x, technique(bhhh)
fit xtpoisson y x, fe technique(nr bhhh)
fit xtgee y x, technique(nr)
fit xtregar c x, technique(nr)
fit xtivreg c x (x2 = w), re technique(nr)
* @OBSERVE
";
    let case = DiffCase::new("aie314_technique_vce", script)
        .require_matrices(["fits"])
        .tolerances(1e-9, 1e-6);
    check(case, "chi2 chi2_opg");
}

/// Only a lone `bhhh` changes the variance of `xtlogit, fe`; a list with other methods is fitted.
#[test]
fn xtlogit_fe_takes_mixed_technique_lists() {
    let script = "clear
set seed 5
set obs 600
gen id = ceil(_n / 6)
bysort id: gen t = _n
gen double x = rnormal()
gen double x2 = rnormal()
gen b = x + .5 * x2 + rnormal() + mod(id, 3) > .7
gen w = 1 + mod(id, 3)
xtset id t
global tight tolerance(1e-10) ltolerance(1e-10) nrtolerance(1e-10)
capture program drop fit
program define fit
    ereturn clear
    `0' $tight
    matrix fit = _b[x], _se[x], e(chi2), e(N), \"`e(vce)'\" == \"oim\"
    matrix fits = nullmat(fits) \\ fit
end
fit xtlogit b x, fe technique(nr bhhh)
fit xtlogit b x x2 if t > 1, fe technique(BHHH NR)
fit xtlogit b x x2 [iw = w], technique(nr 5 bhhh) fe
fit xtlogit b x, fe technique(bhhh 5) vce(oim)
fit xtlogit b x i.w#c.x2, fe technique(bhhh dfp)
capture xtlogit b x, technique(bhhh nr)
scalar re = _rc
capture xtlogit b x, fe technique(bhhh nr newton)
scalar unknown = _rc
* @OBSERVE
";
    let case = DiffCase::new("aie314_xtlogit_fe_technique", script)
        .require_matrices(["fits"])
        .tolerances(1e-9, 1e-6);
    check(case, "re unknown");
}

/// `e(F)` needs a variance matrix of full rank, the constant included.
#[test]
fn xtivreg_small_model_test_needs_full_rank() {
    let script = "clear
set obs 96
gen id = ceil(_n / 6)
bysort id: gen t = _n
gen double u = sin(id * 1.7)
gen double x1 = sin(_n * 1.47) + .2 * cos(id)
gen double x2 = sin(_n * 1.84) + .2 * cos(id * 2)
gen double z1 = cos(_n * 1.9) + .2 * sin(id)
gen double z2 = sin(_n * .77) + .2 * cos(id * 2)
gen double e = cos(_n * 2.9) * .5
gen double w = z1 - z2 + e + .3 * u
gen double y = 1 + 2 * w + x1 - x2 + u + e
gen g2 = mod(id, 2)
gen g3 = mod(id, 3)
gen g5 = mod(id, 5)
xtset id t
capture program drop fit
program define fit
    `0'
    matrix fit = e(F), e(df_m), e(df_r), e(rank)
    matrix fits = nullmat(fits) \\ fit
end
foreach model in fd fe re be ec2sls {
    fit xtivreg y (w = z1 z2), `model' small vce(cluster g2)
    fit xtivreg y x1 (w = z1 z2), `model' small vce(cluster g3)
    fit xtivreg y x1 (w = z1 z2) if id != 4 & mod(_n, 11) != 3, `model' small vce(cluster g3)
    fit xtivreg y x1 (w = z1 z2), `model' small vce(cluster g5)
    fit xtivreg y (w = z1 z2) if id < 3, `model' small vce(robust)
    fit xtivreg y x1 x2 (w = z1 z2), `model' small
}
* @OBSERVE
";
    let case = DiffCase::new("aie314_xtivreg_small_rank", script)
        .require_matrices(["fits"])
        .tolerances(1e-8, 1e-6);
    check(case, "");
}

const GLM_DATA: &str = "clear
set seed 9
set obs 300
gen double x = rnormal()
gen double x2 = rnormal()
gen w = 1 + mod(_n, 3)
gen id = ceil(_n / 6)
gen double y = exp(.4 + .5 * x) * (.3 - ln(runiform()))
gen double g = 3 + x + rnormal()
";

/// Without an `nr` step Stata scales the variance of a dispersion family by the dispersion of the
/// starting values. These fits do not depend on it.
#[test]
fn glm_technique_with_a_dispersion_family() {
    let script = format!(
        "{GLM_DATA}
global tight tolerance(1e-10) ltolerance(1e-10) nrtolerance(1e-10)
capture program drop fit
program define fit
    glm `0' $tight
    matrix fit = _se[x], _se[_cons], e(chi2), e(phi)
    matrix fits = nullmat(fits) \\ fit
end
fit y x, family(gamma) link(log) technique(nr bhhh)
fit y x, family(igaussian) link(log) technique(bfgs nr)
fit y x, family(gaussian) link(log) technique(bhhh nr)
fit y x, family(gamma) link(log) technique(bhhh) vce(robust)
fit y x, family(gamma) link(log) technique(bfgs) vce(cluster id)
fit y x [pw = w], family(gamma) link(log) technique(bhhh)
fit y x, family(gamma) link(log) technique(bhhh) scale(2)
fit y x, family(igaussian) link(log) technique(bhhh) scale(1)
fit g x x2, technique(bhhh)
fit g x x2 [aw = w], technique(bhhh) mu(w)
fit g x i.w if x > -1, technique(dfp)
* @OBSERVE
"
    );
    let case = DiffCase::new("aie314_glm_dispersion_technique", script)
        .require_matrices(["fits"])
        // Stata stops `bhhh` about 1e-6 from the maximum.
        .tolerances(1e-9, 3e-6);
    check(case, "");
}

#[test]
fn glm_refuses_the_dispersion_of_starting_values() {
    let mut session = StataSession::new(".");
    assert_eq!(session.run_script(GLM_DATA).expect("data").rc, 0);
    for cmd in [
        "glm y x, family(gamma) link(log) technique(bhhh)",
        "glm y x, family(gamma) link(log) technique(bhhh) mu(y)",
        "glm y x [aw = w], family(igaussian) link(log) technique(bfgs)",
        "glm y x, family(gamma) technique(bhhh 3 dfp) scale(x2)",
        "glm y x, family(gamma) link(log) technique(bhhh) vce(opg)",
        "glm y x, link(log) technique(bhhh) vce(robust)",
        "glm g x, technique(bhhh) offset(x2)",
        "glm g x, technique(bfgs) from(x=1 _cons=3)",
    ] {
        let error = session.eval(cmd).expect_err(cmd);
        assert_eq!(error.rc(), 199, "{cmd}: {error}");
    }
}
