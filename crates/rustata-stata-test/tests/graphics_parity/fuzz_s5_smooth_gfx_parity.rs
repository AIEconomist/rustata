//! Surface-5 Graphics & Smoother Parity Suite (8 P1 root-cause classes).
//!
//! Covers all 8 P1 classes discovered in the Broad Combinatorial Fuzz Audit:
//! - `lowess` `bwidth()` open-interval `(0, 1)` defaulting to `0.8`, small-`N` / `k == 0`
//!   / constant-`x` / tie-window missingness, and `adjust` denominator/missing handling.
//! - `lowess ..., logit` exact `1e-4` / `1 - 1e-4` probability clamping bounds to
//!   `1/N` / `1 - 1/N`, `if`-subset sample-`N` clamping, and early-exit missing preservation.
//! - `lpoly` and `kdensity` `n(<=1)` defaulting to `min(_N, 50)` (and `n(<=0)` validation).
//! - `lpoly ..., se()` generalized-inverse SEs at rank-deficient main/pilot windows across
//!   all 8 kernels and `degree(0..5)`, plus `r(pwidth)` without spurious `1.5 * bwidth()` fallback.
//! - `lpoly` rank-deficient local Vandermonde windows using unscaled `invsym(X'WX, 1)`
//!   dynamic diagonal pivoting.
//! - `lpoly` default ROT bandwidth on small `N`, tied `x`, `y == 0`, constant `x`, and
//!   `N == 1` (`rc = 2001`).
//! - Unified `kdensity` (with and without `at()`, all 8 kernels and abbreviations,
//!   1-var/2-var/0-var `generate()`, `[aw]`/`[fw]` weights, `rectangle` boundary guard, `N == 1` ->
//!   `rc = 2001`).
//! - `twoway lfitci` / `twoway qfitci` with `estopts(vce(hc2 <cl>))` / `vce(hc3 <cl>)`
//!   across `stdp`, `stdf`, and `stdr`, plus exact `rc = 198` rejection for unclustered HC / robust /
//!   cluster with `stdf`/`stdr`.
//!
//! Run live and update goldens:
//!   RUSTATA_UPDATE_GOLDEN=1 RUSTATA_STATA_MODE=live cargo test --locked -p rustata-stata-test --test fuzz_s5_smooth_gfx_parity
//! Run live verification:
//!   RUSTATA_STATA_MODE=live cargo test --locked -p rustata-stata-test --test fuzz_s5_smooth_gfx_parity
//! Run offline against checked-in goldens:
//!   cargo test --locked -p rustata-stata-test --test fuzz_s5_smooth_gfx_parity

use rustata_kernel::{PlotLayer, PlotSpec, StataSession};
use rustata_stata_test::{
    CapturedObservation, DiffCase, DifferentialEngine, ExecutionMode, GoldenStore,
    LocalStataEngine, NumericCell, StripedMatrix, load_run_golden, run_workflow_from_env,
    scalar_key, should_update_golden,
};
use tempfile::tempdir;

/// Collect every `scalar NAME = ...` (optionally `capture`d) defined in `script`.
fn script_scalars(script: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in script.lines() {
        let line = line.trim();
        let line = line.strip_prefix("capture ").unwrap_or(line);
        let Some(rest) = line.strip_prefix("scalar ") else {
            continue;
        };
        let Some((name, _)) = rest.split_once('=') else {
            continue;
        };
        let key = scalar_key::scalar(name.trim());
        if !out.contains(&key) {
            out.push(key);
        }
    }
    out
}

fn workflow_case(case_id: &str, script: &str) -> DiffCase {
    DiffCase::workflow(case_id, script)
        .optional_scalars(script_scalars(script))
        .tolerances(1e-6, 1e-8)
}

fn run_parity(case: &DiffCase) {
    run_workflow_from_env(case, &GoldenStore::workspace_default())
        .unwrap_or_else(|err| panic!("parity failed for {}: {err:?}", case.case_id));
}

fn stata_reference(case: &DiffCase) -> CapturedObservation {
    let store = GoldenStore::workspace_default();
    let run = match ExecutionMode::from_env().expect("RUSTATA_STATA_MODE") {
        ExecutionMode::Live => {
            let stata = LocalStataEngine::from_env().expect("a local Stata");
            let run = stata
                .execute_run(case)
                .unwrap_or_else(|e| panic!("{}: {e:?}", case.case_id));
            if should_update_golden() {
                store.save_run(case, stata.name(), &run).unwrap();
            }
            run
        }
        ExecutionMode::GoldenOnly => load_run_golden(&store, &case.case_id)
            .unwrap_or_else(|e| panic!("{}: {e:?}", case.case_id)),
    };
    assert!(
        run.eof_completed && run.eof_rc == 0,
        "Stata: rc {}",
        run.eof_rc
    );
    assert_eq!(run.checkpoints.len(), 1);
    run.checkpoints.into_iter().next().unwrap()
}

fn close(a: f64, b: f64, rtol: f64, atol: f64) -> bool {
    (a - b).abs() <= atol + rtol * a.abs().max(b.abs())
}

fn finite_rows(m: &StripedMatrix, cols: &[usize]) -> Vec<Vec<f64>> {
    (0..m.rows)
        .filter_map(|r| {
            cols.iter()
                .map(|&c| match m.values[r * m.cols + c] {
                    NumericCell::Finite(v) => Some(v),
                    NumericCell::Missing(_) => None,
                })
                .collect()
        })
        .collect()
}

fn layers(spec: &PlotSpec) -> Vec<PlotLayer> {
    if spec.layers.is_empty()
        && let Some(v) = spec.metadata.get("kernel_layers")
    {
        return serde_json::from_value(v.clone()).expect("kernel_layers");
    }
    spec.layers.clone()
}

// =============================================================================================
// lowess bwidth bounds, small windows, ties, constant x, adjust
// =============================================================================================

const P1_1_LOWESS_BWIDTH_SCRIPT: &str = r#"
clear all
set obs 10
gen double x = _n + sin(_n) * 0.05
gen double y = x^2 + 3 * sin(x)

capture lowess y x, bwidth(0.8) gen(s08) nograph
scalar rc_08 = _rc
capture lowess y x, bwidth(0) gen(s0) nograph
scalar rc_0 = _rc
capture lowess y x, bwidth(-1) gen(sneg) nograph
scalar rc_neg = _rc
capture lowess y x, bwidth(1.0) gen(s10) nograph
scalar rc_10 = _rc
capture lowess y x, bwidth(1.5) gen(s15) nograph
scalar rc_15 = _rc
capture lowess y x, bwidth(0.99) gen(s99) nograph
scalar rc_99 = _rc
capture lowess y x, bwidth(.) gen(sdot) nograph
scalar rc_dot = _rc

scalar d0_1 = s0[1] - s08[1]
scalar dneg_5 = sneg[5] - s08[5]
scalar d10_1 = s10[1] - s08[1]
scalar d10_5 = s10[5] - s08[5]
scalar d15_10 = s15[10] - s08[10]
scalar ddot_5 = sdot[5] - s08[5]
scalar v08_1 = s08[1]
scalar v08_5 = s08[5]
scalar v99_1 = s99[1]
scalar v99_5 = s99[5]

// Small N (1, 2, 3, 4) with bwidth(0.5) and bwidth(0.99): running line vs mean.
clear
set obs 3
gen double x = _n
gen double y = sin(x) * 3 + x^2 * 0.2
lowess y x, bwidth(0.5) gen(n3_line) nograph
lowess y x, bwidth(0.5) mean gen(n3_mean) nograph
lowess y x, bwidth(0.99) noweight gen(n3_nw99) nograph
scalar n3_l1 = n3_line[1]
scalar n3_l2 = n3_line[2]
scalar n3_m1 = n3_mean[1]
scalar n3_m2 = n3_mean[2]
scalar n3_nw2 = n3_nw99[2]

clear
set obs 2
gen double x = _n
gen double y = _n * 2
lowess y x, bwidth(0.99) gen(n2_l) nograph
lowess y x, bwidth(0.99) mean gen(n2_m) nograph
scalar n2_l1 = n2_l[1]
scalar n2_m1 = n2_m[1]

clear
set obs 1
gen double x = 5
gen double y = 10
lowess y x, bwidth(0.8) mean gen(n1_m) nograph
scalar n1_m1 = n1_m[1]

// Constant x (all missing for both line and mean) and block ties with adjust.
clear
set obs 6
gen double x = 4
gen double y = _n
lowess y x, bwidth(0.8) gen(cx_l) nograph
lowess y x, bwidth(0.8) mean gen(cx_m) nograph
scalar cx_l1 = cx_l[1]
scalar cx_m1 = cx_m[1]

clear
set obs 10
gen double x = cond(_n <= 4, 1, cond(_n <= 7, 2, 3))
gen double y = cond(_n <= 4, 2, cond(_n <= 7, 5, 9))
lowess y x, bwidth(0.5) gen(t_line) nograph
lowess y x, bwidth(0.5) mean gen(t_mean) nograph
lowess y x, bwidth(0.5) adjust gen(t_adj) nograph
scalar t_l1 = t_line[1]
scalar t_l3 = t_line[3]
scalar t_l5 = t_line[5]
scalar t_m1 = t_mean[1]
scalar t_a1 = t_adj[1]
scalar t_a3 = t_adj[3]
scalar t_a5 = t_adj[5]
scalar t_a10 = t_adj[10]
* @OBSERVE
"#;

#[test]
fn fuzz_s5_p1_1_lowess_bwidth_and_small_windows() {
    run_parity(&workflow_case(
        "fuzz_s5_p1_1_lowess_bwidth",
        P1_1_LOWESS_BWIDTH_SCRIPT,
    ));
}

// =============================================================================================
// lowess logit probability clamping, thresholds, if-subsets, constant y
// =============================================================================================

const P1_2_LOWESS_LOGIT_SCRIPT: &str = r#"
clear all
set obs 20
gen double x = _n
gen double y = (_n >= 11)
lowess y x, bwidth(0.8) logit gen(lg) nograph
lowess y x, bwidth(0.8) mean logit gen(mlg) nograph
lowess y x, bwidth(0.8) noweight logit gen(nlg) nograph
// i=1 (p=0 -> clamped 1/20), i=4 (p=1.37e-12 < 1e-4 -> clamped 1/20),
// i=5 (p=0.0053 in [1e-4, 1/N) -> NOT clamped), i=6 (p=0.0371 -> NOT clamped),
// i=16 (p=0.9947 in (1-1/N, 1-1e-4] -> NOT clamped), i=17 (p=1-1.37e-12 > 1-1e-4 -> clamped 1-1/20).
scalar lg_1 = lg[1]
scalar lg_4 = lg[4]
scalar lg_5 = lg[5]
scalar lg_6 = lg[6]
scalar lg_10 = lg[10]
scalar lg_15 = lg[15]
scalar lg_16 = lg[16]
scalar lg_17 = lg[17]
scalar lg_20 = lg[20]
scalar mlg_5 = mlg[5]
scalar mlg_16 = mlg[16]
scalar nlg_1 = nlg[1]
scalar nlg_10 = nlg[10]
scalar nlg_20 = nlg[20]

// Exact 1e-4 / 0.9999 boundary checks.
clear
set obs 10
gen double x = _n
gen double y_below = 9.9e-5
gen double y_at_lo = 1.01e-4
gen double y_at_hi = 0.99989
gen double y_above = 0.99991
gen double y_zero = 0
gen double y_one = 1
lowess y_below x, bwidth(0.8) mean logit gen(s_below) nograph
lowess y_at_lo x, bwidth(0.8) mean logit gen(s_at_lo) nograph
lowess y_at_hi x, bwidth(0.8) mean logit gen(s_at_hi) nograph
lowess y_above x, bwidth(0.8) mean logit gen(s_above) nograph
lowess y_zero x, bwidth(0.8) logit gen(s_z) nograph
lowess y_zero x, bwidth(0.8) adjust gen(s_za) nograph
lowess y_zero x, bwidth(0.8) adjust logit gen(s_zal) nograph
lowess y_one x, bwidth(0.8) logit gen(s_o) nograph
scalar b_lo = s_below[5]
scalar a_lo = s_at_lo[5]
scalar a_hi = s_at_hi[5]
scalar b_hi = s_above[5]
scalar z_l = s_z[5]
scalar z_a = s_za[5]
scalar z_al = s_zal[5]
scalar o_l = s_o[5]

// if-subsetted data: small subset (k=0 -> missing), medium subset (uses N_if=11, not _N=30).
clear
set obs 30
gen double x = _n
gen double y = (_n >= 15)
lowess y x if _n <= 4, bwidth(0.5) logit gen(sub_sm) nograph
lowess y x if _n >= 10 & _n <= 20, bwidth(0.8) logit gen(sub_med) nograph
scalar sm_1 = sub_sm[1]
scalar sm_4 = sub_sm[4]
scalar med_9 = sub_med[9]
scalar med_10 = sub_med[10]
scalar med_14 = sub_med[14]
scalar med_15 = sub_med[15]
scalar med_20 = sub_med[20]
scalar med_21 = sub_med[21]
* @OBSERVE
"#;

#[test]
fn fuzz_s5_p1_2_lowess_logit_bounds_and_if() {
    run_parity(&workflow_case(
        "fuzz_s5_p1_2_lowess_logit",
        P1_2_LOWESS_LOGIT_SCRIPT,
    ));
}

// =============================================================================================
// lpoly and kdensity n(<=1) default min(_N, 50) & validation
// =============================================================================================

const P1_3_N_GRID_SCRIPT: &str = r#"
clear all
set obs 12
gen double x = _n + sin(_n) * 0.1
gen double y = sin(x / 3) * 3 + 0.05 * x^2
gen double atx = _n * 0.9 if _n <= 6

capture lpoly y x, n(1) gen(lp12_x lp12_y) nograph
scalar lp12_rc1 = _rc
scalar lp12_ng1 = r(ngrid)
qui count if !missing(lp12_x)
scalar lp12_cnt1 = r(N)

capture lpoly y x, n(0) nograph
scalar lp12_rc0 = _rc
capture lpoly y x, n(-3) nograph
scalar lp12_rcneg = _rc
capture lpoly y x, at(atx) n(5) gen(lp12_at) nograph
scalar lp12_rc_atn = _rc
scalar lp12_ng_atn = r(ngrid)
capture lpoly y x, at(atx) n(0) gen(lp12_at0) nograph
scalar lp12_rc_at0 = _rc

capture kdensity x, n(1) gen(kd12_x kd12_d) nograph
scalar kd12_rc1 = _rc
scalar kd12_n1 = r(n)
capture kdensity x, n(0) gen(kd12_x0 kd12_d0) nograph
scalar kd12_rc0 = _rc
scalar kd12_n0 = r(n)
capture kdensity x, n(-5) gen(kd12_xn kd12_dn) nograph
scalar kd12_rcneg = _rc
scalar kd12_nneg = r(n)
capture kdensity x, n(2) gen(kd12_x2 kd12_d2) nograph
scalar kd12_n2 = r(n)
capture kdensity x, n(1.5) nograph
scalar kd12_rcfrac = _rc

clear
set obs 65
gen double x = _n + sin(_n) * 0.1
gen double y = sin(x / 4) * 3 + 0.02 * x^2
lpoly y x, n(1) gen(lp65_x lp65_y) nograph
scalar lp65_ng1 = r(ngrid)
qui count if !missing(lp65_x)
scalar lp65_cnt1 = r(N)
scalar lp65_x1 = lp65_x[1]
scalar lp65_x50 = lp65_x[50]

lpoly y x if _n <= 15, n(1) gen(lpif_x lpif_y) nograph
qui count if !missing(lpif_x)
scalar lpif_cnt1 = r(N)

kdensity x, n(1) gen(kd65_x kd65_d) nograph
scalar kd65_n1 = r(n)
scalar kd65_x1 = kd65_x[1]
scalar kd65_x50 = kd65_x[50]
kdensity x if _n <= 12, n(1) gen(kdif_x kdif_d) nograph
scalar kdif_n1 = r(n)
* @OBSERVE
"#;

#[test]
fn fuzz_s5_p1_3_lpoly_and_kdensity_n_grid() {
    run_parity(&workflow_case("fuzz_s5_p1_3_n_grid", P1_3_N_GRID_SCRIPT));
}

// =============================================================================================
// lpoly se() at rank-deficient main windows & r(pwidth) across kernels
// =============================================================================================

const P1_4_LPOLY_SE_SCRIPT: &str = r#"
clear all
set obs 20
gen double x = _n
gen double y = sin(x * 0.5) * 3 + mod(_n * 7, 5) * 0.6 + 0.1 * x^2
gen double atx = . in 1/20
replace atx = 1.0 in 1
replace atx = 1.5 in 2
replace atx = 2.0 in 3
replace atx = 10.5 in 4
replace atx = 20.0 in 5

// Main window at x0=1.0 and 20.0 has only 2 points (< main.k for degree 2), while pilot (pw=6.5) is over-identified.
lpoly y x, degree(2) kernel(rectangle) bwidth(1.6) pwidth(6.5) at(atx) gen(rd_y2) se(rd_se2) nograph
scalar rd2_y1 = rd_y2[1]
scalar rd2_se1 = rd_se2[1]
scalar rd2_se2 = rd_se2[2]
scalar rd2_se3 = rd_se2[3]
scalar rd2_se4 = rd_se2[4]
scalar rd2_se5 = rd_se2[5]

lpoly y x, degree(3) kernel(rectangle) bwidth(1.6) pwidth(6.5) at(atx) gen(rd_y3) se(rd_se3) nograph
scalar rd3_y3 = rd_y3[3]
scalar rd3_se3 = rd_se3[3]
scalar rd3_se4 = rd_se3[4]

// Parzen degree(5) bwidth(0.3) at(atx): over-identified pilot at interior points (i=3..10) despite rank-deficient main at i=3.
clear
set obs 20
gen double x = _n / 10
gen double y = sin(x * 3) + 0.5 * x
gen double atx = 0.05 + (_n - 1) * 0.1
lpoly y x, degree(5) kernel(parzen) bwidth(0.3) at(atx) gen(pz_y) se(pz_se) nograph
scalar pz_pw = r(pwidth)
scalar pz_y3 = pz_y[3]
scalar pz_se3 = pz_se[3]
scalar pz_se5 = pz_se[5]
scalar pz_se8 = pz_se[8]

// All 8 kernels with default pwidth & explicit pwidth at interior points.
clear
set obs 25
gen double x = _n * 0.6 + sin(_n) * 0.15
gen double y = sin(x / 2) * 3 + mod(_n * 7, 5) * 0.5 + 0.05 * x^2
lpoly y x, kernel(epanechnikov) degree(1) n(15) gen(k1x k1y) se(k1se) nograph
scalar k1_pw = r(pwidth)
scalar k1_se8 = k1se[8]
lpoly y x, kernel(epan2) degree(1) n(15) gen(k2x k2y) se(k2se) nograph
scalar k2_pw = r(pwidth)
scalar k2_se8 = k2se[8]
lpoly y x, kernel(biweight) degree(1) n(15) gen(k3x k3y) se(k3se) nograph
scalar k3_pw = r(pwidth)
scalar k3_se8 = k3se[8]
lpoly y x, kernel(cosine) degree(1) n(15) gen(k4x k4y) se(k4se) nograph
scalar k4_pw = r(pwidth)
scalar k4_se8 = k4se[8]
lpoly y x, kernel(gaussian) degree(2) n(15) gen(k5x k5y) se(k5se) nograph
scalar k5_pw = r(pwidth)
scalar k5_se8 = k5se[8]
lpoly y x, kernel(parzen) degree(1) n(15) gen(k6x k6y) se(k6se) nograph
scalar k6_pw = r(pwidth)
scalar k6_se8 = k6se[8]
lpoly y x, kernel(rectangle) degree(1) bwidth(2.0) pwidth(3.5) n(15) gen(k7x k7y) se(k7se) nograph
scalar k7_pw = r(pwidth)
scalar k7_se8 = k7se[8]
lpoly y x, kernel(rectangle) degree(0) n(15) gen(k7dx k7dy) se(k7dse) nograph
scalar k7d_pw = r(pwidth)
scalar k7d_y8 = k7dy[8]
lpoly y x, kernel(triangle) degree(1) n(15) gen(k8x k8y) se(k8se) nograph
scalar k8_pw = r(pwidth)
scalar k8_se8 = k8se[8]

// se() without generate() is rc=198.
capture lpoly y x, se(bad_se) nograph
scalar rc_se_nogen = _rc

// When ROT cannot be formed (y=0) with explicit bwidth(), r(pwidth) is missing (not 1.5*bwidth).
clear
set obs 15
gen double x = _n
gen double y = 0
lpoly y x, bwidth(2.0) gen(y0x y0y) se(y0se) nograph
scalar y0_bw = r(bwidth)
scalar y0_pw = r(pwidth)
scalar y0_y5 = y0y[5]
scalar y0_se5 = y0se[5]
* @OBSERVE
"#;

#[test]
fn fuzz_s5_p1_4_lpoly_se_and_pwidth() {
    run_parity(&workflow_case(
        "fuzz_s5_p1_4_lpoly_se",
        P1_4_LPOLY_SE_SCRIPT,
    ));
}

// =============================================================================================
// lpoly rank-deficient Vandermonde local windows (unscaled invsym(X'WX, 1))
// =============================================================================================

const P1_5_LPOLY_RANK_SCRIPT: &str = r#"
clear all
set obs 10
gen double x = _n
gen double y = 3 * sin(x) + 0.5 * x^2 - 0.1 * x^3
gen double atx = . in 1/10
replace atx = 1.5 in 1
replace atx = 2.0 in 2
replace atx = 2.3 in 3
replace atx = 5.5 in 4
replace atx = 10.5 in 5

// 2-, 3-, and 4-point rank-deficient windows across degrees 2..5.
lpoly y x, degree(2) kernel(rectangle) bwidth(1.6) at(atx) gen(d2_16) nograph
lpoly y x, degree(3) kernel(rectangle) bwidth(1.6) at(atx) gen(d3_16) nograph
lpoly y x, degree(4) kernel(rectangle) bwidth(1.6) at(atx) gen(d4_16) nograph
lpoly y x, degree(5) kernel(rectangle) bwidth(1.6) at(atx) gen(d5_16) nograph
lpoly y x, degree(4) kernel(rectangle) bwidth(2.6) at(atx) gen(d4_26) nograph
lpoly y x, degree(5) kernel(rectangle) bwidth(2.6) at(atx) gen(d5_26) nograph

scalar d2_16_1 = d2_16[1]
scalar d2_16_3 = d2_16[3]
scalar d2_16_5 = d2_16[5]
scalar d3_16_1 = d3_16[1]
scalar d3_16_3 = d3_16[3]
scalar d3_16_5 = d3_16[5]
scalar d4_16_1 = d4_16[1]
scalar d4_16_3 = d4_16[3]
scalar d4_16_5 = d4_16[5]
scalar d5_16_1 = d5_16[1]
scalar d5_16_3 = d5_16[3]
scalar d5_16_5 = d5_16[5]
scalar d4_26_1 = d4_26[1]
scalar d4_26_3 = d4_26[3]
scalar d4_26_5 = d4_26[5]
scalar d5_26_1 = d5_26[1]
scalar d5_26_3 = d5_26[3]
scalar d5_26_5 = d5_26[5]

// Cosine degree(3) N=10 n(60) and parzen degree(5) bwidth(0.3) at(atx) (the exact P1-5 audit cases).
clear
set obs 10
gen double x = _n * 0.5
gen double y = sin(x) + 0.2 * x^2
lpoly y x, degree(3) kernel(cosine) n(60) gen(cx cy) nograph
scalar cos_bw = r(bwidth)
scalar cos_ng = r(ngrid)
scalar cos_y1 = cy[1]
scalar cos_y5 = cy[5]
scalar cos_y10 = cy[10]

clear
set obs 20
gen double x = _n / 10
gen double y = sin(x * 3) + 0.5 * x
gen double atx = 0.05 + (_n - 1) * 0.1
lpoly y x, degree(5) kernel(parzen) bwidth(0.3) at(atx) gen(py) nograph
scalar prz_y1 = py[1]
scalar prz_y2 = py[2]
scalar prz_y5 = py[5]
scalar prz_y10 = py[10]
* @OBSERVE
"#;

#[test]
fn fuzz_s5_p1_5_lpoly_rank_deficient_windows() {
    run_parity(&workflow_case(
        "fuzz_s5_p1_5_lpoly_rank",
        P1_5_LPOLY_RANK_SCRIPT,
    ));
}

// =============================================================================================
// lpoly ROT bandwidth on small N, tied x, constant x, y=0, and N=1 -> rc=2001
// =============================================================================================

const P1_6_LPOLY_ROT_SCRIPT: &str = r#"
clear all
// N = 1 -> rc=2001 both with and without bwidth().
set obs 1
gen double x = 5
gen double y = 10
capture lpoly y x, nograph
scalar rc_n1_def = _rc
capture lpoly y x, bwidth(1) nograph
scalar rc_n1_bw = _rc

// N = 2..6 succeed (rc=0); scale=0.1 N=2 yields missing ROT bw (rc=0, ng=2).
clear
set obs 2
gen double x = _n * 0.1
gen double y = sin(_n) * 3 + 0.5 * _n
capture lpoly y x, gen(s2x s2y) nograph
scalar rc_n2 = _rc
scalar bw_n2 = r(bwidth)
scalar ng_n2 = r(ngrid)
scalar y_n2_1 = s2y[1]

clear
set obs 6
gen double x = _n
gen double y = sin(x) * 3 + 0.5 * x
lpoly y x, degree(0) gen(n6x n6y) se(n6se) nograph
scalar bw_n6_d0 = r(bwidth)
scalar pw_n6_d0 = r(pwidth)

// Tied x (2, 3, 4, 5 distinct values, N=15) across degrees 0 and 2: exact unscaled invsym(X'X) ROT.
clear
set obs 15
gen double x2 = mod(_n - 1, 2) + 1
gen double x3 = mod(_n - 1, 3) + 1
gen double x4 = mod(_n - 1, 4) + 1
gen double x5 = mod(_n - 1, 5) + 1
gen double xc = 3
gen double y2 = sin(_n * 1.7) * 4 + x2
gen double y3 = sin(_n * 1.7) * 4 + x3
gen double y4 = sin(_n * 1.7) * 4 + x4
gen double y5 = sin(_n * 1.7) * 4 + x5

lpoly y2 x2, degree(0) nograph
scalar bw_t2_d0 = r(bwidth)
lpoly y2 x2, degree(2) nograph
scalar bw_t2_d2 = r(bwidth)
lpoly y3 x3, degree(0) nograph
scalar bw_t3_d0 = r(bwidth)
lpoly y3 x3, degree(2) nograph
scalar bw_t3_d2 = r(bwidth)
lpoly y4 x4, degree(0) nograph
scalar bw_t4_d0 = r(bwidth)
lpoly y4 x4, degree(2) nograph
scalar bw_t4_d2 = r(bwidth)
lpoly y5 x5, degree(0) nograph
scalar bw_t5_d0 = r(bwidth)
lpoly y5 x5, degree(2) nograph
scalar bw_t5_d2 = r(bwidth)

// Constant x: rc=0, bw=., rectangle -> ngrid=0, epanechnikov -> ngrid=15 (all 0).
lpoly y2 xc, kernel(epanechnikov) gen(cx_ex cx_ey) nograph
scalar bw_cx_ep = r(bwidth)
scalar ng_cx_ep = r(ngrid)
scalar y_cx_ep1 = cx_ey[1]
lpoly y2 xc, kernel(rectangle) gen(cx_rx cx_ry) nograph
scalar bw_cx_re = r(bwidth)
scalar ng_cx_re = r(ngrid)
scalar y_cx_re1 = cx_ry[1]
* @OBSERVE
"#;

#[test]
fn fuzz_s5_p1_6_lpoly_small_n_and_tied_rot() {
    run_parity(&workflow_case(
        "fuzz_s5_p1_6_lpoly_rot",
        P1_6_LPOLY_ROT_SCRIPT,
    ));
}

// =============================================================================================
// Unified kdensity (N=1 -> rc=2001, all 8 kernels with at(), 1-var/2-var gen, weights)
// =============================================================================================

const P1_7_KDENSITY_SCRIPT: &str = r#"
clear all
// N = 1 -> rc=2001 (plain, bwidth, at, and if-subset).
set obs 1
gen double x = 4.2
gen double atx = 4.0
capture kdensity x, nograph
scalar rc_n1_plain = _rc
capture kdensity x, bwidth(0.5) nograph
scalar rc_n1_bw = _rc
capture kdensity x, at(atx) gen(d1) nograph
scalar rc_n1_at = _rc

// N = 2 succeeds.
clear
set obs 2
gen double x = _n * 1.5
gen double atx = _n * 1.2
capture kdensity x, at(atx) gen(d2) nograph
scalar rc_n2_at = _rc
scalar bw_n2 = r(bwidth)
scalar d2_1 = d2[1]

// All 8 kernels with at(), 1-var and 2-var generate(), plus kernel abbreviation boundary (co vs cos).
clear
set obs 25
gen double x = _n + sin(_n) * 1.5
gen double atx = _n * 1.1 if _n <= 12
gen double aw = 1 + mod(_n, 3) + 0.25 * mod(_n, 2)
gen int fw = 1 + mod(_n, 4)

kdensity x, kernel(epanechnikov) at(atx) gen(k_ep) nograph
scalar d_ep1 = k_ep[1]
scalar sc_ep = r(scale)
kdensity x, kernel(epan2) at(atx) gen(k_e2) nograph
scalar d_e21 = k_e2[1]
kdensity x, kernel(biweight) at(atx) gen(k_bi) nograph
scalar d_bi1 = k_bi[1]
kdensity x, kernel(cos) at(atx) gen(k_co) nograph
scalar d_co1 = k_co[1]
kdensity x, kernel(gaussian) at(atx) gen(k_ga) nograph
scalar d_ga1 = k_ga[1]
kdensity x, kernel(parzen) at(atx) gen(k_pa) nograph
scalar d_pa1 = k_pa[1]
kdensity x, kernel(rectangle) at(atx) gen(k_re) nograph
scalar d_re1 = k_re[1]
kdensity x, kernel(triangle) at(atx) gen(k_tr) nograph
scalar d_tr1 = k_tr[1]

// Rectangle grid endpoint boundary (kd_067 regression): grid endpoints must yield 0 density.
kdensity x, kernel(rectangle) n(15) gen(rkx rkd) nograph
scalar rkd_sc = r(scale)
scalar rkd_1 = rkd[1]
scalar rkd_15 = rkd[15]

// 2-var generate with at() & 0-var generate with at().
kdensity x, kernel(parzen) at(atx) gen(at2x at2d) nograph
scalar at2_x1 = at2x[1]
scalar at2_d1 = at2d[1]
scalar at2_x13 = at2x[13]
capture kdensity x, at(atx) nograph
scalar rc_at_nogen = _rc
scalar n_at_nogen = r(n)

// Weighted kdensity ([aw], [fw], expression weight, outlier IQR < SD, and error codes).
kdensity x [aw=aw], kernel(gaussian) at(atx) gen(daw) nograph
scalar bw_aw = r(bwidth)
scalar sc_aw = r(scale)
scalar daw_1 = daw[1]
scalar daw_5 = daw[5]

kdensity x [fw=fw], kernel(biweight) at(atx) gen(fxw dfw) nograph
scalar bw_fw = r(bwidth)
scalar sc_fw = r(scale)
scalar dfw_1 = dfw[1]
scalar dfw_5 = dfw[5]

kdensity x [aw=aw*2], kernel(epan2) at(atx) gen(daw2) nograph
scalar daw2_5 = daw2[5]

// Outlier dataset where weighted IQR / 1.349 < weighted SD.
clear
set obs 20
gen double x = _n
replace x = 100 in 20
gen double aw = 1 + mod(_n, 3) + 0.3 * mod(_n, 2)
gen int fw = 1 + mod(_n, 3)
gen double atx = _n * 1.2 if _n <= 10
gen double aw0 = cond(_n <= 2, 0, aw)
gen double awn = cond(_n == 1, -1, aw)
gen double fwni = fw + 0.5
kdensity x [aw=aw], gen(oaw_x oaw_d) nograph
scalar bw_oaw = r(bwidth)
scalar oaw_d5 = oaw_d[5]
kdensity x [fw=fw], gen(ofw_x ofw_d) nograph
scalar bw_ofw = r(bwidth)
scalar ofw_d5 = ofw_d[5]
kdensity x [aw=aw0], at(atx) gen(oaw0_d) nograph
scalar bw_oaw0 = r(bwidth)

// Validation error codes.
capture kdensity x [aw=awn], at(atx) gen(bad_n) nograph
scalar rc_negw = _rc
capture kdensity x [fw=fwni], at(atx) gen(bad_f) nograph
scalar rc_nonint = _rc
capture kdensity x [pw=aw], at(atx) gen(bad_p) nograph
scalar rc_pw = _rc
capture kdensity x, kernel(co) at(atx) gen(bad_co) nograph
scalar rc_co = _rc
capture kdensity x, gen(bad_1v) nograph
scalar rc_1v_noat = _rc
capture kdensity x, at(atx) n(5) gen(bad_atn) nograph
scalar rc_at_n = _rc
capture kdensity x, at(atx) normal gen(bad_atnorm) nograph
scalar rc_at_norm = _rc
capture kdensity x if _n == 1, nograph
scalar rc_if_n1 = _rc
* @OBSERVE
"#;

#[test]
fn fuzz_s5_p1_7_kdensity_unified_at_kernels_weights() {
    run_parity(&workflow_case(
        "fuzz_s5_p1_7_kdensity",
        P1_7_KDENSITY_SCRIPT,
    ));
}

// =============================================================================================
// twoway lfitci / qfitci with estopts(vce(hc2 <cl>)) & vce(hc3 <cl>) + stdp/stdf/stdr
// =============================================================================================

const SERSET_PRELUDE: &str = r"capture program drop dumpss
program define dumpss
  args tag
  capture serset set 0
  if _rc == 0 {
    preserve
    serset use, clear
    mkmat _all, matrix(`tag'_s0)
    restore
  }
end
capture program drop fresh
program define fresh
  capture graph drop _all
  capture serset clear
  capture serset reset_id
end
";

const LFITCI_DATA: &str = r#"clear
set obs 30
gen double x = _n * 0.8 + sin(_n) * 0.5
gen double y = 1.5 * x - 2 + 0.04 * x^2 + cos(_n * 1.7) * 3
gen int cl = ceil(_n / 5)
gen int cl_uneq = cond(_n <= 3, 1, cond(_n <= 8, 2, cond(_n <= 16, 3, cond(_n <= 23, 4, 5))))
gen str4 cls = "g" + string(cl)
gen int cl_miss = cl
replace cl_miss = . in 2
replace cl_miss = . in 17
gen int cl_sing = cond(_n == 1, 99, cl)
gen int cl_one = 1
"#;

const LFITCI_SERSET_CASES: &[(&str, &str, bool)] = &[
    // (tag, command, is_ci)
    (
        "hc2_p",
        "twoway lfitci y x, estopts(vce(hc2 cl)) stdp n(10)",
        true,
    ),
    (
        "hc2_f",
        "twoway lfitci y x, estopts(vce(hc2 cl)) stdf n(10)",
        true,
    ),
    (
        "hc2_r",
        "twoway lfitci y x, estopts(vce(hc2 cl)) stdr n(10)",
        true,
    ),
    (
        "hc2_df",
        "twoway lfitci y x, estopts(vce(hc2 cl, dfadjust)) stdf n(10)",
        true,
    ),
    (
        "hc3_p",
        "twoway lfitci y x, estopts(vce(hc3 cl)) stdp n(10)",
        true,
    ),
    (
        "hc3_f",
        "twoway lfitci y x, estopts(vce(hc3 cl)) stdf n(10)",
        true,
    ),
    (
        "hc3_r",
        "twoway lfitci y x, estopts(vce(hc3 cl, dfadjust hansen)) stdr n(10)",
        true,
    ),
    (
        "hc2_uq",
        "twoway lfitci y x, estopts(vce(hc2 cl_uneq)) stdf n(10)",
        true,
    ),
    (
        "hc3_uq",
        "twoway lfitci y x, estopts(vce(hc3 cl_uneq)) stdr n(10)",
        true,
    ),
    (
        "hc2_str",
        "twoway lfitci y x, estopts(vce(hc2 cls)) stdf n(10)",
        true,
    ),
    (
        "hc2_ms",
        "twoway lfitci y x, estopts(vce(hc2 cl_miss)) stdr n(10)",
        true,
    ),
    (
        "hc2_sg",
        "twoway lfitci y x, estopts(vce(hc2 cl_sing)) stdf n(10)",
        true,
    ),
    (
        "hc2_g1",
        "twoway lfitci y x, estopts(vce(hc2 cl_one)) stdp n(10)",
        true,
    ),
    (
        "hc2_nc",
        "twoway lfitci y x, estopts(vce(hc2 cl) noconstant) stdf n(8)",
        true,
    ),
    (
        "hc3_nc",
        "twoway lfitci y x, estopts(vce(hc3 cl) noconstant) stdr level(90) range(2 20) n(8)",
        true,
    ),
    (
        "hc2_at",
        "twoway lfitci y x if _n <= 24, estopts(vce(hc2 cl)) stdf atobs",
        true,
    ),
    (
        "hc2_rl",
        "twoway lfitci y x, estopts(vce(hc2 cl)) stdr ciplot(rline) n(8)",
        true,
    ),
    (
        "q_hc2p",
        "twoway qfitci y x, estopts(vce(hc2 cl)) stdp n(10)",
        true,
    ),
    (
        "q_hc2f",
        "twoway qfitci y x, estopts(vce(hc2 cl)) stdf n(10)",
        true,
    ),
    (
        "q_hc2r",
        "twoway qfitci y x, estopts(vce(hc2 cl)) stdr n(10)",
        true,
    ),
    (
        "q_hc3f",
        "twoway qfitci y x, estopts(vce(hc3 cl)) stdf level(90) n(10)",
        true,
    ),
    // Also check twoway lowess bwidth(0) / bwidth(1.0) / bwidth(1.5) serset parity.
    ("twlw_0", "twoway lowess y x, bwidth(0)", false),
    ("twlw_1", "twoway lowess y x, bwidth(1.0)", false),
    ("twlw_15", "twoway lowess y x, bwidth(1.5)", false),
];

#[test]
fn fuzz_s5_p1_8_twoway_lfitci_qfitci_hc2_hc3_sersets() {
    let mut script = format!("clear\n{SERSET_PRELUDE}\n{LFITCI_DATA}\n");
    let mut matrix_names = Vec::new();
    for &(tag, cmd, _) in LFITCI_SERSET_CASES {
        script.push_str(&format!("fresh\nquietly {cmd}\ndumpss {tag}\n"));
        matrix_names.push(format!("{tag}_s0"));
    }
    script.push_str("* @OBSERVE\n");
    let case =
        DiffCase::workflow("fuzz_s5_p1_8_lfitci_sersets", script).optional_matrices(matrix_names);
    let stata = stata_reference(&case);

    let dir = tempdir().unwrap();
    let mut session = StataSession::new(dir.path());
    session.run_script(LFITCI_DATA).unwrap();

    for &(tag, cmd, is_ci) in LFITCI_SERSET_CASES {
        session
            .eval(cmd)
            .unwrap_or_else(|err| panic!("{tag} ({cmd}): {err}"));
        let spec = session.latest_plot().expect("recorded plot").clone();
        let ls = layers(&spec);
        let m = &stata.matrices[&format!("{tag}_s0")];

        if !is_ci {
            // twoway lowess: serset 0 is (smooth, x).
            let mut st_pts = finite_rows(m, &[1, 0]);
            st_pts.sort_by(|a, b| a[0].total_cmp(&b[0]));
            let mut rs_pts: Vec<(f64, f64)> = match &ls[0] {
                PlotLayer::Line { points, .. } => points.clone(),
                other => panic!("{tag}: unexpected layer {other:?}"),
            };
            rs_pts.sort_by(|a, b| a.0.total_cmp(&b.0));
            assert_eq!(rs_pts.len(), st_pts.len(), "{tag}: point count");
            for (i, (&(rx, ry), st)) in rs_pts.iter().zip(&st_pts).enumerate() {
                assert!(
                    close(rx, st[0], 1e-5, 1e-6) && close(ry, st[1], 1e-5, 1e-6),
                    "{tag}[{i}]: rustata ({rx}, {ry}) vs Stata ({}, {})",
                    st[0],
                    st[1]
                );
            }
            continue;
        }

        // lfitci / qfitci: serset 0 is (yhat, lo, hi, x).
        let mut st_fit = finite_rows(m, &[3, 0]);
        st_fit.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let mut st_band = finite_rows(m, &[3, 1, 2]);
        st_band.sort_by(|a, b| a[0].total_cmp(&b[0]));

        let mut rs_fit: Vec<(f64, f64)> = Vec::new();
        let mut rs_band: Vec<(f64, f64, f64)> = Vec::new();
        for l in &ls {
            match l {
                PlotLayer::Lfit { points, .. } | PlotLayer::Line { points, .. } => {
                    rs_fit = points.clone();
                }
                PlotLayer::Rarea { intervals, .. }
                | PlotLayer::Rline { intervals, .. }
                | PlotLayer::Rcap { intervals, .. } => {
                    rs_band = intervals.clone();
                }
                _ => {}
            }
        }
        rs_fit.sort_by(|a, b| a.0.total_cmp(&b.0));
        rs_band.sort_by(|a, b| a.0.total_cmp(&b.0));

        assert_eq!(rs_fit.len(), st_fit.len(), "{tag}: fit length");
        for (i, (&(rx, ry), st)) in rs_fit.iter().zip(&st_fit).enumerate() {
            assert!(
                close(rx, st[0], 1e-5, 1e-6) && close(ry, st[1], 1e-5, 1e-6),
                "{tag} fit[{i}]: rustata ({rx}, {ry}) vs Stata ({}, {})",
                st[0],
                st[1]
            );
        }
        assert_eq!(rs_band.len(), st_band.len(), "{tag}: band length");
        for (i, (&(rx, rlo, rhi), st)) in rs_band.iter().zip(&st_band).enumerate() {
            assert!(
                close(rx, st[0], 1e-5, 1e-6)
                    && close(rlo, st[1], 1e-5, 1e-6)
                    && close(rhi, st[2], 1e-5, 1e-6),
                "{tag} band[{i}]: rustata ({rx}, {rlo}, {rhi}) vs Stata ({}, {}, {})",
                st[0],
                st[1],
                st[2]
            );
        }
    }
}

const P1_8_LFITCI_RC_SCRIPT: &str = r#"
clear all
set obs 20
gen double x = _n
gen double y = 2 * x + sin(_n) * 3
gen int cl = ceil(_n / 4)

capture twoway lfitci y x, estopts(vce(hc2 cl)) stdp
scalar rc_hc2cl_p = _rc
capture twoway lfitci y x, estopts(vce(hc2 cl)) stdf
scalar rc_hc2cl_f = _rc
capture twoway lfitci y x, estopts(vce(hc2 cl)) stdr
scalar rc_hc2cl_r = _rc
capture twoway lfitci y x, estopts(vce(hc3 cl)) stdf
scalar rc_hc3cl_f = _rc
capture twoway lfitci y x, estopts(vce(hc3 cl, hansen)) stdr
scalar rc_hc3cl_r = _rc
capture twoway qfitci y x, estopts(vce(hc2 cl)) stdf
scalar rc_qhc2cl_f = _rc
capture twoway qfitci y x, estopts(vce(hc3 cl)) stdr
scalar rc_qhc3cl_r = _rc

// Non-clustered hc2/hc3, robust, and cluster reject stdf/stdr with rc=198.
capture twoway lfitci y x, estopts(vce(hc2)) stdf
scalar rc_hc2_f = _rc
capture twoway lfitci y x, estopts(vce(hc2)) stdr
scalar rc_hc2_r = _rc
capture twoway lfitci y x, estopts(vce(hc3)) stdf
scalar rc_hc3_f = _rc
capture twoway lfitci y x, estopts(vce(hc3)) stdr
scalar rc_hc3_r = _rc
capture twoway lfitci y x, estopts(vce(robust)) stdf
scalar rc_rob_f = _rc
capture twoway lfitci y x, estopts(vce(robust)) stdr
scalar rc_rob_r = _rc
capture twoway lfitci y x, estopts(vce(cluster cl)) stdf
scalar rc_cl_f = _rc
capture twoway lfitci y x, estopts(vce(cluster cl)) stdr
scalar rc_cl_r = _rc
capture twoway qfitci y x, estopts(vce(hc2)) stdf
scalar rc_qhc2_f = _rc
capture twoway qfitci y x, estopts(vce(cluster cl)) stdr
scalar rc_qcl_r = _rc
* @OBSERVE
"#;

#[test]
fn fuzz_s5_p1_8_twoway_lfitci_return_codes() {
    run_parity(&workflow_case(
        "fuzz_s5_p1_8_lfitci_rcs",
        P1_8_LFITCI_RC_SCRIPT,
    ));
}
