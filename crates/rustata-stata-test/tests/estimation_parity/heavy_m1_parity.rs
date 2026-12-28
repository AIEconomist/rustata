//! Differential parity suite: count (`nbreg`, `gnbreg`, `ztp`, `tnbreg`),
//! censored/interval/truncated (`tobit`, `intreg`, `truncreg`), selection/endogenous-treatment
//! (`heckman`, `heckprobit`, `etregress`), multivariate/conditional discrete (`biprobit`,
//! `mprobit`, `clogit`), and linear equation systems (`sureg`, `reg3`), plus full `predict`
//! contracts, verified black-box against StataNow/SE 19.5.

use rustata_stata_test::{DiffCase, GoldenStore, run_workflow_from_env};

fn run_bundle(case: &DiffCase) {
    run_workflow_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

fn strings(keys: &[&str]) -> Vec<String> {
    keys.iter().map(|k| (*k).to_string()).collect()
}

fn packed_script(fixture: &str, bodies: &[(&str, &str)]) -> String {
    let mut script = format!("{fixture}\n");
    for (body, keep_vars) in bodies {
        script.push_str("estimates clear\npreserve\n");
        script.push_str(body);
        script.push_str("\nkeep ");
        script.push_str(keep_vars);
        script.push_str("\n* @OBSERVE\nrestore\n");
    }
    script
}

const COUNT_FIXTURE: &str = r#"
clear all
set obs 100
gen double x1 = mod(7 * _n, 11) * 0.2 - 1.0
gen double x2 = mod(5 * _n, 9) * 0.25 - 1.0
gen double z1 = mod(3 * _n, 7) * 0.3 - 0.9
gen double ex = 1 + mod(_n, 4) * 0.5
gen double off = 0.2 * x2
gen byte cl = mod(_n, 10) + 1
gen byte cl2 = mod(_n, 2) + 1
gen int fw = mod(_n, 3) + 1
gen int cnt = floor(exp(0.5 + 0.5*x1 - 0.3*x2) * (0.3 + mod(13*_n, 11)/3))
replace cnt = 0 if mod(_n, 5) == 0
gen int poscnt = cnt + 1
gen int poscnt2 = cnt + 2
gen int bigcnt = 1000 + floor(15 * (1 + cnt) + 25 * mod(17*_n, 7))
gen int lvar = cond(_n <= 50, 0, 1)
"#;

const CENSORED_FIXTURE: &str = r#"
clear all
set obs 100
gen double x1 = mod(7 * _n, 11) * 0.2 - 1.0
gen double x2 = mod(5 * _n, 9) * 0.25 - 1.0
gen byte cl = mod(_n, 10) + 1
gen byte cl2 = mod(_n, 2) + 1
gen byte cl4 = mod(_n, 4) + 1
gen double aw = 1.0 + mod(_n, 5) * 0.5
gen double eps = (mod(17*_n, 23) - 11) * 0.25
gen double ystar = 1.0 + 1.2*x1 - 0.8*x2 + eps
gen double y_lc = max(0, ystar)
gen double y_both = min(2.0, max(0, ystar))
gen double y_lo = cond(ystar < 0, ., floor(ystar))
gen double y_hi = cond(ystar > 2.0, ., ceil(ystar))
replace y_lo = ystar if ystar >= 0.5 & ystar <= 1.5
replace y_hi = ystar if ystar >= 0.5 & ystar <= 1.5
gen double y_trunc = ystar if ystar > 0
"#;

const SELECTION_FIXTURE: &str = r#"
clear all
set obs 150
gen double x1 = mod(7 * _n, 11) * 0.2 - 1.0
gen double x2 = mod(5 * _n, 9) * 0.25 - 1.0
gen double z1 = mod(13 * _n, 17) * 0.2 - 1.5
gen double off1 = 0.15 * x2
gen double off2 = -0.1 * x1
gen byte cl = mod(_n, 15) + 1
gen byte g3 = mod(_n, 3)
gen byte g4 = mod(_n, 4)
gen double alt = 1 - x1
gen double aw = 1.0 + mod(_n, 5) * 0.5
gen double u1 = (mod(19 * _n, 29) - 14) * 0.15
gen double u2 = 0.6 * u1 + (mod(23 * _n, 31) - 15) * 0.12
gen byte sel = (0.4 + 0.7*x1 + 0.9*z1 + u1 > 0)
gen double y = 1.5 + 0.8*x1 - 0.5*x2 + u2 if sel == 1
gen byte yb = (0.3 + 0.8*x1 - 0.6*x2 + u2 > 0) if sel == 1
gen double y_et = 1.0 + 0.7*x1 - 0.4*x2 + 1.2*sel + u2
"#;

const MULTI_FIXTURE: &str = r#"
clear all
set obs 150
gen double x1 = mod(7 * _n, 11) * 0.2 - 1.0
gen double x2 = mod(5 * _n, 9) * 0.25 - 1.0
gen double z1 = mod(13 * _n, 17) * 0.2 - 1.5
gen double z2 = mod(11 * _n, 19) * 0.2 - 1.5
gen byte cl = mod(_n, 15) + 1
gen byte g3 = mod(_n, 3)
gen byte g4 = mod(_n, 4)
gen double alt = 1 - x1
gen double aw = 1.0 + mod(_n, 5) * 0.5
gen double u1 = (mod(19 * _n, 29) - 14) * 0.15
gen double u2 = 0.5 * u1 + (mod(23 * _n, 31) - 15) * 0.12
gen byte b1 = (0.3 + 0.8*x1 - 0.5*x2 + u1 > 0)
gen byte b2 = (-0.2 + 0.6*x1 + 0.7*z1 + u2 > 0)
gen byte cat = 1 + (0.6*x1 + u1 > 0.2) + (0.5*x2 + u2 > 0.3)
gen int grp = ceil(_n / 5)
gen int cl_grp = ceil(grp / 3)
gen int grp_fw = mod(grp, 3) + 1
gen byte ycl = (0.7*x1 - 0.4*x2 + u1 > 0)
replace ycl = 0 if grp == 1
replace ycl = 1 if grp == 2
gen double y1 = 1.0 + 0.8*x1 - 0.4*x2 + 0.5*z1 + u1
gen double y2 = -0.5 + 0.3*y1 + 0.6*x1 + 0.7*z2 + u2
"#;

#[test]
fn heavy_m1_nbreg_gnbreg() {
    let script = packed_script(
        COUNT_FIXTURE,
        &[
            (
                "nbreg cnt x1 x2\n\
                 predict double pn, n\n\
                 predict double pir, ir\n\
                 predict double pxb, xb\n\
                 predict double psp, stdp\n\
                 predict double p0, pr(0)\n\
                 predict double p13, pr(1,3)",
                "pn pir pxb psp p0 p13",
            ),
            ("nbreg cnt x1 x2, dispersion(constant)", "cnt"),
            (
                "nbreg cnt x1 x2, exposure(ex) vce(robust)\n\
                 predict double pn, n\n\
                 predict double pir, ir\n\
                 predict double pxb, xb\n\
                 predict double pxb0, xb nooffset",
                "pn pir pxb pxb0",
            ),
            ("nbreg cnt x1 x2, offset(off) vce(cluster cl) irr", "cnt"),
            ("nbreg cnt x1 x2, noconstant", "cnt"),
            ("nbreg cnt x1 x2 [fw=fw]", "cnt"),
            ("nbreg cnt x1 x2, vce(opg)", "cnt"),
            (
                "gnbreg cnt x1 x2, lnalpha(z1)\n\
                 predict double pn, n\n\
                 predict double p0, pr(0)",
                "pn p0",
            ),
            ("gnbreg cnt x1 x2, lnalpha(z1) vce(opg)", "cnt"),
            ("gnbreg cnt x1 x2", "cnt"),
            ("nbreg cnt x1 x2, vce(cluster cl2)", "cnt"),
        ],
    );
    let case = DiffCase::workflow("heavy_m1_nbreg_gnbreg", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(ll)",
            "e(df_m)",
            "e(rank)",
            "e(converged)",
            "e(cmd)",
            "e(depvar)",
            "e(vce)",
            "e(chi2type)",
        ]))
        .optional_scalars(strings(&[
            "e(chi2)",
            "e(p)",
            "e(ll_0)",
            "e(r2_p)",
            "e(ll_c)",
            "e(chi2_c)",
            "e(alpha)",
            "e(delta)",
            "e(dispers)",
            "e(offset)",
            "e(N_clust)",
            "e(clustvar)",
            "e(vcetype)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)"]))
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-6, 1e-5);
    run_bundle(&case);
}

#[test]
fn heavy_m1_ztp_tnbreg() {
    let script = packed_script(
        COUNT_FIXTURE,
        &[
            (
                "ztp poscnt x1 x2\n\
                 predict double pn, n\n\
                 predict double pir, ir\n\
                 predict double pcm, cm\n\
                 predict double pxb, xb\n\
                 predict double psp, stdp",
                "pn pir pcm pxb psp",
            ),
            ("ztp poscnt x1 x2, exposure(ex) vce(robust)", "poscnt"),
            ("ztp poscnt x1 x2, vce(opg)", "poscnt"),
            (
                "tnbreg poscnt x1 x2\n\
                 predict double pn, n\n\
                 predict double pcm, cm\n\
                 predict double pxb, xb\n\
                 predict double psp, stdp\n\
                 predict double p1, pr(1)\n\
                 predict double cp13, cpr(1,3)",
                "pn pcm pxb psp p1 cp13",
            ),
            ("tnbreg poscnt x1 x2, vce(opg)", "poscnt"),
            ("tnbreg poscnt2 x1 x2, ll(1)", "poscnt2"),
            ("tnbreg bigcnt x1 x2, ll(999)", "bigcnt"),
            ("tnbreg poscnt2 x1 x2, ll(1) vce(cluster cl)", "poscnt2"),
            ("tnbreg poscnt x1 x2, vce(cluster cl2)", "poscnt"),
            (
                "tnbreg poscnt2 x1 x2, ll(lva)\n\
                 predict double pcm, cm\n\
                 predict double cp24, cpr(2,4)\n\
                 predict double cp13, cpr(1,3)",
                "pcm cp24 cp13",
            ),
        ],
    );
    let case = DiffCase::workflow("heavy_m1_ztp_tnbreg", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(ll)",
            "e(ll_0)",
            "e(r2_p)",
            "e(df_m)",
            "e(rank)",
            "e(converged)",
            "e(cmd)",
            "e(depvar)",
            "e(vce)",
            "e(chi2type)",
        ]))
        .optional_scalars(strings(&[
            "e(chi2)",
            "e(p)",
            "e(ll_c)",
            "e(chi2_c)",
            "e(alpha)",
            "e(llopt)",
            "e(offset)",
            "e(N_clust)",
            "e(clustvar)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)"]))
        .require_sample(true)
        .compare_dataset(true)
        // Stata's numerical Hessian on tnbreg with ll(varname) exhibits ~1.1e-4 relative noise
        // on V[lnalpha, lnalpha] relative to an exact high-precision Hessian.
        .tolerances(1e-5, 2e-4);
    run_bundle(&case);
}

#[test]
fn heavy_m1_tobit_intreg_truncreg() {
    let script = packed_script(
        CENSORED_FIXTURE,
        &[
            (
                "tobit y_lc x1 x2, ll(0)\n\
                 predict double pxb, xb\n\
                 predict double psp, stdp\n\
                 predict double pys, ystar(0,.)\n\
                 predict double pe, e(0,.)\n\
                 predict double ppr, pr(0,2)",
                "pxb psp pys pe ppr",
            ),
            ("tobit y_both x1 x2, ll(0) ul(2) vce(robust)", "y_both"),
            ("tobit y_lc x1 x2, ll vce(cluster cl)", "y_lc"),
            ("tobit y_lc x1 x2 [aw=aw], ll(0)", "y_lc"),
            ("tobit y_lc x1 x2 [aw=aw], ll(0) vce(robust)", "y_lc"),
            ("tobit y_lc x1 x2, ll(0) vce(opg)", "y_lc"),
            ("tobit y_lc x1 x2, ll(0) vce(cluster cl2)", "y_lc"),
            ("tobit y_lc x1 x2, ll(0) vce(cluster cl4)", "y_lc"),
            ("tobit y_lc x1 x2, ll(0) noconstant", "y_lc"),
            (
                "intreg y_lo  y_hi x1 x2\n\
                 predict double pxb, xb\n\
                 predict double psp, stdp\n\
                 predict double ppr, pr(0,2)\n\
                 predict double pe, e(0,2)\n\
                 predict double pys, ystar(0,2)",
                "pxb psp ppr pe pys",
            ),
            ("intreg y_lo y_hi x1 x2 [aw=aw]", "y_lo"),
            ("intreg y_lo y_hi x1 x2, vce(robust)", "y_lo"),
            ("intreg y_lo y_hi x1 x2, vce(opg)", "y_lo"),
            ("intreg y_lo y_hi x1 x2, vce(cluster cl)", "y_lo"),
            (
                "truncreg y_trunc x1 x2, ll(0)\n\
                 predict double pxb, xb\n\
                 predict double psp, stdp\n\
                 predict double pe, e(0,.)\n\
                 predict double ppr, pr(0,.)",
                "pxb psp pe ppr",
            ),
            ("truncreg y_trunc x1 x2, ll(0) ul(3) vce(robust)", "y_trunc"),
        ],
    );
    let case = DiffCase::workflow("heavy_m1_tobit_intreg_truncreg", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(ll)",
            "e(df_m)",
            "e(rank)",
            "e(converged)",
            "e(cmd)",
            "e(depvar)",
            "e(vce)",
        ]))
        .optional_scalars(strings(&[
            "e(chi2)",
            "e(F)",
            "e(p)",
            "e(chi2type)",
            "e(df_r)",
            "e(ll_0)",
            "e(r2_p)",
            "e(N_unc)",
            "e(N_lc)",
            "e(N_rc)",
            "e(N_int)",
            "e(N_bf)",
            "e(sigma)",
            "e(se_sigma)",
            "e(llopt)",
            "e(ulopt)",
            "e(N_clust)",
            "e(clustvar)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)"]))
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-5, 1e-4);
    run_bundle(&case);
}

/// The base of `2.g 3.g` is the lowest level in the sample that the list does not name. Beside an
/// interaction with `g` it is the lowest level, named or not. `version 14` and `vce(bootstrap)` have
/// the lowest named one.
#[test]
fn tobit_listed_levels() {
    let models = [
        "x1 2.cl4 3.cl4, ll(0)",
        "x1 1.cl4 2.cl4 3.cl4, ll(0) vce(robust)",
        "x1 3.cl4 4.cl4 if cl4 > 1 [aw=aw], ll(0)",
        "x1 1.cl4 2.cl4 2.cl4#c.x1, ll(0)",
        "x1 2o.cl4 3.cl4 4.cl4, ll(0)",
        "x1 2b.cl4 3.cl4, ll(0)",
        "x1 2.cl4, ll(0)",
        "x1 2.cl4 3.cl4, ll(0) vce(bootstrap, reps(3) seed(1))",
        "x1 1.cl4 2.cl4 3.cl4, ll(0) vce(bootstrap, reps(3) seed(1))",
    ];
    let mut script = format!("{CENSORED_FIXTURE}\nkeep y_lc x1 cl4 aw\n");
    script
        .push_str("quietly version 14: tobit y_lc x1 2.cl4 3.cl4, ll(0)\nscalar old_ll = e(ll)\n");
    for model in models {
        script.push_str(&format!(
            "quietly tobit y_lc {model}\nscalar se = _se[x1]\n* @OBSERVE\n"
        ));
    }
    let case = DiffCase::workflow("tobit_listed_levels", script)
        .require_scalars(strings(&[
            "scalar(old_ll)",
            "scalar(se)",
            "e(N)",
            "e(ll)",
            "e(ll_0)",
            "e(df_m)",
            "e(rank)",
        ]))
        .require_matrices(strings(&["e(b)"]))
        .tolerances(1e-5, 1e-4);
    run_bundle(&case);
}

#[test]
fn heavy_m1_selection_models() {
    let script = packed_script(
        SELECTION_FIXTURE,
        &[
            (
                "heckman y x1 x2, select(x1 z1)\n\
                 predict double pxb, xb\n\
                 predict double pyc, ycond\n\
                 predict double pye, yexpected\n\
                 predict double pps, psel\n\
                 predict double pmi, mills\n\
                 predict double pxs, xbsel\n\
                 predict double psp, stdp",
                "pxb pyc pye pps pmi pxs psp",
            ),
            (
                "heckman y x1 x2, select(sel = x1 z1) vce(robust) mills(m_hat)",
                "m_hat",
            ),
            ("heckman y x1 x2, select(sel = x1 z1) vce(opg)", "y"),
            (
                "heckman y x1 x2, select(x1 z1) twostep vce(conventional) mills(m_2s)\n\
                 predict double pxb, xb\n\
                 predict double pyc, ycond\n\
                 predict double pmi, mills",
                "m_2s pxb pyc pmi",
            ),
            (
                "heckprobit yb x1 x2, select(sel = x1 z1, offset(off2)) offset(off1)\n\
                 predict double ppm, pmarg\n\
                 predict double ppc, pcond\n\
                 predict double pp11, p11\n\
                 predict double pp10, p10\n\
                 predict double pps, psel\n\
                 predict double pxb, xb\n\
                 predict double pxb0, xb nooffset",
                "ppm ppc pp11 pp10 pps pxb pxb0",
            ),
            (
                "heckprobit yb x1 x2, select(sel = x1 z1) vce(cluster cl)",
                "yb",
            ),
            (
                "etregress y_et x1 x2, treat(sel = x1 z1) hazard(ehaz)\n\
                 predict double pxb, xb\n\
                 predict double pyc, yctrt\n\
                 predict double pyn, ycntrt\n\
                 predict double pcte, cte\n\
                 predict double ppt, ptrt\n\
                 predict double psp, stdp",
                "ehaz pxb pyc pyn pcte ppt psp",
            ),
            (
                "etregress y_et x1 x2 [aw=aw], treat(sel = x1 z1) hazard(ehaz_aw)",
                "ehaz_aw",
            ),
            (
                "etregress y_et x1 x2 i.sel#c.x1, treat(sel = x1 z1)\n\
                 predict double pcte, cte\n\
                 predict double pyc, yctrt\n\
                 predict double pyn, ycntrt",
                "pcte pyc pyn",
            ),
            (
                "etregress y_et i.sel##c.x1 x2, treat(sel = x1 z1)\n\
                 predict double pcte, cte\n\
                 predict double pyc, yctrt\n\
                 predict double pyn, ycntrt",
                "pcte pyc pyn",
            ),
            ("etregress y_et x1 sel x2, treat(sel = x1 z1)", "y_et"),
            ("etregress y_et x1 x2 i.sel, treat(sel = x1 z1)", "y_et"),
            ("etregress y_et i.sel#c.x1 x2, treat(sel = x1 z1)", "y_et"),
            ("etregress y_et x1 x2 i.g3, treat(sel = x1 z1)", "y_et"),
            ("etregress y_et x1 x2, treat(sel = x1 z1 i.g3)", "y_et"),
            ("etregress y_et x1 sel i.sel x2, treat(sel = x1 z1)", "y_et"),
            ("etregress y_et x1 i.sel sel x2, treat(sel = x1 z1)", "y_et"),
            ("etregress y_et x1 0.sel x2, treat(sel = x1 z1)", "y_et"),
            (
                "etregress y_et x1 0.sel 1.sel x2, treat(sel = x1 z1) noconstant",
                "y_et",
            ),
            (
                "etregress y_et x1 1.sel 0.sel x2, treat(sel = x1 z1)",
                "y_et",
            ),
            (
                "etregress y_et x1 0.sel 0.sel x2, treat(sel = x1 z1)",
                "y_et",
            ),
            ("etregress y_et x1 ib1.sel x2, treat(sel = x1 z1)", "y_et"),
            (
                "etregress y_et x1 ibn.sel x2, treat(sel = x1 z1) noconstant",
                "y_et",
            ),
            (
                "etregress y_et x1 ib1.sel x2, treat(sel = x1 z1) twostep",
                "y_et",
            ),
            (
                "etregress y_et x1 0.sel sel x2, treat(sel = x1 z1) twostep",
                "y_et",
            ),
            (
                "etregress y_et x1 o.sel sel x2, treat(sel = x1 z1) twostep",
                "y_et",
            ),
            (
                "etregress y_et x1 sel o.sel x2, treat(sel = x1 z1) twostep",
                "y_et",
            ),
            (
                "etregress y_et x1 o.sel sel x2, treat(sel = x1 z1) twostep noconstant",
                "y_et",
            ),
            (
                "etregress y_et o.x1 x1 x2, treat(sel = x1 z1) twostep",
                "y_et",
            ),
            ("etregress y_et o.x1 x2, treat(sel = x1 z1) twostep", "y_et"),
            (
                "etregress y_et alt x1 x2, treat(sel = x1 z1) twostep",
                "y_et",
            ),
            (
                "etregress y_et x1 x2 c.x1#c.x2, treat(sel = x1 z1 c.x2#c.x1) twostep",
                "y_et",
            ),
            (
                "etregress y_et x1 x2 c.x2#c.x1, treat(sel = x1 z1 c.x1#c.x2) twostep",
                "y_et",
            ),
            (
                "etregress y_et x1 x2 co.x1#co.x2, treat(sel = x1 z1 c.x2#c.x1) twostep",
                "y_et",
            ),
            (
                "etregress y_et x1 x2 c.x1#c.x2, treat(sel = x1 z1 co.x2#co.x1) twostep",
                "y_et",
            ),
            (
                "etregress y_et x1 0.sel x2, treat(sel = x1 z1) twostep",
                "y_et",
            ),
            (
                "etregress y_et x1 sel 0.sel x2, treat(sel = x1 z1) twostep",
                "y_et",
            ),
            (
                "etregress y_et x1 alt x2, treat(sel = x1 z1) twostep",
                "y_et",
            ),
            (
                "etregress y_et x1 0.sel 1.sel x2, treat(sel = x1 z1) twostep noconstant",
                "y_et",
            ),
            (
                "etregress y_et x1 0.sel 0.sel x2, treat(sel = x1 z1) twostep",
                "y_et",
            ),
            (
                "etregress y_et x1 sel x2, treat(sel = x1 z1) twostep",
                "y_et",
            ),
            (
                "etregress y_et i.sel##c.x1 x2, treat(sel = x1 z1) twostep",
                "y_et",
            ),
            (
                "etregress y_et x1 x2, treat(sel = x1 z1) pou\n\
                 predict double pcte, cte\n\
                 predict double pyc, yctrt\n\
                 predict double pyn, ycntrt",
                "pcte pyc pyn",
            ),
            (
                "etregress y_et x1 x2, treat(sel = x1 z1) vce(robust)",
                "y_et",
            ),
            (
                "etregress y_et x1 x2, treat(sel = x1 z1) twostep vce(conventional)",
                "y_et",
            ),
        ],
    );
    let case = DiffCase::workflow("heavy_m1_selection_models", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(df_m)",
            "e(chi2)",
            "e(p)",
            "e(rank)",
            "e(cmd)",
            "e(depvar)",
            "e(vce)",
        ]))
        .optional_scalars(strings(&[
            "e(rho)",
            "e(rho0)",
            "e(rho1)",
            "e(ll)",
            "e(ll_c)",
            "e(chi2_c)",
            "e(chi2_ct)",
            "e(p_c)",
            "e(sigma)",
            "e(sigma0)",
            "e(sigma1)",
            "e(lambda)",
            "e(lambda0)",
            "e(lambda1)",
            "e(selambda)",
            "e(selambda0)",
            "e(selambda1)",
            "e(N_selected)",
            "e(N_nonselected)",
            "e(method)",
            "e(poutcomes)",
            "e(offset1)",
            "e(offset2)",
            "e(N_clust)",
            "e(clustvar)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)"]))
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-5, 1e-4);
    run_bundle(&case);
}

#[test]
fn heavy_m1_biprobit_mprobit_clogit() {
    let script = packed_script(
        MULTI_FIXTURE,
        &[
            (
                "biprobit b1  b2 x1 x2\n\
                 predict double pp11, p11\n\
                 predict double pp10, p10\n\
                 predict double pp01, p01\n\
                 predict double pp00, p00\n\
                 predict double pm1, pmarg1\n\
                 predict double pm2, pmarg2\n\
                 predict double pxb1, xb1\n\
                 predict double pxb2, xb2\n\
                 predict double psp1, stdp1",
                "pp11 pp10 pp01 pp00 pm1 pm2 pxb1 pxb2 psp1",
            ),
            ("biprobit (b1 = x1 x2) (b2 = x1 z1), vce(robust)", "b1"),
            ("biprobit (b1 = x1 x2) (b2 = x1 z1), vce(opg)", "b1"),
            ("biprobit (b1 = x1 x2) (b2 = x1 z1), vce(cluster cl)", "b1"),
            (
                "mprobit cat x1 x2\n\
                 predict double mp*, pr\n\
                 predict double mpxb, xb outcome(2)\n\
                 predict double mpsp, stdp outcome(3)",
                "mp* mpxb mpsp",
            ),
            (
                "mprobit cat x1 x2, probitparam\n\
                 predict double mpsp2, stdp outcome(2)",
                "mpsp2",
            ),
            ("mprobit cat x1 x2, probitparam vce(opg)", "cat"),
            ("mprobit cat x1 x2, probitparam vce(robust)", "cat"),
            ("mprobit cat x1 x2, probitparam vce(cluster cl)", "cat"),
            ("mprobit cat x1 x2, baseoutcome(2) vce(robust)", "cat"),
            (
                "clogit ycl x1 x2, group(grp)\n\
                 predict double p1, pc1\n\
                 predict double p0, pu0\n\
                 predict double pxb, xb\n\
                 predict double psp, stdp",
                "p1 p0 pxb psp",
            ),
            ("clogit ycl x1 x2, group(grp) vce(robust) or", "ycl"),
            (
                "clogit ycl x1 x2 [fw=grp_fw], group(grp) vce(robust)",
                "ycl",
            ),
            ("clogit ycl x1 x2 [fw=grp_fw], group(grp) vce(opg)", "ycl"),
            ("clogit ycl x1 x2, group(grp) vce(cluster cl_grp)", "ycl"),
            ("clogit ycl x1 x2, group(grp) vce(cluster cl) nonest", "ycl"),
        ],
    );
    let case = DiffCase::workflow("heavy_m1_biprobit_mprobit_clogit", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(ll)",
            "e(df_m)",
            "e(chi2)",
            "e(p)",
            "e(rank)",
            "e(converged)",
            "e(cmd)",
            "e(depvar)",
            "e(vce)",
        ]))
        .optional_scalars(strings(&[
            "e(rho)",
            "e(ll_c)",
            "e(chi2_c)",
            "e(chi2_ct)",
            "e(ll_0)",
            "e(r2_p)",
            "e(N_drop)",
            "e(N_group_drop)",
            "e(multiple)",
            "e(k_out)",
            "e(k_indvars)",
            "e(baseout)",
            "e(i_base)",
            "e(ibaseout)",
            "e(k_points)",
            "e(probitparam)",
            "e(group)",
            "e(N_clust)",
            "e(clustvar)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)"]))
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-5, 1e-4);
    run_bundle(&case);
}

#[test]
fn heavy_m1_sureg_reg3() {
    let script = packed_script(
        MULTI_FIXTURE,
        &[
            (
                "sureg (y1 x1 x2 z1) (y2 x1 z2)\n\
                 predict double py1, eq(y1)\n\
                 predict double py2, eq(#2)\n\
                 predict double er1, residuals eq(y1)\n\
                 predict double sp2, stdp eq(y2)",
                "py1 py2 er1 sp2",
            ),
            ("sureg (y1 y2 = x1 x2)", "y1"),
            ("sureg (y1 x1 x2 z1) (y2 x1 z2), corr", "y1"),
            ("sureg (y1 x1 x2 z1) (y2 x1 z2), isure", "y1"),
            ("sureg (y1 x1 x2 z1) (y2 x1 z2), dfk small", "y1"),
            ("sureg (y1 x1 x2 z1) (y2 x1 z2), small", "y1"),
            ("sureg (y1 x1 x2 z1, noconstant) (y2 x1 z2)", "y1"),
            ("sureg (y1 x1) (y2 x2) z1", "y1"),
            (
                "reg3 (y1 x1 x2 z1) (y2 y1 x1 z2)\n\
                 predict double py2, eq(y2)\n\
                 predict double er2, residuals eq(y2)",
                "py2 er2",
            ),
            ("reg3 (y1 = x1 x2 z1) (y2 = y1 x1 z2), noconstant", "y1"),
            ("reg3 (y1 = x1 x2) (y2 = y1 x1), noconstant", "y1"),
            (
                "reg3 (y1 = x1 x2) (y2 = y1 x1), inst(x1 x2) noconstant",
                "y1",
            ),
            ("reg3 (y1 = x1 x2) (y2 = y1 z2), inst(x1 z1 z2)", "y1"),
            (
                "reg3 (y1 = x1 x2) (y2 = y1 z2), inst(c.x1#c.x2 z1 z2)",
                "y1",
            ),
            (
                "reg3 (y1 = x1 x2) (y2 = y1 z2), inst(i.g4#c.x1 z1 z2)",
                "y1",
            ),
            (
                "reg3 (y1 = x1 x2) (y2 = y1 z2), inst(0.g4#c.x1 z1 z2 x2)",
                "y1",
            ),
            (
                "reg3 (y1 = x1 x2) (y2 = y1 z2), inst(i.g4#c.x1 i.g3#c.x1 z1 z2)",
                "y1",
            ),
            ("reg3 (y1 = x1 x2) (y2 = y1 z2), inst(i.g3 z1 z2)", "y1"),
            ("reg3 (y1 = x1 x2) (y2 = y1 z2), exog(i.g3)", "y1"),
            ("reg3 (y1 = i.cat x1) (y2 = y1 c.x1#c.x2)", "y1"),
            ("reg3 (y1 x1 x2 z1) (y2 y1 x1 z2), 2sls", "y1"),
            ("reg3 (y1 x1 x2 z1) (y2 y1 x1 z2), ols", "y1"),
            ("reg3 (y1 x1 x2 z1) (y2 y1 x1 z2), mvreg", "y1"),
            ("reg3 (y1 x1 x2 z1) (y2 y1 x1 z2), ireg3", "y1"),
            (
                "reg3 (y1 = x1 x2 z1) (y2 = y1 x1 z2), endog(y1 y2) exog(x1 x2 z1 z2)",
                "y1",
            ),
        ],
    );
    let case = DiffCase::workflow("heavy_m1_sureg_reg3", script)
        .require_scalars(strings(&[
            "e(N)",
            "e(k)",
            "e(k_eq)",
            "e(rank)",
            "e(rss_1)",
            "e(rss_2)",
            "e(mss_1)",
            "e(mss_2)",
            "e(rmse_1)",
            "e(rmse_2)",
            "e(r2_1)",
            "e(r2_2)",
            "e(df_m1)",
            "e(df_m2)",
            "e(p_1)",
            "e(p_2)",
            "e(cmd)",
            "e(depvar)",
            "e(eqnames)",
            "e(method)",
        ]))
        .optional_scalars(strings(&[
            "e(chi2_1)",
            "e(chi2_2)",
            "e(F_1)",
            "e(F_2)",
            "e(df_r)",
            "e(dfk2_adj)",
            "e(chi2_bp)",
            "e(df_bp)",
            "e(ll)",
            "e(exog)",
            "e(endog)",
        ]))
        .require_matrices(strings(&["e(b)", "e(V)", "e(Sigma)"]))
        .require_sample(true)
        .compare_dataset(true)
        .tolerances(1e-6, 1e-5);
    run_bundle(&case);
}

#[test]
fn heavy_m1_error_and_edge_contracts() {
    use rustata_kernel::session::StataSession;

    let mut s = StataSession::new(".");
    s.run_script(
        r#"
clear all
set obs 40
gen double x1 = mod(7 * _n, 11) * 0.2 - 1.0
gen double x2 = mod(5 * _n, 9) * 0.25 - 1.0
gen double z1 = mod(3 * _n, 7) * 0.3 - 0.9
gen double y = 1.0 + 0.5*x1 + 0.3*x2 + 0.1*mod(13*_n, 17)
gen double y2 = 0.5 + 0.4*y - 0.2*x1 + 0.1*mod(11*_n, 19)
gen int cnt = mod(_n, 4) + 1
gen byte b1 = (x1 + 0.7*z1 + 1.2*x2 > 0)
gen byte b2 = (x2 > 0)
gen int grp = ceil(_n / 4)
gen int bad_cl = mod(_n, 3) + 1
gen double bad_w = _n
gen double y_lo = 2.0
gen double y_hi = 1.0
gen int bad_trt = mod(_n, 3)
gen double huge_cat = cond(_n <= 20, 1e20, 2e20)
"#,
    )
    .unwrap();

    // 1. constraints() must fail loudly with r(199), not silently ignore
    let err = s
        .eval("sureg (y = x1) (y2 = x2), constraints(1)")
        .unwrap_err();
    assert_eq!(err.rc(), 199);

    // 2. Unsupported VCEs rejected with r(198), never substituted
    assert_eq!(s.eval("nbreg cnt x1, vce(eim)").unwrap_err().rc(), 198);
    assert_eq!(
        s.eval("nbreg cnt x1 [pw=bad_w], vce(oim)")
            .unwrap_err()
            .rc(),
        198
    );
    assert_eq!(
        s.eval("nbreg cnt x1 [pw=bad_w], vce(opg)")
            .unwrap_err()
            .rc(),
        198
    );
    assert_eq!(
        s.eval("heckman y x1, select(b1 = x1 z1) twostep vce(robust)")
            .unwrap_err()
            .rc(),
        198
    );
    assert_eq!(
        s.eval("heckman y x1, select(b1 = x1 z1) twostep vce(oim)")
            .unwrap_err()
            .rc(),
        198
    );
    assert_eq!(
        s.eval("etregress y x1, treat(b1 = x1 z1) twostep vce(robust)")
            .unwrap_err()
            .rc(),
        198
    );
    assert_eq!(
        s.eval("etregress y x1, treat(b1 = x1 z1) twostep vce(oim)")
            .unwrap_err()
            .rc(),
        198
    );

    // 3. etregress twostep rejects predict, cte (r(198)), non-binary treat (r(450)), treat offset (r(198))
    s.eval("etregress y x1, treat(b1 = x1 z1) twostep").unwrap();
    assert_eq!(s.eval("predict double c_bad, cte").unwrap_err().rc(), 198);
    assert_eq!(
        s.eval("etregress y x1, treat(bad_trt = x1 z1)")
            .unwrap_err()
            .rc(),
        450
    );
    assert_eq!(
        s.eval("etregress y x1, treat(b1 = x1 z1, offset(x2))")
            .unwrap_err()
            .rc(),
        198
    );

    // 4. clogit group-weight constancy (r(407)) & cluster nesting (r(459))
    assert_eq!(
        s.eval("clogit b1 x1 [pw=bad_w], group(grp)")
            .unwrap_err()
            .rc(),
        407
    );
    assert_eq!(
        s.eval("clogit b1 x1, group(grp) vce(cluster bad_cl)")
            .unwrap_err()
            .rc(),
        459
    );

    // 5. reg3 underidentified -> r(481), interaction inst underidentified -> r(481),
    //    conflicting system options -> r(198), junk tail -> r(198)
    assert_eq!(
        s.eval("reg3 (y = y2 x1 x2) (y2 = y x1 x2)")
            .unwrap_err()
            .rc(),
        481
    );
    assert_eq!(
        s.eval("reg3 (y = x1 x2) (y2 = y), inst(c.x1#c.x2)")
            .unwrap_err()
            .rc(),
        481
    );
    assert_eq!(
        s.eval("sureg (y = x1) (y2 = x2), noconstant")
            .unwrap_err()
            .rc(),
        198
    );
    assert_eq!(
        s.eval("sureg (y = x1) (y2 = x2), ols").unwrap_err().rc(),
        198
    );
    assert_eq!(
        s.eval("sureg (y = x1) (y2 = x2), 2sls").unwrap_err().rc(),
        198
    );
    assert_eq!(
        s.eval("reg3 (y = x1) (y2 = x2), ols 2sls")
            .unwrap_err()
            .rc(),
        198
    );
    assert_eq!(
        s.eval("reg3 (y = x1) (y2 = y x2), inst(x1 z1) exog(x2)")
            .unwrap_err()
            .rc(),
        198
    );
    assert_eq!(
        s.eval("reg3 (y = x1) (y2 = y x2), inst(x1 z1) endog(y2)")
            .unwrap_err()
            .rc(),
        198
    );
    assert_eq!(
        s.eval("reg3 (y = x1) (y2 = x2), mvreg corr")
            .unwrap_err()
            .rc(),
        198
    );
    assert_eq!(
        s.eval("sureg (y = x1) (y2 = x2) junk_tok")
            .unwrap_err()
            .rc(),
        198
    );
    assert_eq!(
        s.eval("biprobit (b1 = x1) (b2 = x2) junk_tok")
            .unwrap_err()
            .rc(),
        198
    );

    // 6. Disallowed weight types, intreg l > u -> r(498), bare truncreg ll -> r(198)
    assert_eq!(
        s.eval("sureg (y = x1) (y2 = x2) [pw=bad_w]")
            .unwrap_err()
            .rc(),
        101
    );
    assert_eq!(
        s.eval("sureg (y = x1) (y2 = x2) [iw=bad_w]")
            .unwrap_err()
            .rc(),
        101
    );
    assert_eq!(
        s.eval("heckman y x1 [aw=bad_w], select(b1 = x1 z1)")
            .unwrap_err()
            .rc(),
        101
    );
    assert_eq!(
        s.eval("heckprobit b2 x1 [aw=bad_w], select(b1 = x1 z1)")
            .unwrap_err()
            .rc(),
        101
    );
    assert_eq!(
        s.eval("biprobit b1 b2 x1 [aw=bad_w]").unwrap_err().rc(),
        101
    );
    assert_eq!(s.eval("intreg y_lo y_hi x1").unwrap_err().rc(), 498);
    assert_eq!(s.eval("truncreg y x1, ll").unwrap_err().rc(), 198);

    // 7. mprobit huge integer outcomes do not panic
    s.eval("mprobit huge_cat x1").unwrap();

    // 8. mills() does not leak into dataset when estimation fails
    let _ = s.eval("heckman y x1, select(b1 = x1 z1) twostep mills(leaked_m) vce(robust)");
    assert!(s.dataset().variable("leaked_m").is_none());

    // 9. Rank-deficient 2-cluster intreg posts df_m=0 and missing chi2/p
    s.run_script(
        r#"
gen byte cl2 = mod(_n, 2) + 1
gen double ilo = cond(y < 1.2, ., y)
gen double ihi = cond(y > 2.0, ., y + 0.3)
"#,
    )
    .unwrap();
    s.eval("intreg ilo ihi x1 x2, vce(cluster cl2)").unwrap();
    s.eval("assert e(df_m) == 0 & missing(e(chi2)) & missing(e(p))")
        .unwrap();

    // 10. reg3 with huge-scale covariates alongside unit-scale regressors remains identified;
    //     order-condition failure returns r(481) before 1st-stage endogenous factor r(198).
    s.eval("gen double huge_x = 1e8 * x1").unwrap();
    s.eval("reg3 (y = huge_x x2 z1) (y2 = y huge_x x2)")
        .unwrap();
    s.eval("gen byte g3 = mod(_n, 3)").unwrap();
    s.eval("gen double z2 = mod(11 * _n, 13) * 0.2 - 1.0")
        .unwrap();
    assert_eq!(
        s.eval("reg3 (y = i.g3 x2) (y2 = y z1), inst(z1 x1 x2)")
            .unwrap_err()
            .rc(),
        481
    );
    assert_eq!(
        s.eval("reg3 (y = i.g3 x2) (y2 = y z1), inst(z1 z2 x1 x2)")
            .unwrap_err()
            .rc(),
        198
    );

    // 11. Count predict option validation: nbreg rejects cm/cpr, tnbreg constant ll rejects lo <= ll
    s.eval("nbreg cnt x1 x2").unwrap();
    assert_eq!(s.eval("predict double cm_bad, cm").unwrap_err().rc(), 198);
    assert_eq!(
        s.eval("predict double cpr_bad, cpr(1,2)").unwrap_err().rc(),
        198
    );
    s.eval("gen int cnt2 = cnt + 2").unwrap();
    s.eval("tnbreg cnt2 x1 x2, ll(1)").unwrap();
    assert_eq!(
        s.eval("predict double cpr_lo, cpr(1,2)").unwrap_err().rc(),
        198
    );

    // 12. etregress ib1.sel with noconstant preserves 0.sel / 1b.sel and converges cleanly;
    //     conflicting factor bases across outcome and treatment equations return r(198).
    s.eval("etregress y x1 ib1.b1 x2, treat(b1 = x1 z1) noconstant")
        .unwrap();
    s.eval("assert e(converged) == 1 & e(df_m) == 3 & _b[0.b1] != 0 & _b[1b.b1] == 0")
        .unwrap();
    assert_eq!(
        s.eval("etregress y x1 x2 i.g3, treat(b1 = x1 z1 ib1.g3) twostep")
            .unwrap_err()
            .rc(),
        198
    );
    assert_eq!(
        s.eval("etregress y x1 x2 ib1.g3, treat(b1 = x1 z1 i.g3)")
            .unwrap_err()
            .rc(),
        198
    );
    assert_eq!(
        s.eval("etregress y x1 x2 i.g3#c.x1, treat(b1 = x1 z1 ib1.g3#c.x1) twostep")
            .unwrap_err()
            .rc(),
        198
    );
    assert_eq!(
        s.eval("etregress y x1 x2 i.g3, treat(b1 = x1 z1 ibn.g3) twostep")
            .unwrap_err()
            .rc(),
        198
    );
    // Explicit iterate(1) returns rc=0 with e(converged)=0, whereas default nonconvergence returns r(430)
    s.eval("etregress y x1 x2, treat(b1 = x1 z1) iterate(1)")
        .unwrap();
    s.eval("assert e(rc) == 0").unwrap();
}
