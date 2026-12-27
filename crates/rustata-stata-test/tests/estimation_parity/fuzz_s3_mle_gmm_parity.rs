//! Surface-3 Nonlinear/MLE, Discrete, PPMLHDFE & IV-GMM parity tests against live
//! StataNow/SE 19.5 (`tests/differential/golden/fuzz_s3_*.run.json`).
//!
//! Covers all 5 Surface-3 P1 root-cause classes:
//! - **S3-P1-1:** `mlogit ..., noconstant` (`e(chi2type) = "Wald"`, Wald `e(chi2)`/`e(df_m)`/`e(p)`,
//!   omitted `e(ll_0)`/`e(r2_p)`, weights, VCEs, `if`/`in`, collinearity, factors, `nocons`/`nocon`,
//!   `mlogit y, noconstant` -> `rc = 102`).
//! - **S3-P1-2:** `logit`/`probit` IEEE 754 `float32` separation screening vs collinearity drop
//!   (shifted `1e8 + u` omitted as code 4 rather than `rc = 2000`, `f32` ties-to-even boundaries,
//!   quasi-complete continuous codes `1`/`2`/`3`, factor base-level separation, `e(rules)` ordering
//!   and `bn.` rowname canonicalization).
//! - **S3-P1-3:**
//!   - `logit`/`probit` `offset(varname)` (`off()` min 3 chars, missing exclusion, `e(offset)`,
//!     Wald `e(chi2)`, omitted `e(ll_0)`/`e(r2_p)`, weights, VCEs, `noconstant`, constant-only).
//!   - `logit`/`probit` `asis` (exact option name, quasi-complete & complete separation returning
//!     `rc = 0` with flat-Hessian zeroing, `N_cdf`/`N_cds` thresholds and `[fw]` counts,
//!     high-precision `probit` Cody `erfc`/`ln_cdf` and weighted precision).
//!   - `ppmlhdfe` `offset(varname)` / `exposure(varname)` (`off()`/`exp()` min 3 chars, `e(offset)`,
//!     `exposure <= 0` -> `rc = 459`, mutual exclusion -> `rc = 198`, 1-way/2-way FE, clusters,
//!     weights, ReLU separation, `d()` FE sum).
//! - **S3-P1-4:** `mlogit` `b(#)`..`baseoutcome(#)` abbreviation rules (`1+` chars with parens,
//!   empty `b()`, bare `base`/`baselevels` display option, negative/zero/fractional outcomes,
//!   error parity on `b`, `b(99)`, `b(label)`, `b(#2)`).
//! - **S3-P1-5:** `ivregress` (`2sls`, `liml`, `gmm`) `e(F)`/`e(chi2)`/`e(df_m)`/`e(df_r)`/`e(r2)`
//!   presence under `small` x `noconstant` x `vce()` x `wmatrix()`, GMM `wmatrix(unadjusted)`
//!   centered residual variance under `noconstant`, HAC weight/singularity error parity.

use rustata_stata_test::{DiffCase, GoldenStore, run_workflow_from_env};

use crate::common::{counted, script_scalars};

fn prefixed(prefixes: &[&str], tags: &[&str]) -> Vec<String> {
    prefixes
        .iter()
        .flat_map(|pre| tags.iter().map(move |t| format!("{pre}_{t}")))
        .collect()
}

/// `count` is the number of scalars `script` defines.
#[track_caller]
fn run_wf_tol(
    case_id: &str,
    count: usize,
    script: &str,
    opt_mats: Vec<String>,
    addons: &[&str],
    atol: f64,
    rtol: f64,
) {
    let mut case = DiffCase::workflow(case_id, script)
        .optional_scalars(counted(count, script_scalars(script)))
        .optional_matrices(opt_mats)
        .tolerances(atol, rtol);
    if !addons.is_empty() {
        case = case.require_addons(addons.iter().copied());
    }
    run_workflow_from_env(&case, &GoldenStore::workspace_default())
        .unwrap_or_else(|e| panic!("parity failed for {case_id}: {e:?}"));
}

#[track_caller]
fn run_wf(case_id: &str, count: usize, script: &str, opt_mats: Vec<String>, addons: &[&str]) {
    run_wf_tol(case_id, count, script, opt_mats, addons, 1e-7, 1e-6);
}

// ---------------------------------------------------------------------------------------------
// mlogit, noconstant
// ---------------------------------------------------------------------------------------------

const MLOGIT_DATA: &str = r#"
clear all
set obs 150
gen int id = _n
gen byte y = 1 + mod(_n - 1, 3)
gen double x1 = mod(7 * _n, 11) * 0.25 - 1.25 + 0.1 * sin(_n)
gen double x2 = mod(5 * _n, 13) * 0.2 - 1.2 + 0.15 * cos(_n / 2)
gen double x3 = sin(_n / 5) - 0.3 * cos(_n / 3)
gen double xdup = 2 * x1
gen double c5 = 5
gen byte g = 1 + mod(floor((_n - 1) / 3), 3)
gen byte cl = 1 + mod(_n - 1, 12)
gen byte cl2 = 1 + mod(_n - 1, 2)
gen int fw = 1 + mod(_n, 4)
gen double pw = 0.5 + 0.35 * mod(_n, 5)
gen double iw = 0.8 + 0.25 * mod(_n, 4)
gen int yn = cond(y == 1, -2, cond(y == 2, 0, 7))
gen double yf = cond(y == 1, 1.5, cond(y == 2, 2.5, 4.25))
gen byte ylbl = y
label define ylbl_def 1 Low 2 Middle 3 High
label values ylbl ylbl_def
"#;

#[test]
fn fuzz_s3_p1_1_mlogit_noconstant() {
    let specs: &[(&str, &str)] = &[
        ("nc_oim", "mlogit y x1 x2, noconstant"),
        ("c_oim", "mlogit y x1 x2"),
        ("nc_rob", "mlogit y x1 x2, noconstant vce(robust)"),
        ("nc_cl", "mlogit y x1 x2, noconstant vce(cluster cl)"),
        ("nc_cl2", "mlogit y x1 x2, noconstant vce(cluster cl2)"),
        ("nc_fw", "mlogit y x1 x2 [fw=fw], noconstant"),
        ("nc_fw_r", "mlogit y x1 x2 [fw=fw], noconstant vce(robust)"),
        ("nc_pw", "mlogit y x1 x2 [pw=pw], noconstant"),
        (
            "nc_pw_cl",
            "mlogit y x1 x2 [pw=pw], noconstant vce(cluster cl)",
        ),
        ("nc_iw", "mlogit y x1 x2 [iw=iw], noconstant"),
        ("nc_iw_r", "mlogit y x1 x2 [iw=iw], noconstant vce(robust)"),
        ("nc_b1", "mlogit y x1 x2, noconstant b(1)"),
        ("nc_b3", "mlogit y x1 x2, noconstant b(3)"),
        ("nc_if", "mlogit y x1 x2 if _n <= 105, noconstant"),
        ("nc_in", "mlogit y x1 x2 in 15/130, noconstant b(2)"),
        ("nc_col", "mlogit y x1 xdup x2, noconstant"),
        ("nc_c5", "mlogit y x1 c5 x2, noconstant"),
        ("nc_fac", "mlogit y x1 i.g, noconstant"),
        ("nc_abbr6", "mlogit y x1 x2, nocons"),
        ("err_abbr5", "mlogit y x1 x2, nocon"),
        ("err_only_y", "mlogit y, noconstant"),
    ];
    let mut s = String::from(MLOGIT_DATA);
    for (t, cmd) in specs {
        s.push_str(&format!(
            "capture {cmd}\n\
             scalar rc_{t} = _rc\n\
             if _rc == 0 {{\n\
             matrix m_{t} = (e(N), e(ll), e(ll_0), e(r2_p), e(chi2), e(df_m), e(p), e(rank), e(noconstant))\n\
             scalar meta_{t} = \"`e(chi2type)'|`e(crittype)'|`e(vce)'\"\n\
             matrix b_{t} = e(b)\n\
             matrix v_{t} = e(V)\n\
             }}\n"
        ));
    }
    s.push_str("* @OBSERVE\n");
    let tags: Vec<&str> = specs.iter().map(|(t, _)| *t).collect();
    run_wf(
        "fuzz_s3_p1_1_mlogit_noconstant",
        42,
        &s,
        prefixed(&["m", "b", "v"], &tags),
        &[],
    );
}

// ---------------------------------------------------------------------------------------------
// mlogit baseoutcome() / b(#) abbreviation & validation
// ---------------------------------------------------------------------------------------------

#[test]
fn fuzz_s3_p1_4_mlogit_baseoutcome_abbrev() {
    let specs: &[(&str, &str)] = &[
        ("b1", "mlogit y x1 x2, b(1)"),
        ("b2", "mlogit y x1 x2, b(2)"),
        ("b3", "mlogit y x1 x2, b(3)"),
        ("ba1", "mlogit y x1 x2, ba(1)"),
        ("bas2", "mlogit y x1 x2, bas(2)"),
        ("base3", "mlogit y x1 x2, base(3)"),
        ("baseo1", "mlogit y x1 x2, baseo(1)"),
        ("baseout2", "mlogit y x1 x2, baseout(2)"),
        ("baseoutcome3", "mlogit y x1 x2, baseoutcome(3)"),
        ("b_empty", "mlogit y x1 x2, b()"),
        ("base_noarg", "mlogit y x1 x2, base"),
        ("baselevels", "mlogit y x1 x2, baselevels b(2)"),
        ("yn_neg", "mlogit yn x1 x2, b(-2)"),
        ("yn_zero", "mlogit yn x1 x2, b(0) noconstant"),
        ("yf_15", "mlogit yf x1 x2, b(1.5)"),
        ("yf_25_nc", "mlogit yf x1 x2, b(2.5) noconstant"),
        ("lbl_b2", "mlogit ylbl x1 x2, b(2) noconstant"),
        ("err_b_noarg", "mlogit y x1 x2, b"),
        ("err_b99", "mlogit y x1 x2, b(99)"),
        ("err_lbl", "mlogit ylbl x1 x2, b(Low)"),
        ("err_hash", "mlogit ylbl x1 x2, b(#2)"),
    ];
    let mut s = String::from(MLOGIT_DATA);
    for (t, cmd) in specs {
        s.push_str(&format!(
            "capture {cmd}\n\
             scalar rc_{t} = _rc\n\
             if _rc == 0 {{\n\
             matrix m_{t} = (e(baseout), e(ibaseout), e(ll), e(chi2))\n\
             scalar meta_{t} = \"`e(chi2type)'\"\n\
             matrix b_{t} = e(b)\n\
             matrix v_{t} = e(V)\n\
             }}\n"
        ));
    }
    s.push_str("* @OBSERVE\n");
    let tags: Vec<&str> = specs.iter().map(|(t, _)| *t).collect();
    run_wf(
        "fuzz_s3_p1_4_mlogit_baseoutcome_abbrev",
        42,
        &s,
        prefixed(&["m", "b", "v"], &tags),
        &[],
    );
}

// ---------------------------------------------------------------------------------------------
// logit & probit float32 separation vs collinearity & e(rules)
// ---------------------------------------------------------------------------------------------

const BIN_SEP_DATA: &str = r#"
clear all
set obs 120
gen double u = mod(37 * _n + 11, 119) / 119
gen double x2 = mod(7 * _n, 11) * 0.25 - 1.2 + 0.1 * sin(_n)
gen double x2_dup = 2 * x2
gen double c0 = 0
gen double c5 = 5
gen byte g = 1 + mod(_n - 1, 5)
gen byte sub = (_n <= 65)
gen byte zsep = (g == 5)
gen byte yb_u = (u > 0.5)
replace yb_u = 1 if g == 5
gen byte yb_pure = (u > 0.5)
gen byte yb_mix = (0.7 * x2 + sin(_n * 1.3) > 0)
gen byte yb_mix_z = yb_mix
replace yb_mix_z = 1 if zsep == 1
gen byte yb_base = yb_mix
replace yb_base = 1 if g == 1
gen byte yb_both = yb_mix
replace yb_both = 1 if zsep == 1
replace yb_both = 0 if g == 4 & zsep == 0
gen double xd_1e6 = 1e6 + u
gen double xd_3e6 = 3e6 + u
gen double xd_1e7 = 1e7 + u
gen double xd_3e7 = 3e7 + u
gen double xd_1e8 = 1e8 + u
gen float  xf_3e6 = 3e6 + u
gen float  xf_1e8 = 1e8 + u
gen double bf_a2 = cond(yb_pure == 0, 1e8, 1e8 + 4.0)
gen double bf_a3 = cond(yb_pure == 0, 1e8, 1e8 + 4.0001)
gen double bf_a4 = cond(yb_pure == 0, 1e8 + 8, 1e8 + 11.9999)
gen double bf_a5 = cond(yb_pure == 0, 1e8 + 8, 1e8 + 12.0)
gen double bf_u1 = cond(yb_pure == 0, 1.0, 1.0 + 5e-8)
gen double bf_u2 = cond(yb_pure == 0, 1.0, 1.0 + 7e-8)
gen double xq = cond(_n <= 30, _n, cond(_n <= 90, 50, _n))
gen byte y_q2 = cond(xq < 50, 0, cond(xq > 50, 1, yb_mix))
gen byte y_q3 = cond(xq < 50, 1, cond(xq > 50, 0, yb_mix))
gen double xq_lo = cond(_n <= 60, 15, _n)
gen byte y_q1_hi1 = cond(xq_lo > 15, 1, yb_mix)
gen byte y_q1_hi0 = cond(xq_lo > 15, 0, yb_mix)
gen byte cl = 1 + mod(_n - 1, 10)
gen int fw = 1 + mod(_n, 3)
gen double pw = 0.5 + 0.3 * mod(_n, 5)
"#;

#[test]
fn fuzz_s3_p1_2_binary_sep_collin_rules() {
    let specs: &[(&str, &str)] = &[
        // Shifted 1e8 + u repro (collinear code 4, rc=0) vs smaller shifts (3e6 quasi/sep, 1e6 rc=2000)
        ("l_1e8_sub", "logit yb_u xd_1e8 x2 i.g if sub == 1"),
        ("p_1e8_sub", "probit yb_u xd_1e8 x2 i.g if sub == 1"),
        ("l_f1e8_sub", "logit yb_u xf_1e8 x2 i.g if sub == 1"),
        ("p_f1e8_sub", "probit yb_u xf_1e8 x2 i.g if sub == 1"),
        ("l_3e6_sub", "logit yb_u xd_3e6 x2 i.g if sub == 1"),
        ("p_3e6_sub", "probit yb_u xd_3e6 x2 i.g if sub == 1"),
        ("l_f3e6_sub", "logit yb_u xf_3e6 x2 i.g if sub == 1"),
        ("l_1e6_sub", "logit yb_u xd_1e6 x2 i.g if sub == 1"),
        ("l_1e7_pure", "logit yb_pure xd_1e7 x2"),
        ("l_3e7_pure", "logit yb_pure xd_3e7 x2"),
        // IEEE 754 float32 ties-to-even boundaries
        ("l_bfa2", "logit yb_pure bf_a2 x2"),
        ("l_bfa3", "logit yb_pure bf_a3 x2"),
        ("p_bfa4", "probit yb_pure bf_a4 x2"),
        ("p_bfa5", "probit yb_pure bf_a5 x2"),
        ("l_bfu1", "logit yb_pure bf_u1 x2"),
        ("l_bfu2", "logit yb_pure bf_u2 x2"),
        // Quasi-complete continuous rules (codes 1, 2, 3)
        ("l_q2", "logit y_q2 xq x2"),
        ("p_q2", "probit y_q2 xq x2"),
        ("l_q3", "logit y_q3 xq x2"),
        ("p_q3", "probit y_q3 xq x2"),
        ("l_q1h1", "logit y_q1_hi1 xq_lo x2"),
        ("p_q1h0", "probit y_q1_hi0 xq_lo x2"),
        // Ordering between separation & collinearity + factor base + bn. canonicalization
        ("l_ord_xz", "logit yb_mix_z xd_1e8 zsep x2"),
        ("l_ord_zx", "logit yb_mix_z zsep xd_1e8 x2"),
        ("p_ord_xz", "probit yb_mix_z xd_1e8 zsep x2"),
        ("p_ord_zx", "probit yb_mix_z zsep xd_1e8 x2"),
        ("l_base", "logit yb_base x2 i.g"),
        ("p_base", "probit yb_base x2 i.g"),
        ("l_both_gz", "logit yb_both xd_1e8 i.g zsep x2"),
        ("p_both_zg", "probit yb_both xd_1e8 zsep i.g x2"),
        ("l_fw_sep", "logit yb_mix_z xd_1e8 zsep x2 [fw=fw]"),
        (
            "p_cl_sep",
            "probit yb_mix_z xd_1e8 zsep x2, vce(cluster cl)",
        ),
    ];
    let mut s = String::from(BIN_SEP_DATA);
    for (t, cmd) in specs {
        s.push_str(&format!(
            "capture {cmd}\n\
             scalar rc_{t} = _rc\n\
             if _rc == 0 {{\n\
             matrix m_{t} = (e(N), e(rank), e(ll), e(chi2))\n\
             matrix b_{t} = e(b)\n\
             matrix v_{t} = e(V)\n\
             matrix ru_{t} = e(rules)\n\
             local cn : colnames e(b)\n\
             local rn : rownames ru_{t}\n\
             scalar meta_{t} = \"`cn'||`rn'\"\n\
             }}\n"
        ));
    }
    s.push_str("* @OBSERVE\n");
    let tags: Vec<&str> = specs.iter().map(|(t, _)| *t).collect();
    run_wf(
        "fuzz_s3_p1_2_binary_sep_collin_rules",
        64,
        &s,
        prefixed(&["m", "b", "v", "ru"], &tags),
        &[],
    );
}

// ---------------------------------------------------------------------------------------------
// S3-P1-3a & S3-P1-3b: logit & probit offset(), asis, and weighted precision
// ---------------------------------------------------------------------------------------------

const BIN_OFF_ASIS_DATA: &str = r#"
clear all
set obs 100
gen double x1 = mod(7 * _n, 11) * 0.25 - 1.2 + 0.1 * sin(_n)
gen double x2 = mod(5 * _n, 13) * 0.2 - 1.1 + 0.15 * cos(_n / 2)
gen double xdup = -1.5 * x1
gen double xbig = 1e8 + mod(_n, 7) * 0.1
gen double off = 0.55 * sin(_n / 3) - 0.25 * cos(_n / 5)
gen double off_miss = off
replace off_miss = . in 1/7
gen double off_big = off + 3.5
gen byte g = 1 + mod(_n - 1, 4)
gen byte cl = 1 + mod(_n - 1, 10)
gen int fw = 1 + mod(_n, 4)
gen double pw = 0.4 + 0.35 * mod(_n, 5)
gen double iw = 0.6 + 0.3 * mod(_n, 4)
gen double lin = 0.2 + 0.9 * x1 - 0.6 * x2 + 0.3 * (g == 2) + off + 0.8 * sin(_n * 1.7)
gen byte y = (lin > 0)
gen byte d1 = (_n <= 10)
gen byte d2 = (_n >= 91)
gen byte yq1 = y
replace yq1 = 1 if d1 == 1
gen byte yq2 = yq1
replace yq2 = 0 if d2 == 1
gen byte yq_g = y
replace yq_g = 1 if g == 4
gen byte ycomp_c = (x1 > 0)
gen byte ycomp_d = d1
"#;

#[test]
fn fuzz_s3_p1_3a_binary_offset() {
    let specs: &[(&str, &str)] = &[
        ("l_oim", "logit y x1 x2, offset(off)"),
        ("p_oim", "probit y x1 x2, offset(off)"),
        ("l_abbr3", "logit y x1 x2, off(off)"),
        ("p_abbr3", "probit y x1 x2, off(off)"),
        ("l_err2", "logit y x1 x2, of(off)"),
        ("p_err2", "probit y x1 x2, of(off)"),
        ("l_rob", "logit y x1 x2, offset(off) vce(robust)"),
        ("p_rob", "probit y x1 x2, offset(off) vce(robust)"),
        ("l_cl", "logit y x1 x2, offset(off) vce(cluster cl)"),
        ("p_cl", "probit y x1 x2, offset(off) vce(cluster cl)"),
        ("l_nc", "logit y x1 x2, offset(off) noconstant"),
        ("p_nc", "probit y x1 x2, offset(off) noconstant"),
        (
            "l_nc_r",
            "logit y x1 x2, offset(off) noconstant vce(robust)",
        ),
        (
            "p_nc_cl",
            "probit y x1 x2, offset(off) noconstant vce(cluster cl)",
        ),
        ("l_fw", "logit y x1 x2 [fw=fw], offset(off)"),
        ("p_fw", "probit y x1 x2 [fw=fw], offset(off)"),
        ("l_pw", "logit y x1 x2 [pw=pw], offset(off)"),
        ("p_pw", "probit y x1 x2 [pw=pw], offset(off)"),
        ("l_iw_o", "logit y x1 x2 [iw=iw], offset(off)"),
        ("p_iw_o", "probit y x1 x2 [iw=iw], offset(off)"),
        ("p_iw_r", "probit y x1 x2 [iw=iw], offset(off) vce(robust)"),
        (
            "p_iw_cl",
            "probit y x1 x2 [iw=iw], offset(off) vce(cluster cl)",
        ),
        ("l_miss", "logit y x1 x2, offset(off_miss)"),
        ("p_miss", "probit y x1 x2, offset(off_miss)"),
        ("l_big", "logit y x1 x2, offset(off_big)"),
        ("p_big", "probit y x1 x2, offset(off_big)"),
        ("l_fac", "logit y x1 i.g, offset(off)"),
        ("p_sep", "probit yq1 d1 x1 x2, offset(off)"),
        ("l_cons", "logit y, offset(off)"),
        ("p_cons", "probit y, offset(off)"),
    ];
    let mut s = String::from(BIN_OFF_ASIS_DATA);
    for (t, cmd) in specs {
        s.push_str(&format!(
            "capture {cmd}\n\
             scalar rc_{t} = _rc\n\
             if _rc == 0 {{\n\
             matrix m_{t} = (e(N), e(rank), e(df_m), e(ll), e(ll_0), e(r2_p), e(chi2), e(p), e(N_cdf), e(N_cds))\n\
             scalar meta_{t} = \"`e(offset)'|`e(chi2type)'|`e(crittype)'\"\n\
             matrix b_{t} = e(b)\n\
             matrix v_{t} = e(V)\n\
             }}\n"
        ));
    }
    s.push_str("* @OBSERVE\n");
    let tags: Vec<&str> = specs.iter().map(|(t, _)| *t).collect();
    run_wf(
        "fuzz_s3_p1_3a_binary_offset",
        60,
        &s,
        prefixed(&["m", "b", "v"], &tags),
        &[],
    );
}

#[test]
fn fuzz_s3_p1_3b_binary_asis_and_precision() {
    let specs: &[(&str, &str, bool)] = &[
        // (tag, cmd, complete_separation_skip_b)
        ("l_clean", "logit y x1 x2, asis", false),
        ("p_clean", "probit y x1 x2, asis", false),
        ("l_err_asi", "logit y d1 x1 x2, asi", false),
        ("p_err_asi", "probit y d1 x1 x2, asi", false),
        ("l_q1_oim", "logit yq1 d1 x1 x2, asis", false),
        ("p_q1_oim", "probit yq1 d1 x1 x2, asis", false),
        ("l_q1_rob", "logit yq1 d1 x1 x2, asis vce(robust)", false),
        ("p_q1_rob", "probit yq1 d1 x1 x2, asis vce(robust)", false),
        ("l_q1_cl", "logit yq1 d1 x1 x2, asis vce(cluster cl)", false),
        (
            "p_q1_cl",
            "probit yq1 d1 x1 x2, asis vce(cluster cl)",
            false,
        ),
        ("l_q1_fw", "logit yq1 d1 x1 x2 [fw=fw], asis", false),
        ("p_q1_fw", "probit yq1 d1 x1 x2 [fw=fw], asis", false),
        ("l_q1_pw", "logit yq1 d1 x1 x2 [pw=pw], asis", false),
        ("p_q1_pw", "probit yq1 d1 x1 x2 [pw=pw], asis", false),
        ("l_q1_nc", "logit yq1 d1 x1 x2, asis noconstant", false),
        ("p_q1_nc", "probit yq1 d1 x1 x2, asis noconstant", false),
        ("l_q1_off", "logit yq1 d1 x1 x2, asis offset(off)", false),
        ("p_q1_off", "probit yq1 d1 x1 x2, asis offset(off)", false),
        ("l_q2", "logit yq2 d1 d2 x1 x2, asis", false),
        ("p_q2", "probit yq2 d1 d2 x1 x2, asis", false),
        ("l_qg", "logit yq_g x1 x2 i.g, asis", false),
        ("p_qg", "probit yq_g x1 x2 i.g, asis", false),
        ("l_collin", "logit yq1 xbig x1 xdup d1, asis", false),
        ("p_collin", "probit yq1 xbig x1 xdup d1, asis", false),
        // Complete separation under asis -> rc=0, ll=0, rank=0, V=0 (not rc=430)
        ("l_comp_c", "logit ycomp_c x1 x2, asis", true),
        ("p_comp_c", "probit ycomp_c x1 x2, asis", true),
        ("l_comp_cr", "logit ycomp_c x1 x2, asis vce(robust)", true),
        ("p_comp_d", "probit ycomp_d d1 x1, asis", true),
        // Weighted precision checks
        ("l_wt_fw", "logit y x1 x2 [fw=fw]", false),
        ("p_wt_fw", "probit y x1 x2 [fw=fw]", false),
        ("l_wt_pw", "logit y x1 x2 [pw=pw]", false),
        ("p_wt_iw", "probit y x1 x2 [iw=iw], vce(cluster cl)", false),
    ];
    let mut s = String::from(BIN_OFF_ASIS_DATA);
    let mut opt_mats = Vec::new();
    for (t, cmd, skip_b) in specs {
        opt_mats.push(format!("m_{t}"));
        let save_b = if *skip_b {
            String::new()
        } else {
            opt_mats.push(format!("b_{t}"));
            format!("matrix b_{t} = e(b)\n")
        };
        opt_mats.push(format!("v_{t}"));
        s.push_str(&format!(
            "capture {cmd}\n\
             scalar rc_{t} = _rc\n\
             if _rc == 0 {{\n\
             matrix m_{t} = (e(N), e(rank), e(converged), e(ll), e(chi2), e(p), e(N_cdf), e(N_cds))\n\
             {save_b}\
             matrix v_{t} = e(V)\n\
             }}\n"
        ));
    }
    s.push_str("* @OBSERVE\n");
    run_wf(
        "fuzz_s3_p1_3b_binary_asis_and_precision",
        32,
        &s,
        opt_mats,
        &[],
    );
}

// ---------------------------------------------------------------------------------------------
// S3-P1-3c: ppmlhdfe offset() and exposure()
// ---------------------------------------------------------------------------------------------

const PPML_DATA: &str = r#"
clear all
set obs 140
gen int id = 1 + mod(_n - 1, 14)
gen int yr = 1 + floor((_n - 1) / 14)
gen byte sec = 1 + mod(_n - 1, 4)
gen byte cl = 1 + mod(id, 7)
gen double x1 = mod(7 * _n, 11) * 0.25 - 1.2 + 0.1 * sin(_n)
gen double x2 = mod(5 * _n, 13) * 0.2 - 1.1 + 0.15 * cos(_n / 2)
gen double off = 0.45 * sin(_n / 4) - 0.2 * cos(_n / 3)
gen double expv = exp(off)
gen double mu = exp(0.25 + 0.5 * x1 - 0.35 * x2 + 0.25 * mod(id, 5) - 0.1 * mod(yr, 3) + off)
gen int y = floor(mu * (0.4 + 0.2 * mod(13 * _n, 7)) + 0.5)
replace y = 0 if id == 14
gen int y_relu = y
gen byte sep_x = (_n <= 4 & id != 14)
replace y_relu = 0 if sep_x == 1
gen int fw = 1 + mod(_n, 3)
gen double pw = 0.5 + 0.3 * mod(_n, 5)
gen double off_miss = off
replace off_miss = . in 1/6
gen double exp_miss = expv
replace exp_miss = . in 1/6
gen double exp_zero = expv
replace exp_zero = 0 in 1/3
gen double exp_neg = expv
replace exp_neg = -0.5 in 1/3
gen double exp_zero_sep = expv
replace exp_zero_sep = 0 if id == 14
"#;

#[test]
fn fuzz_s3_p1_3c_ppmlhdfe_offset_exposure() {
    let specs: &[(&str, &str, bool)] = &[
        // (tag, cmd, check_d)
        ("noabs_off", "ppmlhdfe y x1 x2, noabsorb offset(off)", false),
        (
            "noabs_exp",
            "ppmlhdfe y x1 x2, noabsorb exposure(expv)",
            false,
        ),
        (
            "abs1_off",
            "ppmlhdfe y x1 x2, absorb(id) offset(off)",
            false,
        ),
        (
            "abs1_exp",
            "ppmlhdfe y x1 x2, absorb(id) exposure(expv)",
            false,
        ),
        ("abs1_off3", "ppmlhdfe y x1 x2, absorb(id) off(off)", false),
        ("abs1_exp3", "ppmlhdfe y x1 x2, absorb(id) exp(expv)", false),
        (
            "abs2_off",
            "ppmlhdfe y x1 x2, absorb(id yr) offset(off)",
            false,
        ),
        (
            "abs2_exp",
            "ppmlhdfe y x1 x2, absorb(id yr) exposure(expv)",
            false,
        ),
        (
            "abs1_off_cl",
            "ppmlhdfe y x1 x2, absorb(id) offset(off) vce(cluster cl)",
            false,
        ),
        (
            "abs2_exp_cl2",
            "ppmlhdfe y x1 x2, absorb(id yr) exposure(expv) vce(cluster id yr)",
            false,
        ),
        (
            "abs1_off_fw",
            "ppmlhdfe y x1 x2 [fw=fw], absorb(id) offset(off)",
            false,
        ),
        (
            "abs1_exp_pw",
            "ppmlhdfe y x1 x2 [pw=pw], absorb(id) exposure(expv)",
            false,
        ),
        (
            "abs1_off_fac",
            "ppmlhdfe y x1 x2 i.sec, absorb(id) offset(off)",
            false,
        ),
        (
            "abs1_off_relu",
            "ppmlhdfe y_relu x1 x2 sep_x, absorb(id) offset(off)",
            false,
        ),
        (
            "abs1_exp_relu",
            "ppmlhdfe y_relu x1 x2 sep_x, absorb(id) exposure(expv)",
            false,
        ),
        (
            "abs1_off_d",
            "ppmlhdfe y x1 x2, absorb(id) offset(off) d(_dfe) tol(1e-12)",
            true,
        ),
        (
            "abs1_exp_d",
            "ppmlhdfe y x1 x2, absorb(id) exposure(expv) d(_dfe) tol(1e-12)",
            true,
        ),
        (
            "off_miss",
            "ppmlhdfe y x1 x2, absorb(id) offset(off_miss)",
            false,
        ),
        (
            "exp_miss",
            "ppmlhdfe y x1 x2, absorb(id) exposure(exp_miss)",
            false,
        ),
        (
            "exp_zero_if",
            "ppmlhdfe y x1 x2 if _n > 3, absorb(id) exposure(exp_zero)",
            false,
        ),
        ("err_off2", "ppmlhdfe y x1 x2, absorb(id) of(off)", false),
        ("err_exp2", "ppmlhdfe y x1 x2, absorb(id) ex(expv)", false),
        (
            "err_both",
            "ppmlhdfe y x1 x2, absorb(id) offset(off) exposure(expv)",
            false,
        ),
        (
            "err_zero",
            "ppmlhdfe y x1 x2, absorb(id) exposure(exp_zero)",
            false,
        ),
        (
            "err_neg",
            "ppmlhdfe y x1 x2, absorb(id) exposure(exp_neg)",
            false,
        ),
        (
            "err_zero_sep",
            "ppmlhdfe y x1 x2, absorb(id) exposure(exp_zero_sep)",
            false,
        ),
    ];
    let mut s = String::from(PPML_DATA);
    for (t, cmd, check_d) in specs {
        let drop_d = if *check_d { "drop _dfe\n" } else { "" };
        s.push_str(&format!(
            "capture {cmd}\n\
             scalar rc_{t} = _rc\n\
             if _rc == 0 {{\n\
             matrix m_{t} = (e(N), e(N_full), e(rank), e(df), e(df_m), e(ll), e(ll_0), e(r2_p), e(deviance), e(chi2), e(num_separated), e(num_singletons))\n\
             scalar meta_{t} = \"`e(offset)'|`e(vce)'|`e(chi2type)'\"\n\
             matrix b_{t} = e(b)\n\
             matrix v_{t} = e(V)\n\
             {drop_d}\
             }}\n"
        ));
    }
    s.push_str("* @OBSERVE\n");
    let tags: Vec<&str> = specs.iter().map(|(t, _, _)| *t).collect();
    run_wf(
        "fuzz_s3_p1_3c_ppmlhdfe_offset_exposure",
        52,
        &s,
        prefixed(&["m", "b", "v"], &tags),
        &["ppmlhdfe", "reghdfe", "ftools"],
    );

    // Separate check for the recovered FE sum `d(_dfe)` under offset() and exposure(), matching
    // `tests/glm.rs`'s `(1e-5, 1e-5)` tolerance for SSC `ppmlhdfe`'s inner FE projection.
    let mut sd = String::from(PPML_DATA);
    for (t, cmd) in [
        (
            "off_d",
            "ppmlhdfe y x1 x2, absorb(id) offset(off) d(_dfe) tol(1e-12)",
        ),
        (
            "exp_d",
            "ppmlhdfe y x1 x2, absorb(id) exposure(expv) d(_dfe) tol(1e-12)",
        ),
    ] {
        sd.push_str(&format!(
            "{cmd}\n\
             quietly summarize _dfe\n\
             scalar dm_{t} = r(mean)\n\
             scalar ds_{t} = r(sd)\n\
             scalar dn_{t} = r(N)\n\
             drop _dfe\n"
        ));
    }
    sd.push_str("* @OBSERVE\n");
    run_wf_tol(
        "fuzz_s3_p1_3c_ppmlhdfe_d_fe_sum",
        6,
        &sd,
        Vec::new(),
        &["ppmlhdfe", "reghdfe", "ftools"],
        1e-5,
        1e-5,
    );
}

// ---------------------------------------------------------------------------------------------
// ivregress small + noconstant + GMM wmatrix(hac|cluster|robust|unadjusted)
// ---------------------------------------------------------------------------------------------

const IV_DATA: &str = r#"
clear all
set obs 120
gen int t = _n
tsset t
gen byte g = 1 + mod(_n - 1, 3)
gen byte cl = 1 + mod(_n - 1, 12)
gen byte clb = 1 + mod(floor((_n - 1) / 2), 10)
gen byte cl2 = 1 + mod(_n - 1, 2)
gen int fw = 1 + mod(_n, 3)
gen double aw = 0.5 + 0.2 * mod(_n, 6)
gen double pw = 0.5 + 0.25 * mod(_n, 5)
gen double iw = 0.5 + 0.3 * mod(_n, 4)
gen double z1 = mod(7 * _n, 11) * 0.2 - 1.0 + 0.1 * sin(_n)
gen double z2 = mod(5 * _n, 13) * 0.2 - 1.2 + 0.15 * cos(_n / 2)
gen double z3 = mod(3 * _n, 17) * 0.15 - 1.1 + 0.1 * sin(_n / 3)
gen double z4 = mod(11 * _n, 19) * 0.12 - 1.0 + 0.1 * cos(_n / 4)
gen double x1 = mod(13 * _n, 23) * 0.1 - 1.0
gen double u = sin(_n * 1.1) + 0.5 * cos(_n * 0.7)
gen double en = 0.7 * z1 + 0.5 * z2 + 0.3 * z3 + 0.6 * u + 0.3 * sin(_n * 2.3)
gen double en2 = -0.4 * z2 + 0.6 * z3 + 0.5 * z4 - 0.4 * u + 0.3 * cos(_n * 1.9)
gen double y = 1.2 + 1.8 * en - 0.7 * x1 + u
gen double y2 = 0.8 + 1.5 * en - 0.9 * en2 + 0.5 * x1 + u
"#;

#[test]
fn fuzz_s3_p1_5_ivregress_small_noconstant_gmm() {
    let specs: &[(&str, &str)] = &[
        // Core S3-P1-5 repros & full estimator x noconstant x small x wmatrix/vce matrix
        (
            "gmm_nc_sm_hac_b",
            "ivregress gmm y x1 (en = z1 z2 z3), wmatrix(hac bartlett 2) noconstant small",
        ),
        (
            "gmm_nc_ns_hac_b",
            "ivregress gmm y x1 (en = z1 z2 z3), wmatrix(hac bartlett 2) noconstant",
        ),
        (
            "gmm_c_sm_hac_b",
            "ivregress gmm y x1 (en = z1 z2 z3), wmatrix(hac bartlett 2) small",
        ),
        (
            "gmm_nc_sm_hac_p",
            "ivregress gmm y x1 (en = z1 z2 z3), wmatrix(hac parzen 3) noconstant small",
        ),
        (
            "gmm_nc_sm_rob",
            "ivregress gmm y x1 (en = z1 z2 z3), wmatrix(robust) noconstant small",
        ),
        (
            "gmm_nc_sm_cl",
            "ivregress gmm y x1 (en = z1 z2 z3), wmatrix(cluster cl) noconstant small",
        ),
        (
            "gmm_nc_sm_unadj",
            "ivregress gmm y x1 (en = z1 z2 z3), wmatrix(unadjusted) noconstant small",
        ),
        (
            "gmm_c_sm_unadj",
            "ivregress gmm y x1 (en = z1 z2 z3), wmatrix(unadjusted) small",
        ),
        (
            "gmm_nc_sm_aw_unadj",
            "ivregress gmm y x1 (en = z1 z2 z3) [aw=aw], wmatrix(unadjusted) noconstant small",
        ),
        (
            "gmm_nc_sm_fw_unadj",
            "ivregress gmm y x1 (en = z1 z2 z3) [fw=fw], wmatrix(unadjusted) noconstant small",
        ),
        (
            "gmm_nc_sm_pw_unadj",
            "ivregress gmm y x1 (en = z1 z2 z3) [pw=pw], wmatrix(unadjusted) noconstant small",
        ),
        (
            "gmm_nc_sm_hac_vrob",
            "ivregress gmm y x1 (en = z1 z2 z3), wmatrix(hac bartlett 2) vce(robust) noconstant small",
        ),
        (
            "gmm_nc_sm_cl_vclb",
            "ivregress gmm y x1 (en = z1 z2 z3), wmatrix(cluster cl) vce(cluster clb) noconstant small",
        ),
        (
            "gmm_nc_sm_2en",
            "ivregress gmm y2 x1 (en en2 = z1 z2 z3 z4), wmatrix(hac bartlett 2) noconstant small",
        ),
        (
            "gmm_nc_sm_aw_hac",
            "ivregress gmm y x1 (en = z1 z2 z3) [aw=aw], wmatrix(hac bartlett 2) noconstant small",
        ),
        // LIML noconstant x small (F and chi2 also missing) vs with constant (posted)
        (
            "liml_nc_sm_u",
            "ivregress liml y x1 (en = z1 z2 z3), noconstant small",
        ),
        (
            "liml_nc_ns_r",
            "ivregress liml y x1 (en = z1 z2 z3), vce(robust) noconstant",
        ),
        (
            "liml_nc_sm_cl",
            "ivregress liml y x1 (en = z1 z2 z3), vce(cluster cl) noconstant small",
        ),
        (
            "liml_nc_sm_hac",
            "ivregress liml y x1 (en = z1 z2 z3), vce(hac bartlett 2) noconstant small",
        ),
        (
            "liml_c_sm_hac",
            "ivregress liml y x1 (en = z1 z2 z3), vce(hac bartlett 2) small",
        ),
        // 2SLS noconstant x small (F and chi2 ARE posted)
        (
            "tsls_nc_sm_u",
            "ivregress 2sls y x1 (en = z1 z2 z3), noconstant small",
        ),
        (
            "tsls_nc_ns_r",
            "ivregress 2sls y x1 (en = z1 z2 z3), vce(robust) noconstant",
        ),
        (
            "tsls_nc_sm_cl",
            "ivregress 2sls y x1 (en = z1 z2 z3), vce(cluster cl) noconstant small",
        ),
        (
            "tsls_nc_sm_hac",
            "ivregress 2sls y x1 (en = z1 z2 z3), vce(hac bartlett 2) noconstant small",
        ),
        // Error parity (HAC with fw/pw/iw -> rc=498; singular GMM W with 2 clusters -> rc=498)
        (
            "err_pw_hac",
            "ivregress gmm y x1 (en = z1 z2 z3) [pw=pw], wmatrix(hac bartlett 2) noconstant small",
        ),
        (
            "err_fw_hac",
            "ivregress 2sls y x1 (en = z1 z2 z3) [fw=fw], vce(hac bartlett 2)",
        ),
        (
            "err_iw_hac",
            "ivregress liml y x1 (en = z1 z2 z3) [iw=iw], vce(hac bartlett 2)",
        ),
        (
            "err_cl2",
            "ivregress gmm y x1 (en = z1 z2 z3), wmatrix(cluster cl2) noconstant small",
        ),
    ];
    let mut s = String::from(IV_DATA);
    for (t, cmd) in specs {
        s.push_str(&format!(
            "capture {cmd}\n\
             scalar rc_{t} = _rc\n\
             if _rc == 0 {{\n\
             matrix m_{t} = (e(N), e(F), e(chi2), e(df_m), e(df_r), e(rank), e(r2), e(r2_a), e(J), e(kappa), e(N_clust), e(hac_lag))\n\
             matrix b_{t} = e(b)\n\
             matrix v_{t} = e(V)\n\
             capture matrix w_{t} = e(W)\n\
             }}\n"
        ));
    }
    s.push_str("* @OBSERVE\n");
    let tags: Vec<&str> = specs.iter().map(|(t, _)| *t).collect();
    run_wf(
        "fuzz_s3_p1_5_ivregress_small_noconstant_gmm",
        28,
        &s,
        prefixed(&["m", "b", "v", "w"], &tags),
        &[],
    );
}
