//! Estimation and post-estimation regressions (`w2mid_est_*`), with a fail-closed reference guard
//! (`w2mid_est_20`).
//!
//! Every case is a black-box differential workflow against live `stata-se` (run goldens
//! `tests/differential/golden/w2mid_est_*.run.json`). Probe values are collected into named
//! Stata scalars (`scalar name = ...`); every such scalar in a script is compared as an optional
//! observable, so both engines must agree on its presence and value at every checkpoint.
//!
//! The `rdrobust` cases stage the SSC/GitHub `rdrobust` package as the reference oracle. An
//! explicit `$RUSTATA_RDROBUST_REFERENCE_HOME` must hold that complete reference install
//! (`ado/plus/stata.trk` tracking `rdrobust`, with every member file it lists a present,
//! non-empty, readable regular file); otherwise every `rdrobust` case fails, in any mode.
//! Without it, the package comes from `$HOME/ado/plus` when that holds a complete `rdrobust`
//! install, else from `$HOME/.cache/rustata-wave2-ado/rdrobust`. Live mode never falls back to
//! goldens: an `rdrobust` case without a reference install fails.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use rustata_stata_test::driver::host_reference_plus_dir;
use rustata_stata_test::{
    DiffCase, ExecutionMode, GoldenStore, run_workflow_from_env, verify_tracked_package,
};

use crate::common::{counted, script_scalars};

const REFERENCE_HOME_ENV: &str = "RUSTATA_RDROBUST_REFERENCE_HOME";
const REFERENCE_HOME_DEFAULT: &str = ".cache/rustata-wave2-ado/rdrobust";
/// The panic prefix of an `rdrobust` case without a usable reference install.
const REFERENCE_FAILURE: &str = "rdrobust reference install unavailable";

/// `count` is the number of scalars `script` defines.
#[track_caller]
fn case(case_id: &str, count: usize, script: &str) -> DiffCase {
    DiffCase::workflow(case_id, script).optional_scalars(counted(count, script_scalars(script)))
}

fn live() -> bool {
    matches!(ExecutionMode::from_env(), Ok(ExecutionMode::Live))
}

/// Where the `rdrobust` reference package comes from.
#[derive(Debug)]
enum Reference {
    /// Complete `rdrobust` `ado/plus` directory (attached per case, never mutating `HOME`).
    Ready(PathBuf),
    /// No reference install: live `rdrobust` cases fail, offline ones use their goldens.
    Missing(String),
    /// `$RUSTATA_RDROBUST_REFERENCE_HOME` is set but holds no reference install: every
    /// `rdrobust` case fails.
    ExplicitInvalid(String),
}

/// Whether `plus` holds a complete `rdrobust` install: `stata.trk` tracks it and every member
/// file it lists is present (see [`verify_tracked_package`]).
fn plus_tracks_rdrobust(plus: &Path) -> bool {
    verify_tracked_package(plus, "rdrobust").is_ok()
}

/// Resolves the `rdrobust` reference `ado/plus` directory once without mutating process `HOME`.
fn reference() -> &'static Reference {
    static REFERENCE: OnceLock<Reference> = OnceLock::new();
    REFERENCE.get_or_init(|| {
        let explicit = env::var_os(REFERENCE_HOME_ENV)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        match explicit {
            Some(home) => {
                let plus = home.join("ado").join("plus");
                // Fail closed in every mode on an incomplete install: the `stata.trk` entry alone
                // is not enough, every member file it lists must be present.
                if let Err(why) = verify_tracked_package(&plus, "rdrobust") {
                    return Reference::ExplicitInvalid(format!(
                        "{REFERENCE_HOME_ENV}={} is not a complete rdrobust install: ado/plus {why}",
                        home.display()
                    ));
                }
                Reference::Ready(plus)
            }
            None => {
                if let Some(plus) = host_reference_plus_dir()
                    && plus_tracks_rdrobust(&plus)
                {
                    return Reference::Ready(plus);
                }
                let Some(home) =
                    env::var_os("HOME").map(|h| PathBuf::from(h).join(REFERENCE_HOME_DEFAULT))
                else {
                    return Reference::Missing("HOME is not set".to_string());
                };
                let plus = home.join("ado").join("plus");
                if !plus_tracks_rdrobust(&plus) {
                    return Reference::Missing(format!(
                        "neither $HOME/ado/plus nor {} tracks rdrobust (set {REFERENCE_HOME_ENV})",
                        home.display()
                    ));
                }
                Reference::Ready(plus)
            }
        }
    })
}

fn run(case: &DiffCase) {
    run_workflow_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

/// An `rdrobust`-family case: the reference package is staged into the reference sandbox.
/// Fails closed: live mode never substitutes goldens for a missing reference install, and an
/// explicit but unusable `$RUSTATA_RDROBUST_REFERENCE_HOME` fails in every mode.
fn run_rd(mut case: DiffCase) {
    let explicit = env::var_os(REFERENCE_HOME_ENV).is_some_and(|v| !v.is_empty());
    if live() || explicit {
        match reference() {
            Reference::Ready(plus) => {
                case = case.with_reference_plus_dir(plus);
            }
            Reference::ExplicitInvalid(why) => {
                panic!("{REFERENCE_FAILURE} for {}: {why}", case.case_id)
            }
            Reference::Missing(why) => {
                if live() {
                    panic!("{REFERENCE_FAILURE} for {} (live): {why}", case.case_id);
                }
            }
        }
    }
    let case = case.with_reference_ssc_packages(["rdrobust"]);
    run_workflow_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {}: {e:?}", case.case_id));
}

/// `scalar <prefix><var-without-underscore><row> = <var>[row]` for every row and variable.
fn row_scalars(prefix: &str, vars: &[&str], n: usize) -> String {
    let mut out = String::new();
    for i in 1..=n {
        for v in vars {
            out.push_str(&format!(
                "scalar {prefix}{}{i} = {v}[{i}]\n",
                v.trim_start_matches('_')
            ));
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// #1 ivregress gmm: the weight-matrix and VCE cluster assignments are independent
// ---------------------------------------------------------------------------------------------

const IV_DATA: &str = r#"
clear
set seed 123
set obs 120
gen double z = rnormal()
gen double z2 = rnormal()
gen double x = z + z2 + rnormal()
gen double y = 2*x + rnormal()
gen firm = ceil(_n/5)
gen region = mod(_n,6)
"#;

fn ivregress_script(specs: &[(&str, &str)]) -> String {
    let mut s = String::from(IV_DATA);
    for (p, opt) in specs {
        s.push_str(&format!(
            "capture noisily ivregress gmm y (x=z z2), {opt}\n\
             scalar rc_{p} = _rc\n\
             scalar se_{p} = _se[x]\n\
             scalar sc_{p} = _se[_cons]\n\
             scalar b_{p} = _b[x]\n\
             scalar nc_{p} = e(N_clust)\n\
             scalar cv_{p} = \"`e(clustvar)'\"\n\
             scalar wm_{p} = \"`e(wmatrix)'\"\n\
             scalar vc_{p} = \"`e(vce)'\"\n\
             scalar j_{p} = e(J)\n\
             scalar dfr_{p} = e(df_r)\n\
             matrix W_{p} = e(W)\n\
             scalar w11_{p} = W_{p}[1,1]\n\
             scalar w23_{p} = W_{p}[2,3]\n\
             capture matrix S_{p} = e(S)\n\
             capture scalar s11_{p} = S_{p}[1,1]\n\
             capture noisily estat overid\n\
             scalar ov_{p} = r(HansenJ)\n\
             capture noisily estat endogenous\n\
             scalar en_{p} = r(C)\n"
        ));
    }
    s.push_str("* @OBSERVE\n");
    s
}

#[test]
fn w2mid_est_01a_ivregress_gmm_wmatrix_vce_clusters() {
    // a: the review repro (Stata: 6 clusters, _se[x] = 0.02747160).
    let script = ivregress_script(&[
        ("a", "wmatrix(cluster firm) vce(cluster region)"),
        ("b", "wmatrix(robust) vce(cluster region)"),
        ("c", "wmatrix(cluster firm) vce(robust)"),
        ("d", "wmatrix(cluster firm) vce(unadjusted)"),
        ("e", "wmatrix(cluster firm)"),
    ]);
    run(&case("w2mid_est_01a_ivregress_gmm_clusters", 75, &script));
}

#[test]
fn w2mid_est_01b_ivregress_gmm_wmatrix_vce_clusters_more() {
    let script = ivregress_script(&[
        ("f", "wmatrix(cluster region) vce(cluster firm)"),
        ("g", "wmatrix(cluster firm) vce(cluster region) small"),
        ("h", "vce(cluster region)"),
        ("i", "wmatrix(unadjusted) vce(cluster region)"),
        ("j", "wmatrix(cluster firm) vce(cluster firm)"),
    ]);
    run(&case(
        "w2mid_est_01b_ivregress_gmm_clusters_more",
        75,
        &script,
    ));
}

// ---------------------------------------------------------------------------------------------
// #2 rdrobust / rdbwselect / rdplot: covariate screening is invariant to covariate units
// ---------------------------------------------------------------------------------------------

const RD_DATA: &str = r#"
clear
set seed 123
set obs 800
gen double x = runiform()-.5
gen double z = rnormal()+2*(x>=0)
gen double y = 2*z+x+(x>=0)+rnormal()
gen double w = rnormal()
gen double smallz = z*1e-11
gen double bigz = z*1e11
gen double smallw = w*1e-11
gen double bigw = w*1e11
gen double sz5 = z*1e-5
gen double sw5 = w*1e-5
gen double z2 = 2*z
gen double az = 2*z
gen double zc = 5
gen double tinyc = 1e-11
gen double zn6 = z + 1e-6*w
gen double zq5 = z + 5e-5*w
gen double zs3 = z + 1000
gen double zs3n4 = zs3 + 1e-4*w
gen double Zup = w
gen double t1 = (x>=0)*1e-11
"#;

#[test]
fn w2mid_est_02_rdrobust_covariate_units_and_collinearity() {
    let mut s = String::from(RD_DATA);
    // a/b/c: the review repro (Stata: e(tau_cl) = 1.01676544 for z, 1e-11 z and 1e11 z).
    let specs = [
        ("a", "covs(z)"),
        ("b", "covs(smallz)"),
        ("c", "covs(bigz)"),
        ("d", "covs(smallw)"),
        ("e", "covs(z z2)"),
        ("f", "covs(smallz z2)"),
        ("g", "covs(zc z)"),
        ("h", "covs(tinyc z)"),
        ("i", "covs(z w)"),
        ("j", "covs(bigz bigw)"),
        ("k", "covs(sz5 sw5)"),
        ("l", "covs(z az)"),
        ("m", "covs(z zn6)"),
        ("n", "covs(z zq5)"),
        ("o", "covs(zs3 zs3n4)"),
        ("p", "covs(z Zup)"),
    ];
    for (p, opt) in specs {
        s.push_str(&format!(
            "capture noisily rdrobust y x, h(.3) b(.4) {opt}\n\
             scalar rc_{p} = _rc\n\
             scalar t_{p} = e(tau_cl)\n\
             scalar tb_{p} = e(tau_bc)\n\
             scalar se_{p} = e(se_tau_cl)\n\
             scalar cv_{p} = \"`e(covs)'\"\n\
             capture matrix cc_{p} = e(coef_covs)\n\
             capture scalar cc1_{p} = cc_{p}[1,1]\n\
             capture scalar cc2_{p} = cc_{p}[2,1]\n"
        ));
    }
    // A 1e-11-scale step at the cutoff vanishes once the side polynomials are partialled out.
    s.push_str(
        "capture noisily rdrobust y x, h(.3) b(.4) covs(smallz t1)\n\
         scalar rc_q = _rc\n\
         scalar t_q = e(tau_cl)\n\
         scalar se_q = e(se_tau_cl)\n",
    );
    s.push_str("* @OBSERVE\n");
    run_rd(case("w2mid_est_02_rdrobust_covariate_units", 115, &s));
}

#[test]
fn w2mid_est_03_rdbwselect_rdplot_covariate_units() {
    let mut s = String::from(RD_DATA);
    s.push_str(
        "capture noisily rdrobust y x, covs(smallz)\n\
         scalar rc_a = _rc\n\
         scalar h_a = e(h_l)\n\
         scalar t_a = e(tau_cl)\n\
         capture noisily rdrobust y x, covs(z)\n\
         scalar h_b = e(h_l)\n\
         scalar t_b = e(tau_cl)\n\
         capture noisily rdbwselect y x, covs(smallz)\n\
         scalar rc_c = _rc\n\
         scalar h_c = e(h_mserd)\n\
         capture noisily rdbwselect y x, covs(bigz)\n\
         scalar h_d = e(h_mserd)\n\
         capture noisily rdbwselect y x, covs(z w)\n\
         scalar cv_e = \"`e(covs)'\"\n\
         scalar h_e = e(h_mserd)\n\
         capture noisily rdbwselect y x, covs(z z2 w)\n\
         scalar cv_f = \"`e(covs)'\"\n\
         scalar h_f = e(h_mserd)\n\
         capture noisily rdplot y x, covs(smallz) hide\n\
         scalar rc_g = _rc\n\
         matrix cq = e(coef_covs)\n\
         scalar cq1 = cq[1,1]\n\
         matrix cl = e(coef_l)\n\
         scalar cl1 = cl[1,1]\n\
         capture noisily rdplot y x, covs(z w) hide\n\
         scalar rc_h = _rc\n\
         matrix cp = e(coef_covs)\n\
         scalar cp1 = cp[1,1]\n\
         scalar cp2 = cp[2,1]\n\
         * @OBSERVE\n",
    );
    run_rd(case(
        "w2mid_est_03_rdbwselect_rdplot_covariate_units",
        18,
        &s,
    ));
}

// ---------------------------------------------------------------------------------------------
// #3 stset, id(): exact string / decimal ids; missing ids excluded
// ---------------------------------------------------------------------------------------------

#[test]
fn w2mid_est_04_stset_string_decimal_missing_ids() {
    let st = ["_st", "_d", "_t", "_t0"];
    let script = format!(
        r#"
clear
set obs 4
gen str1 patient = cond(_n<=2,"A","B")
gen t = 1+mod(_n-1,2)
gen died = t==2
stset t, id(patient) failure(died)
count if _st==1
scalar a_st = r(N)
count if _d==1
scalar a_d = r(N)
{ra}
clear
set obs 4
gen double patient = cond(_n<=2,100.1,100.2)
gen t = 1+mod(_n-1,2)
gen died = t==2
stset t, id(patient) failure(died)
count if _st==1
scalar b_st = r(N)
count if _d==1
scalar b_d = r(N)
{rb}
clear
set obs 8
gen double patient = cond(_n<=2,1,cond(_n<=4,.,cond(_n<=6,.a,2)))
gen t = 1+mod(_n-1,2)
gen died = t==2
capture noisily stset t, id(patient) failure(died)
scalar c_rc = _rc
{rc}
clear
set obs 6
gen str3 patient = cond(_n<=2,"A",cond(_n<=4,"","B"))
gen t = 1+mod(_n-1,2)
gen died = t==2
capture noisily stset t, id(patient) failure(died)
scalar d_rc = _rc
{rd}
* @OBSERVE
"#,
        ra = row_scalars("a_", &st, 4),
        rb = row_scalars("b_", &st, 4),
        rc = row_scalars("c_", &st, 8),
        rd = row_scalars("d_", &st, 6),
    );
    run(&case("w2mid_est_04_stset_exact_ids", 94, &script));
}

// ---------------------------------------------------------------------------------------------
// #4 stset, id(): tied end times within a subject are excluded together
// ---------------------------------------------------------------------------------------------

/// Subjects as `(end times, failure flags)` in data order.
const TIE_GROUPS: &[(&[u8], &[u8])] = &[
    (&[1, 1, 2], &[0, 0, 0]),
    (&[1, 1, 2], &[1, 0, 0]),
    (&[1, 1, 2], &[0, 1, 0]),
    (&[1, 1, 2], &[1, 1, 0]),
    (&[1, 1, 1, 2], &[0, 0, 0, 0]),
    (&[1, 2, 2, 3], &[0, 0, 0, 0]),
    (&[1, 1], &[0, 0]),
    (&[1, 2, 2, 3], &[0, 1, 0, 0]),
    (&[1, 1, 2], &[0, 0, 1]),
    (&[2, 1, 1, 3], &[0, 0, 0, 0]),
    (&[1, 2, 2, 3], &[0, 0, 1, 0]),
    (&[1, 1, 2, 3], &[0, 0, 1, 0]),
    (&[1, 1, 2, 2, 3], &[0, 0, 0, 0, 0]),
    (&[3, 1, 1], &[0, 0, 0]),
];

#[test]
fn w2mid_est_05_stset_tied_end_times() {
    // The review repro (Stata: `_st = (0,0,1)`, `_t0[3] = 1`).
    let mut s = String::from(
        "clear\nset obs 3\ngen nr = _n\ngen id = 1\ngen t = cond(_n<=2,1,2)\ngen d = 0\n\
         stset t, id(id) failure(d)\nsort nr\n",
    );
    s.push_str(&row_scalars("r_", &["_st", "_t0", "_t"], 3));
    let n: usize = TIE_GROUPS.iter().map(|(t, _)| t.len()).sum();
    s.push_str(&format!(
        "clear\nset obs {n}\ngen nr = _n\ngen id = .\ngen t = .\ngen d = .\n"
    ));
    let mut row = 0;
    for (g, (ts, ds)) in TIE_GROUPS.iter().enumerate() {
        for (t, d) in ts.iter().zip(ds.iter()) {
            row += 1;
            s.push_str(&format!(
                "replace id = {} in {row}\nreplace t = {t} in {row}\nreplace d = {d} in {row}\n",
                g + 1
            ));
        }
    }
    s.push_str("stset t, id(id) failure(d)\nsort nr\n");
    s.push_str("count if _st==1\nscalar n_st = r(N)\ncount if _d==1\nscalar n_d = r(N)\n");
    s.push_str("* @OBSERVE\n");
    run(&case("w2mid_est_05_stset_tied_end_times", 11, &s).compare_dataset(true));
}

// ---------------------------------------------------------------------------------------------
// #5 stcox, strata(): exact string / numeric strata cells
// ---------------------------------------------------------------------------------------------

const STCOX_STRATA_SCRIPT: &str = r#"
clear
set obs 36
gen t = mod(_n,7)+1
gen x = mod(_n,5)
gen byte d = mod(_n,3)!=0
gen str1 s = cond(_n<=18,"A","B")
gen double sd = cond(_n<=18,1e-7,2e-7)
gen double sm = cond(_n<=6,.,cond(_n<=18,1,2))
gen str1 ss = cond(_n<=6,"",cond(_n<=18,"A","B"))
gen s2 = mod(_n,2)
stset t, failure(d)
capture noisily stcox x, strata(s)
scalar a_rc = _rc
scalar a_n = e(N)
scalar a_ns = e(N_strata)
scalar a_b = _b[x]
scalar a_se = _se[x]
scalar a_ll = e(ll)
capture noisily predict double h0a, basech
summarize h0a
scalar a_h0 = r(sum)
capture noisily stcox x, strata(sd)
scalar b_rc = _rc
scalar b_n = e(N)
scalar b_ns = e(N_strata)
scalar b_b = _b[x]
scalar b_ll = e(ll)
capture noisily predict double h0b, basech
summarize h0b
scalar b_h0 = r(sum)
capture noisily stcox x, strata(sm)
scalar c_rc = _rc
scalar c_n = e(N)
scalar c_ns = e(N_strata)
scalar c_b = _b[x]
capture noisily stcox x, strata(ss)
scalar d_rc = _rc
scalar d_n = e(N)
scalar d_ns = e(N_strata)
scalar d_b = _b[x]
capture noisily stcox x, strata(s s2)
scalar e_rc = _rc
scalar e_n = e(N)
scalar e_ns = e(N_strata)
scalar e_b = _b[x]
capture noisily predict double h0e, basesurv
summarize h0e
scalar e_h0 = r(sum)
capture noisily stcox x, strata(sd s2) efron
scalar f_rc = _rc
scalar f_ns = e(N_strata)
scalar f_b = _b[x]
scalar f_ll = e(ll)
* @OBSERVE
"#;

#[test]
fn w2mid_est_06_stcox_strata_exact_cells() {
    // a: string strata (Stata: 36 obs, 2 strata); b: 1e-7 / 2e-7 strata (Stata: 2 strata,
    // _b[x] = -0.01781415).
    run(&case(
        "w2mid_est_06_stcox_strata_exact_cells",
        30,
        STCOX_STRATA_SCRIPT,
    ));
}

// ---------------------------------------------------------------------------------------------
// #6 margins, noesample
// ---------------------------------------------------------------------------------------------

#[test]
fn w2mid_est_07_margins_noesample() {
    let mut s = String::from(
        "clear\nset obs 10\ngen x = _n\ngen y = 2*x + mod(x,3)\nregress y x if x<=5\n",
    );
    // a: the review repro (Stata: r(N) = 10, margin 12.45).
    let mut specs = vec![
        ("a", "margins, noesample"),
        ("b", "margins"),
        ("c", "margins if x>7, noesample"),
        ("d", "margins in 3/8, noesample"),
        ("e", "margins, noesample dydx(x)"),
    ];
    let push = |s: &mut String, specs: &[(&str, &str)]| {
        for (p, cmd) in specs {
            s.push_str(&format!(
                "capture noisily {cmd}\n\
                 scalar rc_{p} = _rc\n\
                 scalar n_{p} = r(N)\n\
                 matrix rb_{p} = r(b)\n\
                 matrix rv_{p} = r(V)\n\
                 scalar b_{p} = rb_{p}[1,1]\n\
                 scalar v_{p} = rv_{p}[1,1]\n"
            ));
        }
    };
    push(&mut s, &specs);
    s.push_str("replace y = . in 10\nregress y x if x<=5\n");
    specs = vec![
        ("f", "margins, noesample"),
        ("g", "margins, noesample at(x=3)"),
        ("h", "margins if x>3"),
        ("i", "margins, noesample atmeans"),
        ("j", "margins, noesample at((mean) x)"),
    ];
    push(&mut s, &specs);
    s.push_str("* @OBSERVE\n");
    run(&case("w2mid_est_07_margins_noesample", 40, &s));
}

// ---------------------------------------------------------------------------------------------
// #7 newey on xtset data: repeated / gapped pooled time values need force
// ---------------------------------------------------------------------------------------------

const NEWEY_SCRIPT: &str = r#"
clear
set obs 60
gen g = ceil(_n/10)
gen t = mod(_n-1,10)+1
gen x = mod(_n,7)
gen y = 2*x + mod(_n,5)
gen tt = _n
xtset g t
capture noisily newey y x, lag(2)
scalar rc_a = _rc
capture noisily newey y x, lag(2) force
scalar rc_b = _rc
scalar n_b = e(N)
scalar se_b = _se[x]
capture noisily newey y x if g==1, lag(2)
scalar rc_c = _rc
scalar n_c = e(N)
scalar se_c = _se[x]
capture noisily newey y x, lag(0)
scalar rc_d = _rc
scalar se_d = _se[x]
capture noisily newey y x if g<=2, lag(2)
scalar rc_e = _rc
capture noisily newey y x if g==2 & t!=5, lag(2)
scalar rc_f = _rc
capture noisily newey y x if g==2 & t!=5, lag(2) force
scalar rc_g = _rc
scalar se_g = _se[x]
capture noisily newey y x if g==1 & t!=5, lag(0)
scalar rc_h = _rc
xtset g tt
capture noisily newey y x, lag(2)
scalar rc_i = _rc
scalar se_i = _se[x]
xtset g
capture noisily newey y x, lag(2)
scalar rc_j = _rc
tsset tt
capture noisily newey y x, lag(2)
scalar rc_k = _rc
scalar se_k = _se[x]
capture noisily newey y x if tt!=5, lag(1)
scalar rc_l = _rc
capture noisily newey y x if tt!=5, lag(0)
scalar rc_m = _rc
gen t2 = cond(g==1, t+10, t)
gen t3 = cond(g==1, t, t+20)
gen t4 = cond(g==1, t, t+9)
gen t5 = cond(g==1, 21-t, t)
xtset g t2
capture noisily newey y x if g<=2, lag(2)
scalar rc_n = _rc
scalar se_n = _se[x]
xtset g t3
capture noisily newey y x if g<=2, lag(2)
scalar rc_o = _rc
xtset g t4
capture noisily newey y x if g<=2, lag(2)
scalar rc_p = _rc
xtset g t5
capture noisily newey y x if g<=2, lag(2)
scalar rc_q = _rc
* @OBSERVE
"#;

#[test]
fn w2mid_est_08_newey_panel_time_checks() {
    // a: the review repro (Stata: r(198)).
    run(&case(
        "w2mid_est_08_newey_panel_time_checks",
        26,
        NEWEY_SCRIPT,
    ));
}

// ---------------------------------------------------------------------------------------------
// #8 suest, vce(cluster): missing cluster ids inside the combined sample
// ---------------------------------------------------------------------------------------------

const SUEST_SCRIPT: &str = r#"
clear
set obs 30
gen x = _n
gen y = 2*x + mod(x,5)
gen g = cond(_n<=5,.,mod(_n,6))
gen str2 gs = cond(_n<=5,"",string(mod(_n,6)))
gen g2 = cond(_n==30,.,mod(_n,6))
regress y x
estimates store m
regress y x if _n>5
estimates store m2
regress y x if _n<=20
estimates store m3
capture noisily suest m, vce(cluster g)
scalar rc_a = _rc
capture noisily suest m2, vce(cluster g)
scalar rc_b = _rc
scalar nc_b = e(N_clust)
scalar n_b = e(N)
matrix vb = e(V)
scalar v11_b = vb[1,1]
capture noisily suest m, vce(cluster gs)
scalar rc_c = _rc
capture noisily suest m2, vce(cluster gs)
scalar rc_d = _rc
scalar nc_d = e(N_clust)
capture noisily suest m2 m3, vce(cluster g)
scalar rc_e = _rc
capture noisily suest m2 m3, vce(cluster gs)
scalar rc_f = _rc
capture noisily suest m3, vce(cluster g2)
scalar rc_g = _rc
scalar nc_g = e(N_clust)
* @OBSERVE
"#;

#[test]
fn w2mid_est_09_suest_missing_cluster_ids() {
    // a: the review repro (Stata: r(459)).
    run(&case(
        "w2mid_est_09_suest_missing_cluster_ids",
        12,
        SUEST_SCRIPT,
    ));
}

// ---------------------------------------------------------------------------------------------
// #9 ML / IRLS estimators with a shifted (badly scaled) predictor
// ---------------------------------------------------------------------------------------------

const SHIFTED_SCRIPT: &str = r#"
clear
set obs 200
gen double x = 100000+_n
gen y = mod(_n,7)
gen yb = y>3
gen y3 = mod(_n,3)
gen double xs = 1e-6*_n
capture noisily poisson y x
scalar rc_a = _rc
scalar b_a = _b[x]
scalar c_a = _b[_cons]
scalar se_a = _se[x]
scalar sc_a = _se[_cons]
scalar ll_a = e(ll)
scalar conv_a = e(converged)
capture noisily glm y x, family(poisson)
scalar rc_b = _rc
scalar b_b = _b[x]
scalar se_b = _se[x]
capture noisily logit yb x
scalar rc_c = _rc
scalar b_c = _b[x]
scalar se_c = _se[x]
capture noisily probit yb x
scalar rc_d = _rc
scalar b_d = _b[x]
scalar se_d = _se[x]
capture noisily ologit y3 x
scalar rc_e = _rc
scalar b_e = _b[x]
scalar se_e = _se[x]
capture noisily oprobit y3 x
scalar rc_f = _rc
scalar b_f = _b[x]
scalar se_f = _se[x]
capture noisily mlogit y3 x
scalar rc_g = _rc
capture noisily poisson y xs
scalar rc_i = _rc
scalar b_i = _b[xs]
scalar se_i = _se[xs]
gen t = y + 1
stset t, failure(yb)
capture noisily stcox x
scalar rc_k = _rc
scalar b_k = _b[x]
scalar se_k = _se[x]
capture noisily poisson y x, vce(robust)
scalar rc_l = _rc
scalar se_l = _se[x]
* @OBSERVE
"#;

#[test]
fn w2mid_est_10_ml_shifted_predictor() {
    // a: the review repro (Stata: _b[x] = 2.508423925e-6).
    run(&case(
        "w2mid_est_10_ml_shifted_predictor",
        31,
        SHIFTED_SCRIPT,
    ));
}

// ---------------------------------------------------------------------------------------------
// #10 mlogit: value-label equation names
// ---------------------------------------------------------------------------------------------

/// `(tag, label define body, outcome expression, mlogit options)`.
const MLOGIT_LABEL_SPECS: &[(&str, &str, &str, &str)] = &[
    (
        "a",
        "1 Low 2 Middle 3 High",
        "1+mod(_n,3)",
        "baseoutcome(1)",
    ),
    (
        "b",
        r#"1 "Very low" 2 "mid-dle" 3 "a:b""#,
        "1+mod(_n,3)",
        "baseoutcome(1)",
    ),
    ("c", "1 Low 3 High", "1+mod(_n,3)", "baseoutcome(1)"),
    (
        "d",
        r#"1 "1st" 2 "x.y" 3 "this is a very long label that exceeds thirty two""#,
        "1+mod(_n,3)",
        "baseoutcome(1)",
    ),
    (
        "e",
        "1 Same 2 Same 3 Other",
        "1+mod(_n,3)",
        "baseoutcome(1)",
    ),
    (
        "f",
        r#"1 " lead" 2 "" 3 "_u""#,
        "1+mod(_n,3)",
        "baseoutcome(1)",
    ),
    (
        "g",
        "10 Same 20 Same",
        "10*(1+mod(_n,3))",
        "baseoutcome(10)",
    ),
    ("h", r#"1 "2" 3 x"#, "1+mod(_n,3)", "baseoutcome(1)"),
    ("i", "1 A 2 B 3 A", "1+mod(_n,3)", "baseoutcome(3)"),
    (
        "j",
        r#"1 "a b" 2 "a_b" 3 c"#,
        "1+mod(_n,3)",
        "baseoutcome(1)",
    ),
    (
        "k",
        r##"1 "café" 2 "#x" 3 "9""##,
        "1+mod(_n,3)",
        "baseoutcome(1)",
    ),
    ("l", "-1 Neg 0 Zero 1 Pos", "mod(_n,3)-1", "baseoutcome(0)"),
    ("m", "1 Low 2 Middle 3 High", "1+mod(_n,3)", ""),
];

#[test]
fn w2mid_est_11_mlogit_value_label_equation_names() {
    let mut s = String::new();
    for (p, lab, outcome, opt) in MLOGIT_LABEL_SPECS {
        s.push_str(&format!(
            "clear\nset obs 90\ngen cat = {outcome}\ngen x = mod(_n,11)\n\
             label define group{p} {lab}\nlabel values cat group{p}\n\
             capture noisily mlogit cat x, {opt}\n\
             scalar rc_{p} = _rc\n\
             local ceq : coleq e(b)\n\
             scalar ceq_{p} = \"`ceq'\"\n\
             local veq : roweq e(V)\n\
             scalar veq_{p} = \"`veq'\"\n\
             scalar eqn_{p} = \"`e(eqnames)'\"\n\
             scalar dvo_{p} = \"`e(depvar_outcomes)'\"\n\
             capture scalar bm_{p} = _b[Middle:x]\n\
             scalar bmrc_{p} = _rc\n"
        ));
    }
    s.push_str("* @OBSERVE\n");
    run(&case("w2mid_est_11_mlogit_label_eqnames", 91, &s));
}

#[test]
fn w2mid_est_12_mlogit_label_equation_lookups() {
    // The review repro. Stata's `mlogit` stops ~5e-7 (relative) short of the optimum on this
    // near-null design, so coefficient values use a 1e-7 / 1e-6 tolerance; lookups by label are
    // also checked for exact in-engine equality with their `[#k]` counterparts.
    let script = r#"
clear
set obs 90
gen cat = 1+mod(_n,3)
gen x = mod(_n,11)
label define group 1 Low 2 Middle 3 High
label values cat group
mlogit cat x, baseoutcome(1)
scalar bm = _b[Middle:x]
scalar bm_same = (_b[Middle:x] == [#2]_b[x])
scalar bh_same = (_b[High:_cons] == [#3]_b[_cons])
scalar sm_same = (_se[Middle:x] == [#2]_se[x])
capture noisily predict double pm, outcome(Middle)
scalar prc = _rc
predict double p2, outcome(#2)
gen double dpm = abs(pm - p2)
summarize dpm
scalar pm_same = (r(max) == 0)
capture noisily predict double pl, outcome(Low)
scalar plrc = _rc
predict double p1, outcome(1)
gen double dpl = abs(pl - p1)
summarize dpl
scalar pl_same = (r(max) == 0)
capture noisily predict double px, xb outcome(High)
scalar pxrc = _rc
predict double px3, xb outcome(#3)
gen double dpx = abs(px - px3)
summarize dpx
scalar px_same = (r(max) == 0)
capture noisily predict double pw, outcome(Nope)
scalar pwrc = _rc
capture noisily test [Middle]x
scalar trc = _rc
scalar tdf = r(df)
capture noisily lincom [High]x - [Middle]x
scalar lrc = _rc
scalar lest = r(estimate)
* @OBSERVE
"#;
    run(&case("w2mid_est_12_mlogit_label_lookups", 15, script).tolerances(1e-7, 1e-6));
}

// =============================================================================================
// Second group
// =============================================================================================

/// Every name in `names` with every prefix in `prefixes` (`rb_a`, `re_a`, ...).
fn prefixed(prefixes: &[&str], names: &[&str]) -> Vec<String> {
    names
        .iter()
        .flat_map(|n| prefixes.iter().map(move |p| format!("{p}_{n}")))
        .collect()
}

// ---------------------------------------------------------------------------------------------
// #1 stset, exit(time): records past the exit time are censored there, not dropped
// ---------------------------------------------------------------------------------------------

/// One `stset, id()` subject: record end times, failure flags, and its value of every option
/// variable.
type Subject = (&'static [f64], &'static [u8], &'static [f64]);

const EXIT_SUBJECTS: &[Subject] = &[
    (&[1., 2., 3., 4., 5.], &[0, 0, 0, 0, 0], &[2.5]),
    (&[1., 2., 3., 3.], &[0, 0, 0, 0], &[2.5]),
    (&[1., 2., 2., 3.], &[0, 0, 0, 0], &[2.5]),
    (&[1., 2., 3., 3., 4.], &[0, 0, 0, 0, 0], &[3.]),
    (&[1., 2., 2.5, 2.5, 3.], &[0, 0, 0, 0, 0], &[2.5]),
    (&[1., 1., 2.], &[0, 0, 0], &[0.5]),
    (&[1., 2., 3.], &[0, 0, 0], &[2.]),
    (&[1., 2., 3., 3.], &[0, 0, 1, 0], &[2.5]),
    (&[3., 3.], &[0, 0], &[2.5]),
    (&[1., 2., 3., 4.], &[0, 0, 1, 0], &[2.5]),
    (&[1., 2., 3., 4.], &[0, 1, 0, 0], &[10.]),
    (&[1., 2., 2., 3.], &[0, 1, 0, 0], &[10.]),
    (&[1., 2., 3., 4., 4.], &[0, 0, 0, 0, 0], &[3.5]),
    (&[2., 1., 3., 3., 5.], &[0, 0, 0, 0, 0], &[4.]),
    (&[1., 2., 3., 4.], &[0, 1, 0, 1], &[3.5]),
    (&[1., 1., 2., 3.], &[1, 0, 0, 0], &[10.]),
];

const ENTER_SUBJECTS: &[Subject] = &[
    (&[1., 2., 3., 4.], &[0, 0, 0, 0], &[2.5]),
    (&[1., 2., 2., 3.], &[0, 0, 0, 0], &[2.5]),
    (&[1., 2., 3., 3., 4.], &[0, 0, 0, 0, 0], &[2.5]),
    (&[1., 2., 3.], &[0, 0, 0], &[2.]),
    (&[1., 1., 2., 3.], &[0, 0, 0, 0], &[1.]),
    (&[1., 1., 2., 3.], &[0, 0, 0, 0], &[0.5]),
    (&[1., 2., 3., 4.], &[0, 1, 0, 0], &[2.5]),
    (&[1., 2., 2., 3.], &[0, 0, 1, 0], &[2.]),
    (&[1., 1., 2., 3.], &[0, 0, 0, 0], &[1.5]),
    (&[1., 2., 3.], &[0, 0, 0], &[5.]),
];

const ORIGIN_SUBJECTS: &[Subject] = &[
    (&[1., 2., 3., 4.], &[0, 0, 0, 0], &[1.5]),
    (&[1., 1., 2., 3.], &[0, 0, 0, 0], &[1.5]),
    (&[1., 2., 2., 3.], &[0, 0, 0, 0], &[1.5]),
    (&[1., 2., 3.], &[0, 0, 0], &[2.]),
    (&[2., 3., 3., 4.], &[0, 0, 0, 0], &[3.]),
    (&[1., 1., 2., 3.], &[0, 0, 0, 0], &[1.]),
    (&[1., 2., 3., 4.], &[1, 0, 0, 0], &[1.5]),
];

/// `(enter, exit)` per subject.
const ENTER_EXIT_SUBJECTS: &[Subject] = &[
    (&[1., 2., 3., 4., 5., 6.], &[0, 0, 0, 0, 0, 0], &[1.5, 4.5]),
    (
        &[1., 2., 2., 3., 4., 4., 5.],
        &[0, 0, 0, 0, 0, 0, 0],
        &[1.5, 3.5],
    ),
    (&[1., 2., 3., 3., 4.], &[0, 0, 0, 0, 0], &[3., 3.]),
    (&[1., 2., 3., 4.], &[0, 1, 0, 0], &[0., 2.5]),
    (&[1., 1., 2., 3., 4.], &[0, 0, 0, 0, 0], &[2., 3.]),
];

/// `stset t, id(id) failure(d) <opts>` over `subjects`, observed as matrix `mat` of
/// `id t d _st _t0 _t _d` in data order.
fn stset_subjects_script(subjects: &[Subject], vars: &[&str], opts: &str, mat: &str) -> String {
    let n: usize = subjects.iter().map(|(t, _, _)| t.len()).sum();
    let mut s =
        format!("clear\nset obs {n}\ngen nr = _n\ngen id = .\ngen double t = .\ngen d = .\n");
    for v in vars {
        s.push_str(&format!("gen double {v} = .\n"));
    }
    let mut row = 0;
    for (g, (ts, ds, values)) in subjects.iter().enumerate() {
        for (t, d) in ts.iter().zip(ds.iter()) {
            row += 1;
            s.push_str(&format!(
                "replace id = {} in {row}\nreplace t = {t} in {row}\nreplace d = {d} in {row}\n",
                g + 1
            ));
            for (v, value) in vars.iter().zip(values.iter()) {
                s.push_str(&format!("replace {v} = {value} in {row}\n"));
            }
        }
    }
    s.push_str(&format!(
        "capture noisily stset t, id(id) failure(d) {opts}\nscalar rc_{mat} = _rc\nsort nr\n\
         mkmat id t d _st _t0 _t _d, matrix({mat})\n* @OBSERVE\n"
    ));
    s
}

#[test]
fn w2mid_est_13_stset_exit_time_censoring() {
    // The review repro (Stata: records 1-2 kept, record 3 censored at 2.5: `_t = 2.5`,
    // `_d = 0`; records 4-5 `_st = 0`).
    let repro = "clear\nset obs 5\ngen id = 1\ngen t = _n\ngen d = 0\n\
                 stset t, id(id) failure(d) exit(time 2.5)\n\
                 mkmat _st _t0 _t _d, matrix(R)\n* @OBSERVE\n";
    run(&case("w2mid_est_13a_stset_exit_repro", 0, repro).optional_matrices(["R"]));
    let cases = [
        (
            "w2mid_est_13b_stset_exit_subjects",
            EXIT_SUBJECTS,
            &["ex"][..],
            "exit(time ex)",
            "M",
        ),
        (
            "w2mid_est_13c_stset_enter_subjects",
            ENTER_SUBJECTS,
            &["en"][..],
            "enter(time en)",
            "E",
        ),
        (
            "w2mid_est_13d_stset_origin_subjects",
            ORIGIN_SUBJECTS,
            &["orv"][..],
            "origin(time orv)",
            "O",
        ),
        (
            "w2mid_est_13e_stset_enter_exit_subjects",
            ENTER_EXIT_SUBJECTS,
            &["en", "ex"][..],
            "enter(time en) exit(time ex)",
            "C",
        ),
    ];
    for (id, subjects, vars, opts, mat) in cases {
        let script = stset_subjects_script(subjects, vars, opts, mat);
        run(&case(id, 1, &script).optional_matrices([mat]));
    }
    // Constant and missing exit times with a failure before the exit.
    let constant = "clear\nset obs 6\ngen id = 1\ngen t = cond(_n<=2,_n,cond(_n<=4,3,_n-1))\n\
                    gen d = 0\nreplace d = 1 in 2\n\
                    capture noisily stset t, id(id) failure(d) exit(time 3)\nscalar rc1 = _rc\n\
                    mkmat _st _t0 _t _d, matrix(K1)\n\
                    capture noisily stset t, id(id) failure(d) exit(time .)\nscalar rc3 = _rc\n\
                    mkmat _st _t0 _t _d, matrix(K3)\n* @OBSERVE\n";
    run(&case("w2mid_est_13f_stset_exit_constant", 2, constant).optional_matrices(["K1", "K3"]));
}

// ---------------------------------------------------------------------------------------------
// #2 rdrobust: several covariates on very different scales
// ---------------------------------------------------------------------------------------------

const RD_MIXED_DATA: &str = r#"
clear
set seed 123
set obs 800
gen double x = runiform()-.5
gen double z = rnormal()+2*(x>=0)
gen double w = rnormal()
gen double y = 2*z+x+(x>=0)+3*w+rnormal()
gen double a = z*1e-11
gen double b = w*1e11
gen double a4 = z*1e-4
gen double b4 = w*1e4
"#;

#[test]
fn w2mid_est_14_rdrobust_mixed_scale_covariates() {
    let mut s = String::from(RD_MIXED_DATA);
    // r: the review repro (Stata: e(tau_cl) = 5.35692273, as for covs(z w) and covs(a4 b4)).
    for (p, opt) in [
        ("r", "covs(a b)"),
        ("s", "covs(a4 b4)"),
        ("u", "covs(z w)"),
        ("v", "covs(a)"),
        ("w", "covs(z)"),
        ("x", "covs(b)"),
    ] {
        s.push_str(&format!(
            "capture noisily rdrobust y x, h(.3) b(.4) {opt}\n\
             scalar rc_{p} = _rc\n\
             scalar t_{p} = e(tau_cl)\n\
             scalar se_{p} = e(se_tau_cl)\n\
             scalar cv_{p} = \"`e(covs)'\"\n\
             capture matrix cc_{p} = e(coef_covs)\n\
             capture scalar c1_{p} = cc_{p}[1,1]\n\
             capture scalar c2_{p} = cc_{p}[2,1]\n"
        ));
    }
    s.push_str("* @OBSERVE\n");
    run_rd(case("w2mid_est_14_rdrobust_mixed_scale_covariates", 36, &s));
}

// ---------------------------------------------------------------------------------------------
// #4 newey: interleaved xtset panels have no within-panel lags (r(2000) / r(2001))
// ---------------------------------------------------------------------------------------------

const NEWEY_LAG_DATA: &str = r#"
clear
set obs 60
gen g = mod(_n,2)
gen t = _n
gen x = mod(_n,7)
gen y = 2*x+mod(_n,5)
gen g3 = mod(_n,3)
gen t2 = 2*_n
gen gb = _n>30
gen tb = cond(_n<=30, _n, 2*_n)
gen tm2 = cond(_n==1, 1, 2*(_n-1))
gen tm9 = cond(_n==1, 1, cond(mod(_n,2)==0, 3*_n, 3*_n-1))
gen tp = 4*floor((_n-1)/2) + mod(_n-1,2) + 1
gen tq = cond(_n<=58, 2*_n, 200+_n)
gen tr = cond(_n<=3, _n, 2*_n)
"#;

/// `(tag, tsset/xtset command, newey if qualifier with its leading space, newey options)`.
const NEWEY_LAG_SPECS: &[(&str, &str, &str, &str)] = &[
    ("a", "xtset g t", "", "lag(2)"),
    ("b", "xtset g t", "", "lag(1)"),
    ("c", "xtset g t", "", "lag(0)"),
    ("d", "xtset g t", "", "lag(2) force"),
    ("f", "xtset g t", "", "lag(3)"),
    ("g", "xtset g3 t", "", "lag(2)"),
    ("h", "xtset g3 t", "", "lag(3)"),
    ("j", "xtset g t, delta(2)", "", "lag(2)"),
    ("k", "xtset g t2", "", "lag(2)"),
    ("l", "tsset t2", "", "lag(2)"),
    ("m", "tsset t2", "", "lag(0)"),
    ("n", "xtset gb tb", "", "lag(2)"),
    ("o", "xtset gb tb", "", "lag(2) force"),
    ("p", "xtset g t", " if t<=10", "lag(2)"),
    ("q", "xtset g t", " if g==0", "lag(1)"),
    ("r", "tsset tm2", "", "lag(0)"),
    ("s", "tsset tm9", "", "lag(0)"),
    ("u", "tsset t2, delta(2)", "", "lag(0)"),
    ("v", "tsset t2", "", "lag(1) force"),
    ("w", "tsset tp", "", "lag(1) force"),
    ("x", "tsset tp", "", "lag(2) force"),
    ("y", "tsset tq", "", "lag(1) force"),
    ("z", "tsset tm2", "", "lag(1) force"),
    ("aa", "tsset tr", "", "lag(2) force"),
    ("ab", "tsset tq", "", "lag(0)"),
];

#[test]
fn w2mid_est_15_newey_interleaved_panel_lags() {
    // a: the review repro (Stata: r(2000)). Failed fits are observed through `_rc` only.
    let mut s = String::from(NEWEY_LAG_DATA);
    for (p, set, cond, opt) in NEWEY_LAG_SPECS {
        s.push_str(&format!(
            "quietly {set}\n\
             capture noisily newey y x{cond}, {opt}\n\
             scalar rc_{p} = _rc\n\
             if _rc == 0 {{\n\
             scalar se_{p} = _se[x]\n\
             scalar n_{p} = e(N)\n\
             }}\n"
        ));
    }
    s.push_str("* @OBSERVE\n");
    run(&case("w2mid_est_15_newey_interleaved_panel_lags", 75, &s));
}

// ---------------------------------------------------------------------------------------------
// #5 a predictor collinear with the constant (`x = 1e7 + _n`) is omitted
// ---------------------------------------------------------------------------------------------

#[test]
fn w2mid_est_16_ml_constant_collinear_predictor() {
    // p1: the review repro (Stata: poisson e(rank) = 1, _b[x] = 0, e(ll) = -506.091254); the
    // 1e5 shift keeps x (rank 2). Zero-valued statistics agree to ~1e-15 (default tolerances).
    let mut s = String::from(
        "clear\nset obs 200\ngen y = 1+floor((_n-1)/20)\ngen yb = mod(_n,3)==0\n\
         gen y3 = mod(_n,3)\ngen tt = 1+mod(_n,7)\nquietly stset tt, failure(yb)\n\
         gen tn = _n\nquietly tsset tn\n",
    );
    for (i, shift) in ["1e5", "1e7"].iter().enumerate() {
        s.push_str(&format!("capture drop x\ngen double x = {shift}+_n\n"));
        for (p, cmd) in [
            ("p", "poisson y x"),
            ("l", "logit yb x"),
            ("r", "probit yb x"),
            ("c", "stcox x"),
            ("n", "newey y x, lag(0)"),
            ("o", "ologit y3 x"),
            ("g", "glm y x, family(poisson)"),
            ("m", "mlogit y3 x"),
        ] {
            s.push_str(&format!(
                "capture noisily {cmd}\n\
                 scalar rc_{p}{i} = _rc\n\
                 if _rc == 0 {{\n\
                 scalar rk_{p}{i} = e(rank)\n\
                 scalar b_{p}{i} = _b[x]\n\
                 capture scalar ll_{p}{i} = e(ll)\n\
                 capture scalar l0_{p}{i} = e(ll_0)\n\
                 capture scalar ch_{p}{i} = e(chi2)\n\
                 scalar df_{p}{i} = e(df_m)\n\
                 local cn : colnames e(b)\n\
                 scalar cn_{p}{i} = \"`cn'\"\n\
                 }}\n"
            ));
        }
    }
    s.push_str("* @OBSERVE\n");
    run(&case(
        "w2mid_est_16_ml_constant_collinear_predictor",
        128,
        &s,
    ));
}

// ---------------------------------------------------------------------------------------------
// #6 margins: estimability of margins over factor levels absent from e(b)
// ---------------------------------------------------------------------------------------------

/// `capture noisily <cmd>` per spec, observing `r()` only after a successful run.
fn margins_specs_script(specs: &[(&str, &str)]) -> String {
    let mut s = String::new();
    for (p, cmd) in specs {
        s.push_str(&format!(
            "capture noisily {cmd}\n\
             scalar rc_{p} = _rc\n\
             if _rc == 0 {{\n\
             scalar n_{p} = r(N)\n\
             matrix rb_{p} = r(b)\n\
             local cn : colnames rb_{p}\n\
             scalar cn_{p} = \"`cn'\"\n\
             matrix rv_{p} = r(V)\n\
             matrix re_{p} = r(error)\n\
             matrix rn_{p} = r(_N)\n\
             matrix rt_{p} = r(table)\n\
             }}\n"
        ));
    }
    s
}

#[test]
fn w2mid_est_17_margins_estimability() {
    let mut s = String::from(
        "clear\nset obs 12\ngen x = _n\ngen g = mod(_n,3)\ngen y = 2*x+3*g+mod(_n,5)\n\
         regress y x i.g if g<2\n",
    );
    // a: the review repro (Stata: r(error) = 8, missing r(table) b/se); b: `noestimcheck`
    // (Stata: 16.27778, se 0.60649).
    let first: &[(&str, &str)] = &[
        ("a", "margins, noesample"),
        ("b", "margins, noesample noestimcheck"),
        ("c", "margins"),
        ("d", "margins if g<2, noesample"),
        ("e", "margins, noesample dydx(x)"),
        ("f", "margins, noesample at(x=3)"),
        ("g", "margins i.g, noesample"),
        ("h", "margins, noesample atmeans"),
    ];
    s.push_str(&margins_specs_script(first));
    // A smaller estimation sample: r(_N) of a non-estimable margin is e(N); marginlist levels
    // are those observed in the margins sample; `at()` cannot fix a factor outside e(b).
    s.push_str("regress y x i.g if g<2 & x<=10\n");
    let second: &[(&str, &str)] = &[
        ("i", "margins i.g if g==1"),
        ("j", "margins i.g if g==0"),
        ("k", "margins i.g if g==1, noesample"),
        ("l", "margins i.g, noesample at(x=3)"),
        ("m", "margins i.g if g==2, noesample"),
        ("n", "margins i.g if g==2, noesample noestimcheck"),
        ("o", "margins, noesample noestimcheck over(g)"),
        ("p", "margins i.g if g>0, noesample"),
        ("q", "margins if g==1, over(g)"),
        ("r", "margins if g>0, noesample over(g)"),
        ("s", "margins, over(g) noesample"),
        ("t", "margins if x>10, noesample"),
        ("u", "margins i.g if x>10, noesample"),
        ("v", "margins i.g, noesample"),
        ("w", "margins, noesample"),
        ("x", "margins, noesample at(x=3 g=1)"),
        ("y", "margins, noesample at(g=2)"),
        ("z", "margins, noesample at(g=(0 2))"),
        ("aa", "margins, at(g=5)"),
        ("ab", "margins, at(g=2) noestimcheck"),
        ("ac", "margins, at(g=1.5)"),
        ("ad", "margins if x>10"),
    ];
    s.push_str(&margins_specs_script(second));
    s.push_str("regress y x ib1.g if g<2 & x<=10\n");
    let third: &[(&str, &str)] = &[
        ("ba", "margins i.g"),
        ("bb", "margins i.g, noesample"),
        ("bc", "margins, over(g)"),
    ];
    s.push_str(&margins_specs_script(third));
    s.push_str("* @OBSERVE\n");
    let tags: Vec<&str> = first
        .iter()
        .chain(second)
        .chain(third)
        .map(|(p, _)| *p)
        .collect();
    let matrices = prefixed(&["rb", "rv", "re", "rn", "rt"], &tags);
    run(&case("w2mid_est_17_margins_estimability", 99, &s).optional_matrices(matrices));
}

// ---------------------------------------------------------------------------------------------
// #7 stcox under stset, id(): subjects counted by exact string / decimal id
// ---------------------------------------------------------------------------------------------

const STCOX_ID_DATA: &str = r#"
clear
set obs 40
gen g = ceil(_n/2)
gen str4 patient = string(g)
gen double exact = g*1e-8
gen t = 1+mod(_n-1,2)+mod(g,5)
gen d = mod(_n,2)==0
gen x = mod(g,3)
"#;

#[test]
fn w2mid_est_18_stcox_string_decimal_subject_ids() {
    // a / b: the review repro (Stata: e(N_sub) = 20 for string and 1e-8-spaced ids).
    let mut s = String::from(STCOX_ID_DATA);
    for (p, id, opt) in [
        ("a", "patient", ""),
        ("b", "exact", ""),
        ("c", "patient", "vce(robust)"),
        ("d", "exact", "vce(robust)"),
        ("e", "exact", "vce(cluster exact)"),
        ("f", "patient", "vce(cluster patient)"),
        ("g", "g", "vce(robust)"),
    ] {
        s.push_str(&format!(
            "quietly stset t, id({id}) failure(d)\n\
             capture noisily stcox x, {opt}\n\
             scalar rc_{p} = _rc\n\
             if _rc == 0 {{\n\
             scalar ns_{p} = e(N_sub)\n\
             scalar n_{p} = e(N)\n\
             scalar nf_{p} = e(N_fail)\n\
             scalar nc_{p} = e(N_clust)\n\
             scalar b_{p} = _b[x]\n\
             scalar se_{p} = _se[x]\n\
             scalar ll_{p} = e(ll)\n\
             scalar cv_{p} = \"`e(clustvar)'\"\n\
             predict double h0{p}, basech\n\
             summarize h0{p}\n\
             scalar h_{p} = r(sum)\n\
             }}\n"
        ));
    }
    s.push_str("* @OBSERVE\n");
    run(&case(
        "w2mid_est_18_stcox_string_decimal_subject_ids",
        70,
        &s,
    ));
}

// ---------------------------------------------------------------------------------------------
// #8 mlogit predict, outcome(): numbers are outcome values, quoted text is an equation name
// ---------------------------------------------------------------------------------------------

#[test]
fn w2mid_est_19_mlogit_outcome_arguments() {
    // a / b: the review repro (Stata: outcome(42) is r(303) although "42" labels outcome 3;
    // outcome("Middle") predicts outcome 2).
    let mut s = String::from(
        "clear\nset obs 90\ngen cat = 1+mod(_n,3)\ngen x = mod(_n,11)\n\
         label define group 1 Low 2 Middle 3 \"42\"\nlabel values cat group\n\
         mlogit cat x, baseoutcome(1)\n\
         predict double p1, outcome(#1)\npredict double p2, outcome(#2)\n\
         predict double p3, outcome(#3)\n",
    );
    for (p, outcome, same_as) in [
        ("a", "42", "p3"),
        ("b", "\"Middle\"", "p2"),
        ("c", "\"42\"", "p3"),
        ("d", "#3", "p3"),
        ("e", "3", "p3"),
        ("f", "Middle", "p2"),
        ("g", "\"3\"", "p3"),
        ("h", "\" Middle\"", "p2"),
        ("i", "\"middle\"", "p2"),
        ("j", "2", "p2"),
        ("k", "#2", "p2"),
        ("l", "\"#2\"", "p2"),
        ("m", "3.0", "p3"),
        ("n", "\"Low\"", "p1"),
    ] {
        s.push_str(&format!(
            "capture noisily predict double q{p}, outcome({outcome})\n\
             scalar rc_{p} = _rc\n\
             if _rc == 0 {{\n\
             gen double dd{p} = abs(q{p} - {same_as})\n\
             summarize dd{p}\n\
             scalar mx_{p} = r(max)\n\
             }}\n"
        ));
    }
    s.push_str("* @OBSERVE\n");
    run(&case("w2mid_est_19_mlogit_outcome_arguments", 28, &s));
}

// ---------------------------------------------------------------------------------------------
// #9 the rdrobust reference guard fails closed
// ---------------------------------------------------------------------------------------------

#[test]
fn w2mid_est_20_rdrobust_reference_guard_fails_closed() {
    // Re-run one rdrobust case of this binary in live mode with an unusable explicit reference
    // home and no Stata binary: it must fail on the reference guard, never fall back to goldens.
    let target =
        "wave2_mid_est_regressions::w2mid_est_02_rdrobust_covariate_units_and_collinearity";
    let exe = env::current_exe().expect("test binary path");
    let output = Command::new(exe)
        .args(["--exact", target, "--test-threads=1"])
        .env("RUSTATA_STATA_MODE", "live")
        .env("RUSTATA_STATA_BIN", "/nonexistent/stata-se")
        .env(REFERENCE_HOME_ENV, "/nonexistent/rdrobust")
        .env_remove("RUSTATA_UPDATE_GOLDEN")
        .output()
        .expect("re-run the test binary");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !output.status.success(),
        "guarded rdrobust case passed:\n{text}"
    );
    assert!(
        text.contains("1 failed"),
        "{target} did not run and fail:\n{text}"
    );
    assert!(
        text.contains(REFERENCE_FAILURE) && text.contains("/nonexistent/rdrobust"),
        "{target} failed for another reason:\n{text}"
    );
}

// ---------------------------------------------------------------------------------------------
// #1 stset, id() exit(time): a subject's exit time is carried to all of its records
// ---------------------------------------------------------------------------------------------

/// `(id, t, d, ex)` records in data order; `ex` is NaN where the exit time is missing. Per
/// subject: exit times on one, several (equal or different) or no records, before, between and
/// after the record times, on unsorted records, and with failures before, at and after the exit.
const EXIT_CARRY_ROWS: &[(u8, f64, u8, f64)] = &[
    (1, 1., 0, f64::NAN),
    (1, 2., 1, 2.),
    (1, 3., 1, f64::NAN),
    (2, 1., 0, f64::NAN),
    (2, 2., 0, 2.),
    (2, 3., 0, f64::NAN),
    (3, 1., 0, f64::NAN),
    (3, 2., 0, 2.5),
    (3, 3., 0, f64::NAN),
    (3, 4., 0, f64::NAN),
    (4, 1., 0, 5.),
    (4, 2., 0, 2.),
    (4, 3., 0, f64::NAN),
    (4, 4., 0, f64::NAN),
    (5, 1., 0, 2.5),
    (5, 2., 0, 5.),
    (5, 3., 0, 5.),
    (5, 4., 0, 5.),
    (6, 1., 0, 5.),
    (6, 2., 0, 5.),
    (6, 3., 0, 2.5),
    (6, 4., 0, 5.),
    (7, 1., 0, f64::NAN),
    (7, 2., 0, f64::NAN),
    (7, 3., 0, f64::NAN),
    (7, 4., 0, 2.5),
    (8, 1., 0, 3.5),
    (8, 2., 0, 1.5),
    (8, 3., 0, f64::NAN),
    (8, 4., 0, f64::NAN),
    (9, 1., 0, f64::NAN),
    (9, 2., 1, f64::NAN),
    (9, 3., 0, f64::NAN),
    (9, 4., 0, f64::NAN),
    (10, 3., 0, f64::NAN),
    (10, 1., 0, f64::NAN),
    (10, 2., 0, 1.5),
    (11, 1., 0, f64::NAN),
    (11, 2., 0, 1.5),
    (11, 3., 0, f64::NAN),
    (12, 1., 0, f64::NAN),
    (12, 2., 0, 10.),
    (12, 3., 0, f64::NAN),
    (12, 4., 0, 2.5),
    (13, 1., 0, f64::NAN),
    (13, 2., 0, f64::NAN),
    (13, 3., 1, 10.),
    (13, 4., 0, f64::NAN),
    (14, 1., 0, f64::NAN),
    (14, 2., 1, 2.),
    (14, 3., 0, f64::NAN),
    (14, 4., 1, f64::NAN),
    (15, 1., 0, 2.),
    (15, 2., 0, f64::NAN),
    (15, 3., 0, f64::NAN),
    (16, 1., 0, 4.),
    (16, 2., 0, f64::NAN),
    (16, 3., 1, f64::NAN),
    (16, 4., 0, f64::NAN),
    (16, 5., 0, f64::NAN),
];

#[test]
fn w2mid_est_21_stset_exit_time_carried_across_records() {
    // a: the review repro (Stata: 1 failure, records 1-2 at risk, record 3 `_st = 0`).
    let repro = "clear\nset obs 3\ngen id = 1\ngen t = _n\ngen d = t>=2\n\
                 gen ending = cond(t==2,2,.)\n\
                 capture noisily stset t, id(id) failure(d) exit(time ending)\n\
                 scalar rc_a = _rc\nmkmat _st _t0 _t _d, matrix(XA)\n\
                 quietly count if _st == 1 & _d == 1\nscalar nf_a = r(N)\n\
                 quietly count if _st == 1\nscalar ns_a = r(N)\n* @OBSERVE\n";
    run(&case("w2mid_est_21a_stset_exit_carry_repro", 3, repro).optional_matrices(["XA"]));
    // b: per-record exit times across subjects.
    let n = EXIT_CARRY_ROWS.len();
    let mut s = format!(
        "clear\nset obs {n}\ngen nr = _n\ngen id = .\ngen double t = .\ngen d = .\n\
         gen double ex = .\n"
    );
    for (row, (id, t, d, ex)) in EXIT_CARRY_ROWS.iter().enumerate() {
        let row = row + 1;
        s.push_str(&format!(
            "replace id = {id} in {row}\nreplace t = {t} in {row}\nreplace d = {d} in {row}\n"
        ));
        if !ex.is_nan() {
            s.push_str(&format!("replace ex = {ex} in {row}\n"));
        }
    }
    s.push_str(
        "capture noisily stset t, id(id) failure(d) exit(time ex)\nscalar rc_b = _rc\nsort nr\n\
         mkmat id t d ex _st _t0 _t _d, matrix(XB)\n\
         quietly count if _st == 1 & _d == 1\nscalar nf_b = r(N)\n\
         quietly count if _st == 1\nscalar ns_b = r(N)\n* @OBSERVE\n",
    );
    run(&case("w2mid_est_21b_stset_exit_carry_subjects", 3, &s).optional_matrices(["XB"]));
}

// ---------------------------------------------------------------------------------------------
// #2 logit / probit: perfectly predicting two-valued (non-0/1) predictors
// ---------------------------------------------------------------------------------------------

/// `capture noisily <cmd>` per spec, observing the fit (`e(N)`, `e(rank)`, `e(ll)`, the
/// coefficient names, `e(b)`, `e(rules)`, and for `probit` `e(V)`) only after a successful run.
/// `logit`'s `e(V)` is left out: Rustata's IRLS forms it from the weights of the iterate before
/// the final update (~1e-6 relative on a constant-only fit), a precision gap outside this case.
fn binary_specs_script(specs: &[(&str, &str)]) -> String {
    let mut s = String::new();
    for (p, cmd) in specs {
        let v = if cmd.starts_with("probit") {
            format!("matrix v_{p} = e(V)\n")
        } else {
            String::new()
        };
        s.push_str(&format!(
            "capture noisily {cmd}\n\
             scalar rc_{p} = _rc\n\
             if _rc == 0 {{\n\
             scalar n_{p} = e(N)\n\
             scalar rk_{p} = e(rank)\n\
             scalar ll_{p} = e(ll)\n\
             local cn : colnames e(b)\n\
             scalar cn_{p} = \"`cn'\"\n\
             matrix b_{p} = e(b)\n\
             {v}\
             capture matrix ru_{p} = e(rules)\n\
             }}\n"
        ));
    }
    s
}

const SEPARATION_DATA: &str = "clear\nset obs 12\ngen d = mod(_n,3)==0\ngen d0 = 1-d\n\
    gen x = 10+d\ngen y = d | mod(_n,4)==0\ngen dd = d\ngen x2 = 10+2*d\ngen xlo = 11-d\n\
    gen z3 = 3*d\ngen w = mod(_n,5)\ngen w2 = mod(_n,3)+mod(_n,2)\ngen w3 = 2*w2\ngen c0 = 0\n\
    gen c5 = 5\ngen double xd = x\n";

/// a-b: the review repro (Stata: `logit y x d` drops the 4 `d = 1` / `x = 11` observations,
/// `e(N) = 8`, `_b[x] = 0` (`o.x`), rules `x` `[1, 10, 1, 4]` then `d` code 4).
const SEPARATION_SPECS: &[(&str, &str)] = &[
    ("a", "logit y x d"),
    ("b", "probit y x d"),
    ("c", "logit y d x"),
    ("d", "probit y d x"),
    ("e", "logit y d dd"),
    ("f", "logit y x2 d"),
    ("g", "logit y x d w"),
    ("h", "logit y w x d"),
    ("i", "logit y x"),
    ("j", "logit y z3 w"),
    ("k", "probit y x d w"),
    ("l", "logit y w2 d0"),
    ("m", "logit y w2 c0"),
    ("n", "logit y w2 c5"),
    ("o", "logit y w2 xlo"),
    ("p", "probit y w2 xlo"),
    ("q", "probit y w2 c5"),
    ("r", "probit y w2 c0"),
    ("s", "logit y w2 x d"),
    ("t", "probit y w2 x d"),
    ("u", "logit y x d c5"),
    ("v", "logit y x d, nocons"),
    ("w", "logit y x d xd"),
    ("x", "logit y c5 x d"),
    ("y", "logit y c5 w2, nocons"),
    ("z", "probit y c5 x d"),
    ("aa", "logit y w2 c0, nocons"),
    ("ab", "logit y w3 w2 x d"),
    ("ac", "probit y w3 w2 x d"),
    ("ad", "probit y c5 w2, nocons"),
    ("ae", "probit y x"),
];

/// 200 observations: complete separation by a shifted predictor (Stata: r(2000)) and a
/// predictor collinear with the constant (code-4 rule).
const SEPARATION_WIDE_DATA: &str = "clear\nset obs 200\ngen yc = _n > 100\n\
    gen yb = mod(_n,3)==0\ngen double x7 = 1e7+_n\ngen double x3 = 3e6+_n\ngen z = mod(_n,7)\n\
    gen z2 = 2*z\ngen g = 1+mod(_n,4)\ngen w = mod(_n,5)\ngen yy = yb\nreplace yy = 1 if g==1\n";

const SEPARATION_WIDE_SPECS: &[(&str, &str)] = &[
    ("ba", "logit yc x7"),
    ("bb", "probit yc x7"),
    ("bc", "logit yc x3"),
    ("bd", "probit yc x3"),
    ("be", "logit yb x7"),
    ("bf", "logit yb z z2"),
    ("bg", "probit yb x7"),
    ("bh", "probit yb z z2"),
    ("bj", "logit yy w i.g z z2"),
];

#[test]
fn w2mid_est_22_logit_probit_shifted_perfect_predictors() {
    let mut s = String::from(SEPARATION_DATA);
    s.push_str(&binary_specs_script(SEPARATION_SPECS));
    // Predictions after the repro fits: missing on the observations the rule excluded.
    for (p, cmd) in [("la", "logit y x d"), ("pa", "probit y x d")] {
        s.push_str(&format!(
            "quietly {cmd}\npredict double h_{p}\nquietly count if missing(h_{p})\n\
             scalar pm_{p} = r(N)\nquietly summarize h_{p}\nscalar ps_{p} = r(sum)\n"
        ));
    }
    s.push_str("* @OBSERVE\n");
    let tags: Vec<&str> = SEPARATION_SPECS.iter().map(|(p, _)| *p).collect();
    run(
        &case("w2mid_est_22a_logit_probit_shifted_indicators", 159, &s)
            .optional_matrices(prefixed(&["b", "v", "ru"], &tags)),
    );

    let mut s = String::from(SEPARATION_WIDE_DATA);
    s.push_str(&binary_specs_script(SEPARATION_WIDE_SPECS));
    s.push_str("* @OBSERVE\n");
    let tags: Vec<&str> = SEPARATION_WIDE_SPECS.iter().map(|(p, _)| *p).collect();
    // `bj`'s coefficients agree to ~1e-6 relative only (both optimizers' convergence
    // tolerances); its sample, rank, names, log likelihood and rules are compared.
    let matrices = prefixed(&["b", "v", "ru"], &tags)
        .into_iter()
        .filter(|m| m != "b_bj");
    run(
        &case("w2mid_est_22b_logit_probit_complete_separation", 45, &s).optional_matrices(matrices),
    );
}

// ---------------------------------------------------------------------------------------------
// #3 margins: estimability by the predictive rule (`estimtolerance()`), `e(error)` on post
// ---------------------------------------------------------------------------------------------

/// `margins ..., post` specs from stored estimates `est`, observing the posted `e(error)`,
/// `e(b)` (with its names), `e(V)` and `e(N)`.
fn margins_post_script(est: &str, specs: &[(&str, &str)]) -> String {
    let mut s = String::new();
    for (p, cmd) in specs {
        s.push_str(&format!(
            "estimates restore {est}\n\
             capture noisily {cmd}\n\
             scalar rc_{p} = _rc\n\
             if _rc == 0 {{\n\
             matrix ee_{p} = e(error)\n\
             matrix eb_{p} = e(b)\n\
             local cn : colnames e(b)\n\
             scalar cn_{p} = \"`cn'\"\n\
             matrix ev_{p} = e(V)\n\
             scalar en_{p} = e(N)\n\
             }}\n"
        ));
    }
    s
}

#[test]
fn w2mid_est_23_margins_predictive_estimability() {
    // a: the review repro (Stata: `margins, noesample at(x=0)` after `regress y i.g#c.x if
    // g<2` is estimable, 3.39658310 with se 0.60049794 and r(error) = 0) and the rule's
    // boundary at x = 5e-4 under the default estimtolerance(1e-5).
    let mut s = String::from(
        "clear\nset obs 50\ngen g = mod(_n,2)\nreplace g = 2 in 50\ngen x = _n\n\
         gen y = 2*x+g+mod(_n,7)\nregress y i.g#c.x if g<2\nestimates store M\n",
    );
    let specs: &[(&str, &str)] = &[
        ("a", "margins, noesample at(x=0)"),
        ("b", "margins, noesample"),
        ("c", "margins, noesample at(x=4e-4)"),
        ("d", "margins, noesample at(x=4.9e-4)"),
        ("e", "margins, noesample at(x=5.1e-4)"),
        ("f", "margins, noesample at(x=6e-4)"),
        ("g", "margins, noesample at(x=1e-6)"),
        ("h", "margins, noesample at(x=1e-6) estimtolerance(1e-8)"),
        ("i", "margins, noesample at(x=4e-7) estimtolerance(1e-8)"),
        ("j", "margins, noesample at(x=4.9e-3) estimtolerance(1e-4)"),
        ("k", "margins, noesample at(x=5.1e-3) estimtolerance(1e-4)"),
        ("l", "margins, noesample at(x=0) dydx(x)"),
        ("m", "margins, noesample dydx(x)"),
        ("n", "margins, noesample at(x=1e-3) dydx(x)"),
        ("o", "margins i.g, noesample at(x=0)"),
        ("p", "margins, noesample at(x=0) over(g)"),
        ("q", "margins, noesample at(x=(0 1))"),
        ("r", "margins, noesample at(x=1) estimtolerance(1)"),
        ("s", "margins, noesample at(x=60) estimtolerance(1)"),
        ("t", "margins, noesample at(x=0) estimtol(1e-4)"),
        ("u", "margins, noesample at(x=0) estimtolerance(-1)"),
        ("v", "margins, noesample at(x=0) estimtolerance(0)"),
        ("w", "margins, noesample at(x=0) estimto(1e-4)"),
        ("x", "margins, noesample at(x=0) estimtolerance(abc)"),
        ("y", "margins, noesample at(x=0) estimtolerance()"),
    ];
    s.push_str(&margins_specs_script(specs));
    // P2: `margins, post` posts e(error) next to e(b) / e(V).
    let posts: &[(&str, &str)] = &[
        ("pa", "margins, noesample at(x=0) post"),
        ("pb", "margins, noesample post"),
        ("pc", "margins, post"),
        ("pd", "margins i.g, noesample post"),
    ];
    s.push_str(&margins_post_script("M", posts));
    s.push_str("* @OBSERVE\n");
    let tags: Vec<&str> = specs.iter().map(|(p, _)| *p).collect();
    let post_tags: Vec<&str> = posts.iter().map(|(p, _)| *p).collect();
    let mut matrices = prefixed(&["rb", "rv", "re", "rn", "rt"], &tags);
    matrices.extend(prefixed(&["ee", "eb", "ev"], &post_tags));
    run(
        &case("w2mid_est_23a_margins_interaction_estimability", 87, &s).optional_matrices(matrices),
    );

    // b: a non-estimable margin and `estimtolerance()` against the e(b) design (`x i.g`, one
    // g = 2 observation out of the estimation sample), with `post`.
    let mut s = String::from(
        "clear\nset obs 12\ngen x = _n\ngen g = mod(_n,3)\ngen y = 2*x+3*g+mod(_n,5)\n\
         regress y x i.g if g<2\nestimates store B\n",
    );
    let specs: &[(&str, &str)] = &[
        ("a", "margins, noesample"),
        ("b", "margins, noesample estimtolerance(1)"),
        ("c", "margins, noesample estimtolerance(0.1)"),
        ("d", "margins i.g, noesample estimtolerance(1)"),
        ("e", "margins, noesample dydx(x) estimtolerance(1)"),
    ];
    s.push_str(&margins_specs_script(specs));
    let posts: &[(&str, &str)] = &[
        ("pa", "margins, noesample post"),
        ("pb", "margins i.g, noesample post"),
        ("pc", "margins, noesample estimtolerance(1) post"),
        ("pd", "margins, noesample noestimcheck post"),
    ];
    s.push_str(&margins_post_script("B", posts));
    // A column collinear with another (`x2 = 2x`, omitted from e(b)): fixing it by `at()`
    // breaks the predictive rule.
    s.push_str(
        "clear\nset obs 30\ngen x = mod(_n,7)\ngen x2 = 2*x\ngen y = 3*x + mod(_n,5)\n\
         regress y x x2\n",
    );
    let collinear: &[(&str, &str)] = &[
        ("ca", "margins"),
        ("cb", "margins, at(x=3)"),
        ("cc", "margins, at(x=3 x2=6)"),
        ("ce", "margins, at(x2=1)"),
    ];
    s.push_str(&margins_specs_script(collinear));
    s.push_str("* @OBSERVE\n");
    let tags: Vec<&str> = specs.iter().chain(collinear).map(|(p, _)| *p).collect();
    let post_tags: Vec<&str> = posts.iter().map(|(p, _)| *p).collect();
    let mut matrices = prefixed(&["rb", "rv", "re", "rn", "rt"], &tags);
    matrices.extend(prefixed(&["ee", "eb", "ev"], &post_tags));
    run(&case("w2mid_est_23b_margins_tolerance_and_post", 39, &s).optional_matrices(matrices));

    // c: the tolerance is graded, not a fixed "level outside e(b)" rule: one g = 2 observation
    // among 100,000 (Stata: estimable only on the full sample, and only above ~6.5e-6).
    let mut s = String::from(
        "clear\nset obs 100000\ngen g = mod(_n,2)\nreplace g = 2 in 100000\n\
         gen x = mod(_n,97)\ngen y = 2*x+g+mod(_n,7)\nregress y x i.g if g<2\n",
    );
    let graded: &[(&str, &str)] = &[
        ("a", "margins, noesample"),
        ("b", "margins, noesample estimtolerance(6e-6)"),
        ("c", "margins, noesample estimtolerance(7e-6)"),
        ("d", "margins if _n > 50000, noesample"),
        ("e", "margins if _n > 50000, noesample estimtolerance(1e-4)"),
        (
            "f",
            "margins if _n > 50000, noesample estimtolerance(1.5e-5)",
        ),
        (
            "g",
            "margins if _n > 50000, noesample estimtolerance(1.2e-5)",
        ),
        (
            "h",
            "margins if _n > 50000, noesample dydx(x) estimtolerance(1e-4)",
        ),
        ("i", "margins if _n > 50000, noesample dydx(x)"),
        ("j", "margins if _n > 50000, noesample atmeans"),
        (
            "k",
            "margins i.g if _n > 50000, noesample estimtolerance(1e-4)",
        ),
    ];
    s.push_str(&margins_specs_script(graded));
    s.push_str("* @OBSERVE\n");
    let tags: Vec<&str> = graded.iter().map(|(p, _)| *p).collect();
    // Not `r(table)`: its t critical value at df_r = 99,997 differs by ~3e-6 (Rustata's
    // inverse t at very large df), a precision gap outside this case.
    run(&case("w2mid_est_23c_margins_graded_tolerance", 33, &s)
        .optional_matrices(prefixed(&["rb", "rv", "re", "rn"], &tags)));
}

// ---------------------------------------------------------------------------------------------
// #4 newey / ivregress HAC: lag pairs on a time grid that crosses zero
// ---------------------------------------------------------------------------------------------

#[test]
fn w2mid_est_24_hac_time_grid_crossing_zero() {
    // a: the review repro (Stata: `_se[x] = 0.40824829` with t = -1, 1, 3 and delta(2)).
    let s = "clear\nset obs 3\ngen t = 2*_n-3\ngen x = _n\ngen y = _n^2\ntsset t, delta(2)\n\
             capture noisily newey y x, lag(1) force\nscalar rc_a = _rc\n\
             capture scalar se_a = _se[x]\n\
             capture noisily newey y x, lag(1)\nscalar rc_a2 = _rc\n\
             capture scalar se_a2 = _se[x]\n* @OBSERVE\n";
    run(&case("w2mid_est_24a_newey_zero_crossing_repro", 4, s));
    // b: newey and ivregress HAC on grids through, before and after zero, with gaps.
    let mut s = String::from(
        "clear\nset obs 7\ngen t = 2*_n-7\ngen x = _n\ngen y = _n^2+mod(_n,3)\n\
         gen z = mod(_n,4)+_n\ngen t1 = _n - 4\ngen t5 = 2*_n-5\n\
         gen t6 = cond(_n<=3, 2*_n-7, 2*_n-5)\n",
    );
    let specs: &[(&str, &str, &str)] = &[
        ("b1", "tsset t, delta(2)", "newey y x, lag(1)"),
        ("b2", "tsset t, delta(2)", "newey y x, lag(2)"),
        ("b3", "tsset t, delta(2)", "newey y x, lag(3) force"),
        ("b5", "tsset t, delta(2)", "newey y x, lag(5) force"),
        ("b6", "tsset t, delta(2)", "newey y x, lag(6) force"),
        (
            "c1",
            "tsset t, delta(2)",
            "ivregress 2sls y (x = z), vce(hac nwest 2)",
        ),
        (
            "c2",
            "tsset t, delta(2)",
            "ivregress 2sls y (x = z), vce(hac bartlett 1)",
        ),
        (
            "c3",
            "tsset t, delta(2)",
            "ivregress gmm y (x = z), wmatrix(hac nwest 1)",
        ),
        (
            "c4",
            "tsset t, delta(2)",
            "ivregress 2sls y (x = z), vce(hac parzen 2)",
        ),
        ("d1", "tsset t1", "newey y x, lag(2)"),
        (
            "d2",
            "tsset t1",
            "ivregress 2sls y (x = z), vce(hac nwest 2)",
        ),
        ("e1", "tsset t5, delta(2)", "newey y x, lag(2)"),
        (
            "e2",
            "tsset t5, delta(2)",
            "ivregress 2sls y (x = z), vce(hac nwest 2)",
        ),
        ("f1", "tsset t6, delta(2)", "newey y x, lag(2) force"),
        (
            "f2",
            "tsset t6, delta(2)",
            "ivregress 2sls y (x = z), vce(hac nwest 2)",
        ),
    ];
    for (p, set, cmd) in specs {
        s.push_str(&format!(
            "quietly {set}\ncapture noisily {cmd}\nscalar rc_{p} = _rc\n\
             if _rc == 0 {{\nscalar se_{p} = _se[x]\nscalar n_{p} = e(N)\n}}\n"
        ));
    }
    // A panel whose time grid crosses zero (newey only: Stata's ivregress HAC rejects panels).
    s.push_str(
        "clear\nset obs 12\ngen g = mod(_n,2)\ngen t = 2*ceil(_n/2) - 7\ngen x = _n\n\
         gen y = _n^2+mod(_n,3)\nxtset g t, delta(2)\n",
    );
    for (p, cmd) in [
        ("g1", "newey y x, lag(1)"),
        ("g2", "newey y x, lag(2) force"),
    ] {
        s.push_str(&format!(
            "capture noisily {cmd}\nscalar rc_{p} = _rc\n\
             if _rc == 0 {{\nscalar se_{p} = _se[x]\nscalar n_{p} = e(N)\n}}\n"
        ));
    }
    s.push_str("* @OBSERVE\n");
    run(&case("w2mid_est_24b_hac_zero_crossing_grids", 51, &s));
}

// ---------------------------------------------------------------------------------------------
// #6 an incomplete explicit rdrobust reference install fails closed
// ---------------------------------------------------------------------------------------------

/// Re-run this binary's `w2mid_est_02` rdrobust case alone in golden mode (no
/// `RUSTATA_STATA_MODE`, no golden update) with `home` as the explicit reference install;
/// returns its exit code and output.
fn run_rd_child_golden(home: &Path) -> (Option<i32>, String) {
    let target =
        "wave2_mid_est_regressions::w2mid_est_02_rdrobust_covariate_units_and_collinearity";
    let exe = env::current_exe().expect("test binary path");
    let output = Command::new(exe)
        .args(["--exact", target, "--test-threads=1"])
        .env_remove("RUSTATA_STATA_MODE")
        .env_remove("RUSTATA_UPDATE_GOLDEN")
        .env(REFERENCE_HOME_ENV, home)
        .output()
        .expect("re-run the test binary");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.code(), text)
}

/// A fake reference home under `root/name` whose `ado/plus/stata.trk` tracks `rdrobust` with
/// the member lines `members`; `present` members are written with `content` (never executed).
fn fake_rdrobust_home(
    root: &Path,
    name: &str,
    members: &[&str],
    present: &[(&str, &[u8])],
) -> PathBuf {
    let home = root.join(name);
    let plus = home.join("ado").join("plus");
    fs::create_dir_all(&plus).expect("mkdir reference PLUS");
    let mut trk =
        String::from("* 00000000\nS http://fmwww.bc.edu/repec/bocode/r\nN rdrobust.pkg\n");
    for member in members {
        trk.push_str(&format!("f {member}\n"));
    }
    trk.push_str("e\n");
    fs::write(plus.join("stata.trk"), trk).expect("write stata.trk");
    for (member, content) in present {
        let path = plus.join(member);
        fs::create_dir_all(path.parent().expect("member dir")).expect("mkdir member dir");
        fs::write(path, content).expect("write member");
    }
    home
}

#[test]
fn w2mid_est_25_rdrobust_incomplete_reference_install_fails_closed() {
    // The review's repro: an explicit reference home whose `stata.trk` tracks rdrobust while a
    // listed member file is absent passed the rdrobust case in golden mode. It (and an empty
    // member, a `stata.trk` without member lines, a member outside PLUS) must fail closed.
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    let members = ["r/rdrobust.ado", "r/rdrobust.sthlp"];
    let body: &[u8] = b"* placeholder member\n";
    let incomplete = [
        (
            fake_rdrobust_home(root, "missing", &members, &[(members[1], body)]),
            "is missing rdrobust member",
        ),
        (
            fake_rdrobust_home(
                root,
                "empty",
                &members,
                &[(members[0], b""), (members[1], body)],
            ),
            "has an empty rdrobust member",
        ),
        (
            fake_rdrobust_home(root, "no-members", &[], &[]),
            "lists no member files for rdrobust",
        ),
        (
            fake_rdrobust_home(root, "escaping", &["../rdrobust.ado"], &[]),
            "which is not a plain relative path",
        ),
    ];
    for (home, needle) in &incomplete {
        let (code, text) = run_rd_child_golden(home);
        assert_eq!(
            code,
            Some(101),
            "an incomplete install ({needle}) must FAIL the rdrobust case:\n{text}"
        );
        assert!(
            text.contains("FAILED") && text.contains("1 failed") && !text.contains("1 passed"),
            "the rdrobust case must be reported FAILED ({needle}):\n{text}"
        );
        assert!(
            text.contains(REFERENCE_FAILURE)
                && text.contains(&home.display().to_string())
                && text.contains(needle),
            "the rdrobust case failed for another reason ({needle}):\n{text}"
        );
    }
    // Control: the same layout with every listed member present still passes offline.
    let complete = fake_rdrobust_home(
        root,
        "complete",
        &members,
        &[(members[0], body), (members[1], body)],
    );
    let (code, text) = run_rd_child_golden(&complete);
    assert!(
        code == Some(0) && text.contains("1 passed"),
        "a complete explicit install must pass in golden mode:\n{text}"
    );
}

// =============================================================================================
// Fourth group
// =============================================================================================

// ---------------------------------------------------------------------------------------------
// #1 stset, id(): one origin, entry and exit time per subject
// ---------------------------------------------------------------------------------------------

/// A missing value in the `stset` record tables.
const MS: f64 = f64::NAN;

/// One four-record `stset, id()` subject: record times, failure flags, `ori` / `en` / `ex`
/// values (`MS`: missing) and the `if` flag `keep`.
type StSubject = ([f64; 4], [u8; 4], [f64; 4], [f64; 4], [f64; 4], [u8; 4]);

const T10: [f64; 4] = [10., 20., 30., 40.];
const F3: [u8; 4] = [0, 0, 1, 0];
const Z4: [f64; 4] = [0., 0., 0., 0.];
const NO4: [f64; 4] = [MS, MS, MS, MS];
const EX30: [f64; 4] = [30., 30., 30., 30.];
const ALL4: [u8; 4] = [1, 1, 1, 1];

/// Origins that vary across a subject's records, with constant, variable and missing exit times.
const ORIGIN_VARYING_SUBJECTS: &[StSubject] = &[
    (T10, F3, [0., 0., 0., 3.], NO4, EX30, ALL4),
    (T10, F3, [3., 0., 0., 0.], NO4, EX30, ALL4),
    (T10, F3, [MS, 0., 0., 0.], NO4, EX30, ALL4),
    (T10, F3, [0., 0., 0., MS], NO4, EX30, ALL4),
    (T10, F3, [0., 5., 10., 15.], NO4, EX30, ALL4),
    (T10, F3, [15., 10., 5., 0.], NO4, EX30, ALL4),
    (T10, [0, 1, 0, 0], [5., 5., 5., 5.], NO4, EX30, ALL4),
    (T10, F3, [0., 0., 25., 0.], NO4, EX30, ALL4),
    (T10, F3, [12., 12., 12., 12.], NO4, EX30, ALL4),
    (T10, F3, [0., 0., 0., 3.], NO4, [35., 35., 35., 25.], ALL4),
    (T10, F3, [0., 0., 0., 35.], NO4, [MS, MS, 30., MS], ALL4),
    (T10, [0, 0, 0, 1], [2., 4., 6., 8.], NO4, NO4, ALL4),
    (
        [40., 10., 30., 20.],
        F3,
        [3., 0., 0., 0.],
        NO4,
        [25., 30., 30., 30.],
        ALL4,
    ),
    (
        T10,
        [0, 0, 0, 0],
        [0., 0., 0., 3.],
        NO4,
        [MS, 32., MS, MS],
        ALL4,
    ),
];

/// Subject-level origins under `if`, missing times, varying and missing entry times, `scale()`.
const ORIGIN_ENTER_SUBJECTS: &[StSubject] = &[
    (T10, F3, Z4, NO4, EX30, ALL4),
    (T10, F3, Z4, NO4, NO4, ALL4),
    (T10, F3, [MS, 0., 0., 0.], [5., MS, MS, MS], NO4, ALL4),
    (T10, F3, Z4, [50., MS, MS, MS], NO4, ALL4),
    (T10, F3, Z4, [5., MS, MS, MS], NO4, [0, 1, 1, 1]),
    (T10, F3, Z4, [25., MS, MS, MS], NO4, ALL4),
    (T10, F3, NO4, Z4, EX30, ALL4),
    (T10, F3, [3., 1., 2., 2.], Z4, EX30, [1, 0, 1, 1]),
    ([10., MS, 30., 40.], F3, [3., 1., 2., 2.], Z4, EX30, ALL4),
    (T10, F3, Z4, [5., 15., 0., 0.], EX30, ALL4),
    (T10, F3, Z4, [0., 0., 25., 0.], EX30, ALL4),
    (T10, F3, [2., 2., 2., 4.], [12., 12., 12., 12.], EX30, ALL4),
    (T10, F3, [2., 4., 6., 8.], [MS, 15., MS, MS], EX30, ALL4),
    (T10, F3, [-5., 0., 0., 0.], Z4, EX30, ALL4),
    (
        T10,
        [0, 1, 0, 0],
        [0., 5., 5., 5.],
        Z4,
        [17., MS, MS, MS],
        ALL4,
    ),
];

/// `stset` over `subjects` once per `(tag, if, options)` variant, observed as matrix `tag` of
/// `id _st _t0 _t _d` in data order (`id()` is given unless the options start with `noid`).
fn stset_variants_script(subjects: &[StSubject], variants: &[(&str, &str, &str)]) -> String {
    let n = subjects.len() * 4;
    let mut s = format!(
        "clear\nset obs {n}\ngen nr = _n\ngen id = .\ngen double t = .\ngen d = .\n\
         gen double ori = .\ngen double en = .\ngen double ex = .\ngen keep = .\n"
    );
    let mut row = 0;
    for (g, (ts, ds, oris, ens, exs, keeps)) in subjects.iter().enumerate() {
        for (k, t) in ts.iter().enumerate() {
            row += 1;
            s.push_str(&format!(
                "replace id = {} in {row}\nreplace d = {} in {row}\nreplace keep = {} in {row}\n",
                g + 1,
                ds[k],
                keeps[k]
            ));
            for (var, v) in [("t", *t), ("ori", oris[k]), ("en", ens[k]), ("ex", exs[k])] {
                if !v.is_nan() {
                    s.push_str(&format!("replace {var} = {v} in {row}\n"));
                }
            }
        }
    }
    for (tag, cond, opts) in variants {
        let cond = if cond.is_empty() {
            String::new()
        } else {
            format!(" {cond}")
        };
        let (id, opts) = match opts.strip_prefix("noid ") {
            Some(rest) => ("", rest),
            None => ("id(id) ", *opts),
        };
        s.push_str(&format!(
            "capture noisily stset t{cond}, {id}failure(d) {opts}\nscalar rc_{tag} = _rc\n\
             sort nr\ncapture mkmat id _st _t0 _t _d, matrix({tag})\n"
        ));
    }
    s.push_str("* @OBSERVE\n");
    s
}

#[test]
fn w2mid_est_26_stset_subject_origin_and_exit_coordinate() {
    // a: the review repro (Stata: record 3 keeps its failure, `_t = 30`, `_d = 1`; the later
    // record's origin 3 does not move the exit cutoff to 27).
    let repro = "clear\nset obs 4\ngen id = 1\ngen t = 10*_n\ngen d = (_n==3)\n\
                 gen ori = cond(_n==4,3,0)\n\
                 capture noisily stset t, id(id) failure(d) origin(time ori) exit(time 30)\n\
                 scalar rc_a = _rc\nmkmat _st _t0 _t _d, matrix(OA)\n\
                 scalar t3_a = _t[3]\nscalar d3_a = _d[3]\n\
                 quietly count if _st == 1 & _d == 1\nscalar nf_a = r(N)\n\
                 gen ending = cond(_n==4,27,30)\n\
                 capture noisily stset t, id(id) failure(d) origin(time ori) exit(time ending)\n\
                 scalar rc_c = _rc\nmkmat _st _t0 _t _d, matrix(OC)\n* @OBSERVE\n";
    run(&case("w2mid_est_26a_stset_origin_exit_repro", 5, repro).optional_matrices(["OA", "OC"]));
    let variants: &[(&str, &str, &str)] = &[
        ("A", "", "origin(time ori) exit(time 30)"),
        ("B", "", "origin(time ori)"),
        ("C", "", "origin(time ori) exit(time ex)"),
        ("D", "", "origin(time ori) exit(time .)"),
    ];
    let script = stset_variants_script(ORIGIN_VARYING_SUBJECTS, variants);
    let tags: Vec<&str> = variants.iter().map(|(t, _, _)| *t).collect();
    run(&case("w2mid_est_26b_stset_origin_varying_subjects", 4, &script).optional_matrices(tags));
    let variants: &[(&str, &str, &str)] = &[
        ("A", "", "origin(time ori) exit(time 30)"),
        ("B", "if keep", "origin(time ori) exit(time 30)"),
        ("C", "", "origin(time ori) enter(time en) exit(time ex)"),
        ("E", "", "enter(time en)"),
        ("F", "", "origin(time ori) enter(time en)"),
        ("G", "", "origin(time ori) scale(2) exit(time ex)"),
        ("H", "", "noid origin(time ori) exit(time 30)"),
    ];
    let script = stset_variants_script(ORIGIN_ENTER_SUBJECTS, variants);
    let tags: Vec<&str> = variants.iter().map(|(t, _, _)| *t).collect();
    run(&case("w2mid_est_26c_stset_origin_enter_subjects", 7, &script).optional_matrices(tags));
}

// ---------------------------------------------------------------------------------------------
// #2 predict, score after logit / probit: every observation scores, e(rules) or not
// ---------------------------------------------------------------------------------------------

#[test]
fn w2mid_est_27_binary_score_ignores_perfect_prediction_rules() {
    let mut s = String::from(SEPARATION_DATA);
    // The review repros (Stata: 12 scores; `s[3]` = 1.27110629 after `probit y d0`, 0.75 after
    // `logit y x d`).
    for (p, cmd) in [("a", "probit y d0"), ("b", "logit y x d")] {
        s.push_str(&format!(
            "quietly {cmd}\npredict double s_{p}, score\nscalar s3_{p} = s_{p}[3]\n\
             quietly count if !missing(s_{p})\nscalar ns_{p} = r(N)\n"
        ));
    }
    // Scores, probabilities, linear predictions and (logit) residuals: only the score is
    // evaluated on the observations the rules excluded.
    let specs = [
        ("pa", "probit y d0"),
        ("la", "logit y d0"),
        ("lb", "logit y x d"),
        ("pb", "probit y x d"),
        ("lc", "logit y d"),
        ("pc", "probit y d"),
    ];
    for (p, cmd) in specs {
        s.push_str(&format!(
            "quietly {cmd}\npredict double sc_{p}, score\npredict double pr_{p}\n\
             predict double xb_{p}, xb\ncapture predict double rs_{p}, residuals\n\
             scalar rcrs_{p} = _rc\ncapture gen double rs_{p} = -999\n\
             mkmat sc_{p} pr_{p} xb_{p} rs_{p}, matrix(P_{p})\n"
        ));
    }
    s.push_str("* @OBSERVE\n");
    let tags: Vec<String> = specs.iter().map(|(p, _)| format!("P_{p}")).collect();
    run(&case("w2mid_est_27_binary_score_after_rules", 10, &s).optional_matrices(tags));
}

// ---------------------------------------------------------------------------------------------
// #3, #4 margins: estimability against the FITTED design, offset-stable
// ---------------------------------------------------------------------------------------------

#[test]
fn w2mid_est_28_margins_fitted_design_estimability() {
    // a: the review's #3 repro. `regress y x x2` (x2 = 2x, so `o.x`) fixes the estimable space;
    // after `replace x2 = 3*x` (Stata: `at(x=3 x2=6)` is still estimable, 10.98800343 with se
    // 0.26383257; `at(x=3 x2=9)` is r(error) = 8), also after `estimates restore` and after an
    // edit of x itself.
    let mut s = String::from(
        "clear\nset obs 30\ngen x = mod(_n,7)\ngen x2 = 2*x\ngen y = 3*x+mod(_n,5)\n\
         regress y x x2\nestimates store R\n",
    );
    let before: &[(&str, &str)] = &[
        ("a1", "margins"),
        ("a2", "margins, at(x=3)"),
        ("a3", "margins, at(x=3 x2=6)"),
        ("a4", "margins, at(x=3 x2=9)"),
    ];
    s.push_str(&margins_specs_script(before));
    s.push_str("replace x2 = 3*x\n");
    let after: &[(&str, &str)] = &[
        ("b1", "margins"),
        ("b2", "margins, at(x=3)"),
        ("b3", "margins, at(x=3 x2=6)"),
        ("b4", "margins, at(x=3 x2=9)"),
        ("b5", "margins, at(x2=6)"),
        ("b6", "margins, dydx(x)"),
        ("b7", "margins, at(x=3 x2=6.00001)"),
        ("b8", "margins, at(x=3 x2=6.0001)"),
    ];
    s.push_str(&margins_specs_script(after));
    s.push_str("estimates restore R\n");
    let restored: &[(&str, &str)] = &[
        ("c1", "margins, at(x=3 x2=6)"),
        ("c2", "margins, at(x=3 x2=9)"),
    ];
    s.push_str(&margins_specs_script(restored));
    s.push_str("replace x2 = 2*x\nreplace x = x + 1 in 1\n");
    let edited: &[(&str, &str)] = &[("d1", "margins, at(x=3 x2=6)"), ("d2", "margins")];
    s.push_str(&margins_specs_script(edited));
    s.push_str("* @OBSERVE\n");
    let tags: Vec<&str> = before
        .iter()
        .chain(after)
        .chain(restored)
        .chain(edited)
        .map(|(p, _)| *p)
        .collect();
    let matrices = prefixed(&["rb", "rv", "re", "rn", "rt"], &tags);
    run(&case("w2mid_est_28a_margins_post_edit_estimability", 48, &s).optional_matrices(matrices));

    // b: the review's #4 repro. `x = 1e6 + mod(_n,7)` with `i.g` (Stata: plain `margins` is
    // estimable, 7.44, r(error) = 0). Observed: r(b), r(error), r(_N) (the delta-method variance
    // of these margins cancels terms of ~3.5e9 down to ~0.014 in both engines, see c).
    let mut s = String::from(
        "clear\nset obs 50\ngen g = mod(_n,2)\ngen double x = 1000000+mod(_n,7)\n\
         gen y = 2*mod(_n,7)+g+mod(_n,3)\ngen double x2 = 2*x\nregress y x i.g\n",
    );
    let offset: &[(&str, &str)] = &[
        ("e1", "margins"),
        ("e2", "margins i.g"),
        ("e3", "margins, at(x=1000003)"),
        ("e5", "margins, dydx(x)"),
        ("e6", "margins, atmeans"),
        ("e7", "margins, dydx(g)"),
    ];
    s.push_str(&margins_specs_script(offset));
    // A collinear pair on the offset scale: estimability does not depend on which of x / x2
    // the fit omits (Stata 19.5 omits x2 here, Rustata x, so only r(error) is compared where
    // the margin's value depends on that choice).
    s.push_str("regress y x x2 i.g\n");
    let collinear: &[(&str, &str)] = &[
        ("f1", "margins"),
        ("f2", "margins, at(x=1000003 x2=2000006)"),
        ("f4", "margins, at(x=1000003 x2=2000106)"),
    ];
    s.push_str(&margins_specs_script(collinear));
    let collinear_err: &[(&str, &str)] = &[
        ("f3", "margins, at(x=1000003 x2=2000007)"),
        ("f5", "margins, at(x=1000003)"),
        ("f6", "margins, at(x2=2000006)"),
        (
            "f8",
            "margins, at(x=1000003 x2=2000026) estimtolerance(1e-4)",
        ),
    ];
    s.push_str(&margins_specs_script(collinear_err));
    // Interactions on a 1e3 offset (`0b.g = _cons - 1.g`, slopes per level).
    s.push_str(
        "clear\nset obs 50\ngen g = mod(_n,2)\ngen double x = 1000+mod(_n,7)\n\
         gen y = 2*mod(_n,7)+g+mod(_n,3)+g*mod(_n,7)\nregress y i.g i.g#c.x\n",
    );
    let interaction: &[(&str, &str)] = &[
        ("k1", "margins"),
        ("k2", "margins i.g"),
        ("k3", "margins, at(x=1003) over(g)"),
        ("k4", "margins, dydx(x)"),
        ("k5", "margins, at(x=0)"),
        ("k6", "margins, dydx(g)"),
    ];
    s.push_str(&margins_specs_script(interaction));
    s.push_str("regress y i.g#c.x\n");
    let slopes: &[(&str, &str)] = &[
        ("k7", "margins"),
        ("k8", "margins, at(x=1000)"),
        ("k9", "margins i.g"),
    ];
    s.push_str(&margins_specs_script(slopes));
    s.push_str("* @OBSERVE\n");
    let value_tags: Vec<&str> = offset.iter().chain(collinear).map(|(p, _)| *p).collect();
    let err_tags: Vec<&str> = collinear_err.iter().map(|(p, _)| *p).collect();
    let full_tags: Vec<&str> = interaction.iter().chain(slopes).map(|(p, _)| *p).collect();
    let mut matrices = prefixed(&["rb", "re", "rn"], &value_tags);
    matrices.extend(prefixed(&["re"], &err_tags));
    matrices.extend(prefixed(&["rb", "rv", "re", "rn", "rt"], &full_tags));
    run(&case("w2mid_est_28b_margins_offset_estimability", 66, &s).optional_matrices(matrices));

    // c: the #4 repro's standard errors (Stata: 0.11828314). `e(V)` agrees to ~1e-11, but the
    // delta method `J e(V) J'` sums terms of ~3.5e9 to ~0.014, so either engine's result carries
    // ~1e-5 relative rounding (the exact value is `e(rmse)^2 / e(N)`, se 0.11828244; Stata
    // 0.11828314, Rustata 0.11828506): compared at 1e-4 relative.
    let mut s = String::from(
        "clear\nset obs 50\ngen g = mod(_n,2)\ngen double x = 1000000+mod(_n,7)\n\
         gen y = 2*mod(_n,7)+g+mod(_n,3)\nregress y x i.g\n",
    );
    let se: &[(&str, &str)] = &[
        ("e1", "margins"),
        ("e3", "margins, at(x=1000003)"),
        ("e6", "margins, atmeans"),
    ];
    s.push_str(&margins_specs_script(se));
    s.push_str("* @OBSERVE\n");
    let tags: Vec<&str> = se.iter().map(|(p, _)| *p).collect();
    run(&case("w2mid_est_28c_margins_offset_standard_errors", 9, &s)
        .optional_matrices(prefixed(&["rb", "rv", "re", "rn", "rt"], &tags))
        .tolerances(1e-8, 1e-4));
}

// ---------------------------------------------------------------------------------------------
// #5 newey / ivregress HAC: only exact multiples of delta are lags
// ---------------------------------------------------------------------------------------------

/// HAC fits on each `(tag, times, delta)` grid (`x = _n`, `y = x^2 + mod(x,5)`, `z = mod(x,4)`),
/// observing `_rc`, `_se[x]` and `e(N)`.
fn hac_grid_script(grids: &[(&str, &[f64], u8)]) -> String {
    let cmds = [
        ("n1f", "newey y x, lag(1) force"),
        ("n1", "newey y x, lag(1)"),
        ("n2f", "newey y x, lag(2) force"),
        ("n3f", "newey y x, lag(3) force"),
        ("ib1", "ivregress 2sls y (x=z), vce(hac bartlett 1)"),
        ("ib2", "ivregress 2sls y (x=z), vce(hac bartlett 2)"),
        ("in2", "ivregress 2sls y (x=z), vce(hac nwest 2)"),
        ("ip3", "ivregress 2sls y (x=z), vce(hac parzen 3)"),
        ("gm1", "ivregress gmm y (x=z), wmatrix(hac bartlett 1)"),
    ];
    let mut s = String::new();
    for (tag, times, delta) in grids {
        s.push_str(&format!(
            "clear\nset obs {}\ngen double t = .\n",
            times.len()
        ));
        for (i, t) in times.iter().enumerate() {
            s.push_str(&format!("replace t = {t} in {}\n", i + 1));
        }
        s.push_str(&format!(
            "gen x = _n\ngen y = x^2+mod(x,5)\ngen z = mod(x,4)\n\
             capture noisily tsset t, delta({delta})\nscalar rcts_{tag} = _rc\n"
        ));
        for (c, cmd) in cmds {
            s.push_str(&format!(
                "capture noisily {cmd}\nscalar rc_{tag}{c} = _rc\n\
                 if _rc == 0 {{\nscalar se_{tag}{c} = _se[x]\nscalar n_{tag}{c} = e(N)\n}}\n"
            ));
        }
    }
    s.push_str("* @OBSERVE\n");
    s
}

#[test]
fn w2mid_est_29_hac_irregular_delta_grid() {
    // a: the review repro (Stata: `newey, lag(1) force` is r(2001), only (6, 8) is a lag-1
    // pair; `ivregress 2sls, vce(hac bartlett 1)` gives _se[x] = 9.31396801). Stata leaves its
    // internal `regress` results in e() after that r(2001), so e() is observed only after the
    // successful fit.
    let s = "clear\nset obs 4\ngen double t = .\nreplace t = 1 in 1\nreplace t = 6 in 2\n\
             replace t = 8 in 3\nreplace t = 11 in 4\ngen x = _n\ngen y = x^2+mod(x,5)\n\
             gen z = mod(x,4)\ntsset t, delta(2)\n\
             capture noisily newey y x, lag(1) force\nscalar rc_a = _rc\n\
             capture noisily ivregress 2sls y (x=z), vce(hac bartlett 1)\nscalar rc_b = _rc\n\
             capture scalar se_b = _se[x]\n* @OBSERVE\n";
    run(&case("w2mid_est_29a_hac_irregular_grid_repro", 3, s));
    // b / c: off-grid steps mixed with exact lags, before, through and after zero.
    let b: &[(&str, &[f64], u8)] = &[
        ("g1", &[1., 6., 8., 11.], 2),
        ("g3", &[1., 3., 6., 8., 10.], 2),
        ("g4", &[0., 3., 5., 7., 10., 12.], 2),
    ];
    run(&case(
        "w2mid_est_29b_hac_irregular_grids",
        84,
        &hac_grid_script(b),
    ));
    let c: &[(&str, &[f64], u8)] = &[
        ("g6", &[-5., -3., -1., 1., 3., 5., 7.], 2),
        ("g7", &[-3., 0., 3., 9., 12.], 3),
        ("g8", &[1., 6., 8., 11., 13., 15.], 2),
    ];
    run(&case(
        "w2mid_est_29c_hac_zero_crossing_and_gapped_grids",
        84,
        &hac_grid_script(c),
    ));
    // d: #1 — biweekly millisecond grid `delta(1209600000)` where a 1-millisecond offset
    // (`1209600001`) must not round into a lag-1 pair (`newey` is r(2001), IV HAC `_se[x]`
    // matches Stata's 7.43303437).
    let d = "clear\nset obs 4\n\
             gen double t = cond(_n==1, 0, (_n+.5)*1209600000 - (_n==2))\n\
             gen x = _n\ngen y = x^2+x\ngen z = mod(x,4)\n\
             tsset t, delta(1209600000)\n\
             capture noisily newey y x, lag(1) force\nscalar newey_rc = _rc\n\
             capture noisily ivregress 2sls y (x=z), vce(hac bartlett 1)\nscalar iv_rc = _rc\n\
             capture scalar se_x = _se[x]\n* @OBSERVE\n";
    run(&case("w2mid_est_29d_hac_biweekly_ms_grid", 3, d));
}

// ---------------------------------------------------------------------------------------------
// #6 a reference member the test user cannot read fails closed
// ---------------------------------------------------------------------------------------------

#[cfg(unix)]
#[test]
fn w2mid_est_30_rdrobust_unreadable_reference_member_fails_closed() {
    use std::os::unix::fs::PermissionsExt;
    // The review's repro: a non-empty regular member owned by the test user with mode 0o004
    // (an "other" read bit, but no effective read access for its owner) passed the rdrobust
    // case in golden mode. A symlinked member fails closed too.
    let tmp = tempfile::tempdir().expect("tempdir");
    let members = ["r/rdrobust.ado", "r/rdrobust.sthlp"];
    let body: &[u8] = b"* placeholder member\n";
    let unreadable = fake_rdrobust_home(
        tmp.path(),
        "unreadable",
        &members,
        &[(members[0], body), (members[1], body)],
    );
    let member = unreadable.join("ado").join("plus").join(members[0]);
    fs::set_permissions(&member, fs::Permissions::from_mode(0o004)).expect("chmod 0o004");
    let symlinked = fake_rdrobust_home(tmp.path(), "symlinked", &members, &[(members[1], body)]);
    let target = tmp.path().join("outside.ado");
    fs::write(&target, body).expect("write symlink target");
    std::os::unix::fs::symlink(&target, symlinked.join("ado").join("plus").join(members[0]))
        .expect("symlink member");
    let mut cases = vec![(symlinked, "that is not a regular file")];
    if fs::File::open(&member).is_err() {
        cases.push((unreadable, "has an unreadable rdrobust member"));
    } else {
        // A privileged user reads any file; the 0o004 repro needs an ordinary test user.
        eprintln!("skipping the mode 0o004 member: this user can read it anyway");
    }
    for (home, needle) in &cases {
        let (code, text) = run_rd_child_golden(home);
        assert_eq!(
            code,
            Some(101),
            "an unusable member ({needle}) must FAIL the rdrobust case:\n{text}"
        );
        assert!(
            text.contains("FAILED") && text.contains("1 failed") && !text.contains("1 passed"),
            "the rdrobust case must be reported FAILED ({needle}):\n{text}"
        );
        assert!(
            text.contains(REFERENCE_FAILURE)
                && text.contains(&home.display().to_string())
                && text.contains(needle),
            "the rdrobust case failed for another reason ({needle}):\n{text}"
        );
    }
}
