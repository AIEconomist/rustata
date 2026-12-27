//! `technique()`, the tolerance options, and the likelihood under `scale(#)`.

use std::fmt::Write;

use rustata_kernel::session::StataSession;
use rustata_stata_test::{DiffCase, GoldenStore, run_case_from_env};

const DATA: &str = "clear
set seed 11
set obs 900
foreach v in x x2 z u {
    gen double `v' = rnormal()
}
gen id = ceil(_n / 10)
gen double re = rnormal() if mod(_n, 10) == 1
replace re = re[_n - 1] if missing(re)
gen w = 1 + mod(_n, 3)
gen gw = 1 + mod(id, 3)
gen s = .3 + .8 * z + .4 * x + u > 0
gen b = x + rnormal() > .2
gen b2 = x - .5 * x2 + .6 * u + .8 * rnormal() > 0
gen o = 1 + (x + rnormal() > -.5) + (x + rnormal() > .7)
gen double c = 9 + x + .5 * u + rnormal()
gen double cs = cond(s, c, .)
gen double bs = cond(s, b2, .)
gen double ct = c + .7 * s
gen double fr = invlogit(.3 * x + .5 * rnormal())
gen double m = x + re + rnormal()
gen mb = .5 * x + re + rnormal() > 0
gen y = floor(-ln(runiform()) * exp(.5 + .4 * x) * 1.5)
gen double tt = -ln(runiform()) * exp(-.4 * x)
stset tt, failure(b2)
global tight tolerance(1e-10) ltolerance(1e-10) nrtolerance(1e-10)
";

/// Compares the return code of each command and, where it is zero, `result`.
fn check(case_id: &str, commands: &[&str], result: &str) {
    let mut script = DATA.to_string();
    let mut scalars = Vec::new();
    for (i, command) in commands.iter().enumerate() {
        write!(
            script,
            "capture {command}\nscalar rc{i} = _rc\nscalar r{i} = cond(_rc, 0, {result})\n"
        )
        .expect("write to a string");
        scalars.extend([format!("scalar(rc{i})"), format!("scalar(r{i})")]);
    }
    script.push_str("* @OBSERVE\n");
    let case = DiffCase::new(case_id, script).require_scalars(scalars);
    run_case_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
}

/// Only a lone `bhhh` without a `vce()` posts OPG standard errors.
#[test]
fn technique_selection_models() {
    check(
        "aie314_technique_selection",
        &[
            "heckman cs x i.w, select(z x) technique(bhhh) $tight",
            "heckman cs x x2 [iw = w] if x < 2, select(z x) technique(nr) technique(bhhh) $tight",
            "heckman cs x x2, select(z x) technique(bhhh 0) $tight",
            "heckman cs x x2, select(z x) technique(bhhh) vce(cluster id) $tight",
            "heckman cs x x2, select(z x) technique(foo) twostep",
            "heckprobit bs x x2, select(z x) technique(bhhh) $tight",
            "etregress ct x x2 [pw = w], treat(s = z x) technique(bhhh) $tight",
            "etregress ct x x2 [aw = w], treat(s = z x) technique(BHHH) $tight",
            "etregress ct x x2, treat(s = z x) technique(nr 2 bhhh 3) $tight",
            "biprobit (b = x i.w) (b2 = x x2), technique(bhhh) $tight",
            "biprobit b b2 x x2 [fw = w], technique(bhhh nr) $tight",
            "mprobit b x x2 [fw = w], technique(bhhh) $tight",
            "mprobit b x x2, technique(bhhh) vce(oim) $tight",
            "clogit b x i.w, group(id) technique(bhhh) $tight",
            "clogit b x x2 [iw = gw] if x < 2, group(id) technique(bhhh) $tight",
            "clogit b x x2, group(id) technique(bfgs bhhh) vce(robust) $tight",
        ],
        "_se[x]",
    );
}

#[test]
fn technique_survival_fractional_and_mixed_models() {
    check(
        "aie314_technique_mixed",
        &[
            "streg x i.w, distribution(weibull) technique(bhhh) $tight",
            "streg x x2, distribution(lognormal) technique(bhhh 0) $tight",
            "streg x x2, distribution(exponential) technique() $tight",
            "fracreg logit fr x x2, technique(bhhh) $tight",
            "fracreg probit fr x, het(x2) technique(dfp) vce(cluster id) $tight",
            "melogit mb x || id:, technique(bhhh) $tight",
            "melogit mb x i.w [iw = w], technique(bhhh) $tight || id:",
            "melogit mb x x2 [fw = w], technique(bhhh) $tight",
            "mepoisson y x || id:, technique(nr bhhh) $tight",
            "metobit m x || id:, technique(bhhh) $tight",
            "mixed m x x2, technique(nr) || id:",
            "xtmixed m x || id:, technique(dfp)",
        ],
        "_se[x]",
    );
}

#[test]
fn technique_and_tolerance_refusals() {
    check(
        "aie314_technique_refusals",
        &[
            "heckman cs x, select(z x) technique(NR)",
            "heckman cs x, select(z x) twostep technique(nr) technique(nr)",
            "heckman cs x, select(z x) twostep tolerance(abc)",
            "heckprobit bs x, select(z x) technique(foo)",
            "heckprobit bs x, select(z x) ltolerance()",
            "etregress ct x, treat(s = z x) twostep technique(nr)",
            "etregress ct x, treat(s = z x) tolerance(-.5)",
            "biprobit b b2 x, technique(nr) technique(bhhh)",
            "biprobit b b2 x, tolerance(1/100)",
            "mprobit o x, technique(5 nr)",
            "mprobit o x, nrtolerance(abc)",
            "clogit b x, group(id) technique(nr -3)",
            "clogit b x, group(id) tolerance(1e-4) tolerance(1e-4)",
            "sureg (c x x2) (m x), technique(nr)",
            "reg3 (c x m) (m x x2 z), ltolerance(1e-5)",
            "sureg (c x x2) (m x), isure tolerance(abc)",
            "stcox x, technique(nr)",
            "stcox x, tolerance(abc)",
            "streg x, distribution(weibull) technique(nr) technique(nr)",
            "streg x, distribution(weibull) nrtolerance",
            "fracreg logit fr x, technique(nr foo)",
            "fracreg logit fr x, tolerance(abc)",
            "mixed m x || id:, technique(bhhh)",
            "mixed m x, technique(nr bhhh) || id:, vce(robust)",
            "mixed m x, technique(nr) || id:, technique(nr)",
            "mixed m x, tolerance(abc) || id:",
            "xtmelogit mb x || id:, technique(bhhh)",
            "melogit mb x || id:, technique(foo)",
            "melogit mb x || id:, tolerance()",
            "melogit mb x [fw = w] || id:, technique(bhhh nr)",
        ],
        "0",
    );
}

/// `scale(#)` is the variance in the Gaussian likelihood.
#[test]
fn glm_gaussian_likelihood_uses_the_given_scale() {
    check(
        "aie314_glm_gaussian_scale",
        &[
            "glm c x x2, scale(3)",
            "glm c x i.w [fw = w], scale(1)",
            "glm c x x2 [aw = w] if x < 1, link(log) scale(.5)",
            "glm c x x2 [iw = w], scale(2)",
            "glm c x x2, scale(x2)",
            "glm c x x2, family(gamma) scale(2)",
        ],
        "e(ll) + e(aic)",
    );
}

/// Stata fits these, but with standard errors or a stopping point that Rustata does not reproduce.
#[test]
fn technique_bhhh_is_refused_where_unsupported() {
    let mut session = StataSession::new(".");
    assert_eq!(session.run_script(DATA).expect("data").rc, 0);
    for command in [
        "clogit b x, group(id) technique(bhhh) vce(robust)",
        "clogit b x, group(id) technique(bhhh) vce(cluster id)",
        "clogit b x [pw = gw], group(id) technique(bhhh)",
        "meologit o x || id:, technique(bhhh)",
        "meoprobit o x || id:, technique(bhhh)",
    ] {
        let error = session.eval(command).expect_err(command);
        assert_eq!(error.rc(), 199, "{command}");
    }
}
